//! The mat's worker thread. It owns the session: commands come in over a channel and are answered,
//! the device is pumped every `PUMP_MS` (at once while it has more), sounds go out at once and
//! views at most every `EMIT_MIN_MS`, the last change always. A panic in the session is reported,
//! and the mat is opened again from its file and journal (`MatSession::open` resumes the bout on
//! the board): at once, or after `FACTORY_RETRY_MS` when the session it replaces had just opened.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use champ_bout::{DeviceKind, SoundCue, UnixMillis};
use champ_core::{BoutKey, DivisionId};

use crate::session::{MatCommand, MatError, MatSession};
use crate::views::{BoardView, CallSheetView, OperatorView, ProtocolView};

/// How long the worker waits for a command before it pumps the device again, and the most one pump
/// spends on the device's events: a device that sends faster than the journal is written never
/// keeps the worker from its commands, sounds and views.
pub const PUMP_MS: u64 = 10;
/// At most 20 view updates a second.
pub const EMIT_MIN_MS: u64 = 50;
/// How long `MatHandle::command` waits for its answer.
pub const COMMAND_TIMEOUT_MS: u64 = 2_000;
/// The wait before the next try when the session cannot be opened, and before opening it again
/// after a panic of a session that had lived less than this.
pub const FACTORY_RETRY_MS: u64 = 1_000;

/// Where the worker's output goes: the shell's windows and its sound player. Every call is made on
/// the worker's thread: it must not block and must not panic. A panic is caught and logged, and
/// that one view or sound is lost.
pub trait ViewSink: Send {
    /// One coherent update for clients which require both the board and its attempt.
    fn paired_views(&self, _operator: &OperatorView, _board: &BoardView) {}
    fn operator(&self, v: &OperatorView);
    fn board(&self, v: &BoardView);
    fn sound(&self, c: SoundCue);
    /// The session panicked and is being opened again; `text` is the panic's message, for the log.
    fn panicked(&self, text: &str);
    /// The mat could not be opened (`text` says why); the next try is in `FACTORY_RETRY_MS`.
    fn unavailable(&self, text: &str);
}

/// The time the session is given; the system clock outside tests.
pub trait Clock: Send {
    fn now(&self) -> UnixMillis;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> UnixMillis {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        UnixMillis(i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
    }
}

/// Opens the mat: the store, the journals folder and the device. Called again after a panic, when
/// `MatSession::open` resumes from what the last session left on disk.
pub type SessionFactory = Box<dyn FnMut() -> Result<MatSession, MatError> + Send>;

enum Message {
    Command(MatCommand, Sender<Result<(), MatError>>),
    CallSheet(Option<usize>, Sender<Result<CallSheetView, MatError>>),
    BoutProtocol(DivisionId, BoutKey, Sender<Result<ProtocolView, MatError>>),
    IdleWithoutHardware(Sender<Result<bool, MatError>>),
    Stop,
}

/// The views last sent, for a window that has just loaded. `None` until the mat has opened.
#[derive(Default)]
struct Latest {
    operator: Option<OperatorView>,
    board: Option<BoardView>,
}

fn lock(latest: &Mutex<Latest>) -> MutexGuard<'_, Latest> {
    latest.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct MatHandle {
    sender: Sender<Message>,
    latest: Arc<Mutex<Latest>>,
    thread: Option<JoinHandle<()>>,
    /// How long a request waits for its answer: `COMMAND_TIMEOUT_MS`; the tests lengthen it.
    answer_within: Duration,
}

impl MatHandle {
    /// The worker starts at once and opens the mat through `factory`.
    pub fn spawn(
        factory: SessionFactory,
        sink: Box<dyn ViewSink>,
        clock: Box<dyn Clock>,
    ) -> MatHandle {
        let (sender, receiver) = mpsc::channel();
        let latest = Arc::new(Mutex::new(Latest::default()));
        let worker = Worker {
            factory,
            sink,
            clock,
            latest: latest.clone(),
            session: None,
            opened_at: None,
            open_at: Some(Instant::now()),
            more: false,
            dirty: false,
            emitted_at: None,
            sent_operator: None,
            sent_board: None,
        };
        let thread = std::thread::spawn(move || worker.run(&receiver));
        MatHandle {
            sender,
            latest,
            thread: Some(thread),
            answer_within: Duration::from_millis(COMMAND_TIMEOUT_MS),
        }
    }

    /// A test on a loaded machine waits longer for an answer than the hall ever would.
    #[cfg(test)]
    fn answering_within(mut self, wait: Duration) -> Self {
        self.answer_within = wait;
        self
    }

    /// The command's own answer; `NoAnswer` after `COMMAND_TIMEOUT_MS`, `Restarting` while the mat
    /// is being opened again, `CommandFault` when the session panicked inside the command.
    pub fn command(&self, cmd: MatCommand) -> Result<(), MatError> {
        self.request(|reply| Message::Command(cmd, reply))
    }

    pub fn call_sheet(&self, limit: Option<usize>) -> Result<CallSheetView, MatError> {
        self.request(|reply| Message::CallSheet(limit, reply))
    }

    pub fn bout_protocol(
        &self,
        division: DivisionId,
        key: BoutKey,
    ) -> Result<ProtocolView, MatError> {
        self.request(|reply| Message::BoutProtocol(division, key, reply))
    }

    /// Reads the session after queued commands, independent of coalesced view updates.
    pub fn idle_without_hardware(&self) -> Result<bool, MatError> {
        self.request(Message::IdleWithoutHardware)
    }

    fn request<T>(
        &self,
        message: impl FnOnce(Sender<Result<T, MatError>>) -> Message,
    ) -> Result<T, MatError> {
        let (reply, answer) = mpsc::channel();
        self.sender
            .send(message(reply))
            .map_err(|_| MatError::NoAnswer)?;
        answer
            .recv_timeout(self.answer_within)
            .map_err(|_| MatError::NoAnswer)?
    }

    /// The operator's view last sent; `None` until the mat has opened.
    pub fn operator_view(&self) -> Option<OperatorView> {
        lock(&self.latest).operator.clone()
    }

    /// The hall's board last sent; `None` until the mat has opened.
    pub fn board_view(&self) -> Option<BoardView> {
        lock(&self.latest).board.clone()
    }
}

impl Drop for MatHandle {
    fn drop(&mut self) {
        let _ = self.sender.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Worker {
    factory: SessionFactory,
    sink: Box<dyn ViewSink>,
    clock: Box<dyn Clock>,
    latest: Arc<Mutex<Latest>>,
    session: Option<MatSession>,
    /// When the session in hand was opened.
    opened_at: Option<Instant>,
    /// When to open the mat next, while there is no session.
    open_at: Option<Instant>,
    /// The device had more than one pump took: no wait for commands before the next.
    more: bool,
    /// Something changed since the views were last sent.
    dirty: bool,
    emitted_at: Option<Instant>,
    sent_operator: Option<OperatorView>,
    sent_board: Option<BoardView>,
}

/// One call into the sink; its panic is logged and goes no further.
fn tell(sink: &dyn ViewSink, what: &str, call: impl FnOnce(&dyn ViewSink)) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| call(sink))) {
        tracing::warn!(
            "the screens' {what} was lost to a panic: {}",
            panic_text(payload.as_ref())
        );
    }
}

impl Worker {
    fn run(mut self, receiver: &Receiver<Message>) {
        loop {
            self.open_when_due();
            let wait = if self.more { 0 } else { PUMP_MS };
            let mut messages = match receiver.recv_timeout(Duration::from_millis(wait)) {
                Ok(message) => vec![message],
                Err(RecvTimeoutError::Timeout) => Vec::new(),
                Err(RecvTimeoutError::Disconnected) => return,
            };
            messages.extend(receiver.try_iter());
            for message in messages {
                match message {
                    Message::Stop => return,
                    Message::Command(cmd, reply) => {
                        let answer = self.handle(cmd);
                        // The caller may have stopped waiting.
                        let _ = reply.send(answer);
                    }
                    Message::CallSheet(limit, reply) => {
                        let answer = self.query(|session| Ok(session.call_sheet_first(limit)));
                        let _ = reply.send(answer);
                    }
                    Message::BoutProtocol(division, key, reply) => {
                        let answer = self.query(|session| session.bout_protocol(division, key));
                        let _ = reply.send(answer);
                    }
                    Message::IdleWithoutHardware(reply) => {
                        let answer = self.query(|session| {
                            Ok(session.on_board().is_none()
                                && session.device().kind() != DeviceKind::Hardware)
                        });
                        let _ = reply.send(answer);
                    }
                }
            }
            self.pump();
            self.emit();
        }
    }

    fn open_when_due(&mut self) {
        if self.session.is_some() || self.open_at.is_none_or(|at| Instant::now() < at) {
            return;
        }
        match catch_unwind(AssertUnwindSafe(|| (self.factory)())) {
            Ok(Ok(session)) => {
                self.session = Some(session);
                self.opened_at = Some(Instant::now());
                self.open_at = None;
                self.dirty = true;
            }
            Ok(Err(e)) => {
                let text = e.to_string();
                tracing::warn!(
                    "the mat could not be opened, next try in {FACTORY_RETRY_MS} ms: {text}"
                );
                tell(self.sink.as_ref(), "notice", |s| s.unavailable(&text));
                self.retry_later();
            }
            Err(payload) => {
                let text = panic_text(payload.as_ref());
                tracing::warn!(
                    "the mat panicked while opening, next try in {FACTORY_RETRY_MS} ms: {text}"
                );
                tell(self.sink.as_ref(), "notice", |s| s.panicked(&text));
                self.retry_later();
            }
        }
    }

    fn retry_later(&mut self) {
        self.open_at = Some(Instant::now() + Duration::from_millis(FACTORY_RETRY_MS));
    }

    fn handle(&mut self, cmd: MatCommand) -> Result<(), MatError> {
        let now = self.clock.now();
        let Some(session) = self.session.as_mut() else {
            return Err(MatError::Restarting);
        };
        match catch_unwind(AssertUnwindSafe(|| session.handle(cmd, now))) {
            Ok(answer) => {
                self.dirty = true;
                answer
            }
            Err(payload) => {
                self.crashed(payload.as_ref());
                Err(MatError::CommandFault)
            }
        }
    }

    fn query<T>(
        &mut self,
        read: impl FnOnce(&MatSession) -> Result<T, MatError>,
    ) -> Result<T, MatError> {
        let session = self.session.as_ref().ok_or(MatError::Restarting)?;
        match catch_unwind(AssertUnwindSafe(|| read(session))) {
            Ok(answer) => answer,
            Err(payload) => {
                self.crashed(payload.as_ref());
                Err(MatError::CommandFault)
            }
        }
    }

    fn pump(&mut self) {
        let now = self.clock.now();
        self.more = false;
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let budget = Some(Duration::from_millis(PUMP_MS));
        match catch_unwind(AssertUnwindSafe(|| session.pump_within(now, budget))) {
            Ok(pumped) => {
                for cue in pumped.sounds {
                    tell(self.sink.as_ref(), "sound", |s| s.sound(cue));
                }
                self.dirty |= pumped.changed;
                self.more = pumped.more;
            }
            Err(payload) => self.crashed(payload.as_ref()),
        }
    }

    /// Both views once something changed and `EMIT_MIN_MS` has passed since the last; a view equal
    /// to the one last sent is not sent again.
    fn emit(&mut self) {
        let due = self
            .emitted_at
            .is_none_or(|at| at.elapsed() >= Duration::from_millis(EMIT_MIN_MS));
        if !self.dirty || !due {
            return;
        }
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let views = catch_unwind(AssertUnwindSafe(|| {
            (session.operator_view(), session.board_view())
        }));
        let (operator, board) = match views {
            Ok(views) => views,
            Err(payload) => return self.crashed(payload.as_ref()),
        };
        self.dirty = false;
        self.emitted_at = Some(Instant::now());
        let operator_changed = self.sent_operator.as_ref() != Some(&operator);
        if operator_changed || self.sent_board.as_ref() != Some(&board) {
            tell(self.sink.as_ref(), "paired views", |s| {
                s.paired_views(&operator, &board)
            });
        }
        if operator_changed {
            tell(self.sink.as_ref(), "operator view", |s| {
                s.operator(&operator)
            });
            self.sent_operator = Some(operator.clone());
        }
        if self.sent_board.as_ref() != Some(&board) {
            tell(self.sink.as_ref(), "board", |s| s.board(&board));
            self.sent_board = Some(board.clone());
        }
        let mut latest = lock(&self.latest);
        latest.operator = Some(operator);
        latest.board = Some(board);
    }

    /// The session is dropped and the mat opened again from what is on disk: at once after a
    /// session that had run a while, a `FACTORY_RETRY_MS` later after one that had just opened, so
    /// that a fault that comes back at once never reopens the store, journal and port in a loop.
    fn crashed(&mut self, payload: &(dyn std::any::Any + Send)) {
        let text = panic_text(payload);
        tracing::error!("the mat stopped on a panic and is opened again from its journal: {text}");
        tell(self.sink.as_ref(), "notice", |s| s.panicked(&text));
        let session = self.session.take();
        // A session that panics while it is dropped is gone all the same.
        let _ = catch_unwind(AssertUnwindSafe(move || drop(session)));
        self.more = false;
        let short_lived = self
            .opened_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(FACTORY_RETRY_MS));
        if short_lived {
            self.retry_later();
        } else {
            self.open_at = Some(Instant::now());
            self.open_when_due();
        }
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with no message".to_string()
    }
}

#[cfg(test)]
mod tests {
    //! The worker with a scripted box on the training tournament.
    //!
    //! A slow disk is played by the box: `poll` sleeps before it hands over a state, and the
    //! session journals that state in the same pump. The worker sees the same thing as a slow
    //! journal append (one pump step taking longer per frame); `JournalWriter` has no seam for a
    //! slow write, and every state still has to reach the file.

    use super::*;

    use std::collections::VecDeque;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    use champ_bout::{
        BoutState, Capabilities, ClockTime, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo,
        DeviceKind, Journal, JudgingDevice, Mode, RecordBody,
    };
    use champ_store::{bout_journal, Store, StoreError};

    use crate::device_slot::{DeviceSlot, HardwareDevice, HardwareFactory, LinkLine};
    use crate::training::create_training_tournament;
    use crate::Lang;

    // ---- a scripted box ----

    #[derive(Clone, Default)]
    struct Fake {
        queue: Arc<Mutex<VecDeque<DeviceEvent>>>,
        /// A slow disk: each state the session takes costs this long.
        slow_ms: Arc<AtomicU64>,
        /// The next state read takes this long, once.
        stall_ms: Arc<AtomicU64>,
        panic_next: Arc<AtomicBool>,
        /// Every read panics: a fault that comes back after each reopening.
        panic_always: Arc<AtomicBool>,
        panic_on_command: Arc<AtomicBool>,
    }

    impl Fake {
        fn push(&self, event: DeviceEvent) {
            self.queue.lock().unwrap().push_back(event);
        }
    }

    impl JudgingDevice for Fake {
        fn info(&self) -> DeviceInfo {
            DeviceInfo {
                kind: DeviceKind::Hardware,
                description: "scripted box".into(),
            }
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                accepts_setup: true,
                accepts_restore: false,
            }
        }
        fn command(&mut self, _: DeviceCommand) -> Result<(), DeviceError> {
            assert!(
                !self.panic_on_command.load(Ordering::SeqCst),
                "a fault while the box was set up"
            );
            Ok(())
        }
        fn poll(&mut self) -> Option<DeviceEvent> {
            assert!(
                !self.panic_always.load(Ordering::SeqCst),
                "a fault on every read"
            );
            let event = self.queue.lock().unwrap().pop_front()?;
            assert!(
                !self.panic_next.swap(false, Ordering::SeqCst),
                "a fault while the box was read"
            );
            if matches!(event, DeviceEvent::State(_)) {
                let stall = self.stall_ms.swap(0, Ordering::SeqCst);
                let slow = self.slow_ms.load(Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(stall.max(slow)));
            }
            Some(event)
        }
    }

    impl HardwareDevice for Fake {
        fn link_line(&self) -> LinkLine {
            LinkLine::Connected {
                port: "COM3".into(),
            }
        }
    }

    // ---- what the worker sends ----

    #[derive(Clone, Default)]
    struct Seen {
        operators: Arc<Mutex<Vec<OperatorView>>>,
        /// With the moment each came.
        boards: Arc<Mutex<Vec<(Instant, BoardView)>>>,
        sounds: Arc<Mutex<Vec<SoundCue>>>,
        panics: Arc<Mutex<Vec<String>>>,
        unavailable: Arc<Mutex<Vec<String>>>,
    }

    impl Seen {
        fn last_board(&self) -> Option<BoardView> {
            self.boards.lock().unwrap().last().map(|(_, b)| b.clone())
        }

        fn panics(&self) -> usize {
            self.panics.lock().unwrap().len()
        }
    }

    impl ViewSink for Seen {
        fn operator(&self, v: &OperatorView) {
            self.operators.lock().unwrap().push(v.clone());
        }
        fn board(&self, v: &BoardView) {
            self.boards
                .lock()
                .unwrap()
                .push((Instant::now(), v.clone()));
        }
        fn sound(&self, c: SoundCue) {
            self.sounds.lock().unwrap().push(c);
        }
        fn panicked(&self, text: &str) {
            self.panics.lock().unwrap().push(text.to_string());
        }
        fn unavailable(&self, text: &str) {
            self.unavailable.lock().unwrap().push(text.to_string());
        }
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "not in 60 s: {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The training tournament on file and its journals, the box always `fake`.
    struct Mat {
        dir: tempfile::TempDir,
        fake: Fake,
        seen: Seen,
        handle: MatHandle,
    }

    fn factory(db: PathBuf, journals: PathBuf, fake: &Fake) -> SessionFactory {
        let fake = fake.clone();
        Box::new(move || {
            let reopen = fake.clone();
            let hardware: HardwareFactory = Box::new(move |_: Option<&Journal>| {
                Box::new(reopen.clone()) as Box<dyn HardwareDevice>
            });
            MatSession::open(
                Store::open(&db)?,
                journals.clone(),
                DeviceSlot::Hardware(Box::new(fake.clone())),
                hardware,
                SystemClock.now(),
            )
        })
    }

    /// The mat with the worker started on `fake`, not waiting for it to open.
    fn started(fake: Fake, wrap: impl FnOnce(SessionFactory) -> SessionFactory) -> Mat {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("training.db");
        drop(create_training_tournament(&db, Lang::Ru, 11).unwrap());
        let seen = Seen::default();
        let handle = MatHandle::spawn(
            wrap(factory(db, dir.path().join("journals"), &fake)),
            Box::new(seen.clone()),
            Box::new(SystemClock),
        )
        // A request waits for the answer, not for the clock: a loaded machine is slow, not wrong.
        .answering_within(Duration::from_secs(60));
        Mat {
            dir,
            fake,
            seen,
            handle,
        }
    }

    fn mat() -> Mat {
        let mat = started(Fake::default(), |f| f);
        wait_until("the mat opens", || mat.handle.operator_view().is_some());
        mat
    }

    #[test]
    fn only_an_idle_software_mat_allows_a_separate_probe() {
        use crate::DeviceChoice;

        let mat = mat();
        let switch = |choice| {
            mat.handle
                .command(MatCommand::SwitchDevice(choice))
                .unwrap();
        };
        assert!(!mat.handle.idle_without_hardware().unwrap());
        switch(DeviceChoice::Emulator);
        assert!(mat.handle.idle_without_hardware().unwrap());
        switch(DeviceChoice::Manual);
        assert!(mat.handle.idle_without_hardware().unwrap());
        mat.handle.command(MatCommand::ShowOnBoard).unwrap();
        assert!(!mat.handle.idle_without_hardware().unwrap());
        mat.handle
            .command(MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None,
            })
            .unwrap();
        assert!(mat.handle.idle_without_hardware().unwrap());
        switch(DeviceChoice::Hardware);
        assert!(!mat.handle.idle_without_hardware().unwrap());
    }

    fn sparring(red: u8, seconds: u16, running: bool) -> BoutState {
        let mut s = BoutState::blank(Mode::Sparring);
        s.timer = ClockTime::from_seconds(seconds);
        s.round = 1;
        s.red.points[0] = red;
        s.flags.main_timer_running = running;
        s
    }

    fn idle() -> BoutState {
        let mut s = sparring(0, 120, false);
        s.round = 2;
        s
    }

    fn red_cell(board: &BoardView) -> Option<u16> {
        match board {
            BoardView::Sparring { red, .. } => red.cells[0],
            _ => None,
        }
    }

    fn journal_of(dir: &Path) -> PathBuf {
        let folder = std::fs::read_dir(dir.join("journals"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::read_dir(folder)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    }

    fn snapshots_in(path: &Path) -> Vec<BoutState> {
        bout_journal::read(path)
            .unwrap()
            .records
            .into_iter()
            .filter_map(|r| match r.body {
                RecordBody::Snapshot { state, .. } => Some(state),
                _ => None,
            })
            .collect()
    }

    /// The personal sparring's first bout on the board, the box cleared.
    fn on_the_board() -> Mat {
        let mat = mat();
        mat.handle.command(MatCommand::ShowOnBoard).unwrap();
        mat.fake.push(DeviceEvent::State(idle()));
        wait_until("the bout on the board", || {
            matches!(mat.handle.board_view(), Some(BoardView::Sparring { .. }))
        });
        mat
    }

    #[test]
    fn call_sheet_query_shows_the_pair_on_the_mat() {
        let mat = on_the_board();
        let bout = mat.handle.operator_view().unwrap().bout.unwrap();
        let sheet = mat.handle.call_sheet(Some(1)).unwrap();
        let [category] = sheet.categories.as_slice() else {
            panic!("expected one category on the limited sheet");
        };
        let [pair] = category.pairs.as_slice() else {
            panic!("expected one pair on the limited sheet");
        };
        assert_eq!(category.division, bout.division);
        assert_eq!(pair.key, bout.key);
        assert!(pair.on_board);
        assert!(sheet.more > 0);
    }

    #[test]
    fn bout_protocol_query_reads_the_journal_on_the_mat() {
        let mat = on_the_board();
        let bout = mat.handle.operator_view().unwrap().bout.unwrap();
        let protocol = mat.handle.bout_protocol(bout.division, bout.key).unwrap();
        assert_eq!(protocol.number, bout.number);
        assert_eq!(protocol.mode, Some(Mode::Sparring));
        assert_eq!(protocol.status, crate::views::ProtocolStatus::Whole);
    }

    /// States with a point each, `count` of them over `over_ms`, from another thread.
    fn push_states(fake: &Fake, count: u8, over_ms: u64) -> std::thread::JoinHandle<()> {
        let fake = fake.clone();
        std::thread::spawn(move || {
            let began = Instant::now();
            let mut pushed: u8 = 0;
            while pushed < count {
                let due = began.elapsed().as_millis() * u128::from(count) / u128::from(over_ms) + 1;
                let due = u8::try_from(due).unwrap_or(u8::MAX).min(count);
                while pushed < due {
                    pushed += 1;
                    fake.push(DeviceEvent::State(sparring(pushed, 90, true)));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    }

    #[test]
    fn burst_is_coalesced_and_the_last_view_arrives() {
        let mat = on_the_board();
        mat.fake.slow_ms.store(4, Ordering::SeqCst);
        mat.seen.boards.lock().unwrap().clear();
        push_states(&mat.fake, 160, 1_000).join().unwrap();
        wait_until("the last state on the board", || {
            mat.seen.last_board().as_ref().and_then(red_cell) == Some(160)
        });
        std::thread::sleep(Duration::from_millis(3 * EMIT_MIN_MS));
        let boards = mat.seen.boards.lock().unwrap().clone();
        assert!(boards.len() >= 2, "the burst went out in steps");
        // Each board is stamped when the sink gets it, a moment after the worker sent it, so one
        // pair can look closer than it was on a loaded machine: a pair is held to half the
        // minimum, the whole run to the minimum for each gap but one.
        for pair in boards.windows(2) {
            let gap = pair[1].0 - pair[0].0;
            assert!(
                gap >= Duration::from_millis(EMIT_MIN_MS / 2),
                "two boards {gap:?} apart"
            );
        }
        let span = boards[boards.len() - 1].0 - boards[0].0;
        let gaps = u32::try_from(boards.len() - 2).unwrap();
        assert!(
            span >= Duration::from_millis(EMIT_MIN_MS) * gaps,
            "{} boards in {span:?}",
            boards.len()
        );
        assert_eq!(mat.seen.last_board(), mat.handle.board_view());
        let path = journal_of(mat.dir.path());
        drop(mat.handle);
        let journaled = snapshots_in(&path);
        assert_eq!(journaled.len(), 161, "the idle board and every state");
        assert_eq!(journaled.last(), Some(&sparring(160, 90, true)));
    }

    #[test]
    fn a_device_faster_than_the_journal_does_not_hold_the_worker() {
        let mat = on_the_board();
        // 20 ms a state, a state every 6 ms: the queue only grows, and a worker that read it to
        // the end before answering would take 5 s.
        mat.fake.slow_ms.store(20, Ordering::SeqCst);
        mat.seen.boards.lock().unwrap().clear();
        let pusher = push_states(&mat.fake, 250, 1_500);
        wait_until("the backlog grows", || {
            mat.fake.queue.lock().unwrap().len() >= 25
        });
        let asked = Instant::now();
        mat.handle.command(MatCommand::Refresh).unwrap();
        let answered = asked.elapsed();
        assert!(
            answered < Duration::from_millis(1_500),
            "answered in {answered:?}"
        );
        let backlog = mat.fake.queue.lock().unwrap().len();
        assert!(backlog >= 5, "answered with {backlog} states still unread");
        pusher.join().unwrap();
        wait_until("boards while the box ran ahead", || {
            mat.seen.boards.lock().unwrap().len() >= 5
        });
    }

    #[test]
    fn sounds_are_not_coalesced() {
        let mat = on_the_board();
        let cues = [
            SoundCue::Silence,
            SoundCue::Stop,
            SoundCue::Silence,
            SoundCue::Silence,
            SoundCue::Stop,
        ];
        for cue in cues {
            mat.fake.push(DeviceEvent::Sound(cue));
        }
        wait_until("every sound", || mat.seen.sounds.lock().unwrap().len() >= 5);
        assert_eq!(*mat.seen.sounds.lock().unwrap(), cues);
    }

    #[test]
    fn commands_answer_with_their_error() {
        let mat = mat();
        assert!(matches!(
            mat.handle.command(MatCommand::UndoResult {
                confirmed: false,
                scope: None,
                target: None
            }),
            Err(MatError::NeedsConfirmation)
        ));
        assert!(matches!(
            mat.handle.command(MatCommand::ExtraBoutFighters {
                red: "Выдумкин Арсений".into(),
                blue: "Примеров Глеб".into(),
            }),
            Err(MatError::NotOnBoard)
        ));
        mat.handle.command(MatCommand::ShowOnBoard).unwrap();
        mat.handle.command(MatCommand::Refresh).unwrap();
    }

    #[test]
    fn a_worker_held_by_the_device_is_no_answer() {
        let mat = on_the_board();
        mat.fake
            .stall_ms
            .store(COMMAND_TIMEOUT_MS + 500, Ordering::SeqCst);
        // The wait is the real one: the worker has to be held for longer than it.
        let mut mat = mat;
        mat.handle.answer_within = Duration::from_millis(COMMAND_TIMEOUT_MS);
        mat.fake.push(DeviceEvent::State(sparring(1, 100, true)));
        wait_until("the worker reads the state", || {
            mat.fake.stall_ms.load(Ordering::SeqCst) == 0
        });
        let asked = Instant::now();
        assert!(matches!(
            mat.handle.command(MatCommand::Refresh),
            Err(MatError::NoAnswer)
        ));
        assert!(asked.elapsed() >= Duration::from_millis(COMMAND_TIMEOUT_MS));
        // The worker comes back and answers again.
        wait_until("the worker answers", || {
            mat.handle.command(MatCommand::Refresh).is_ok()
        });
    }

    #[test]
    fn a_panic_inside_a_command_says_it_may_have_been_done() {
        let mat = mat();
        mat.fake.panic_on_command.store(true, Ordering::SeqCst);
        let answer = mat.handle.command(MatCommand::ShowOnBoard);
        assert!(matches!(answer, Err(MatError::CommandFault)), "{answer:?}");
        assert!(MatError::CommandFault
            .to_string()
            .contains("may have been carried out"));
        assert_eq!(mat.seen.panics(), 1);
    }

    #[test]
    fn a_mat_that_cannot_open_says_why_and_opens_when_it_can() {
        let tries = Arc::new(AtomicUsize::new(0));
        let counted = tries.clone();
        let mat = started(Fake::default(), move |mut open| {
            Box::new(move || {
                if counted.fetch_add(1, Ordering::SeqCst) < 2 {
                    return Err(MatError::Store(StoreError::NotFound(
                        "the tournament file".into(),
                    )));
                }
                open()
            })
        });
        wait_until("the first refusal", || {
            !mat.seen.unavailable.lock().unwrap().is_empty()
        });
        assert!(matches!(
            mat.handle.command(MatCommand::Refresh),
            Err(MatError::Restarting)
        ));
        wait_until("the mat opens", || mat.handle.operator_view().is_some());
        let unavailable = mat.seen.unavailable.lock().unwrap().clone();
        assert_eq!(unavailable.len(), 2);
        assert!(
            unavailable[0].contains("the tournament file"),
            "{unavailable:?}"
        );
        assert_eq!(tries.load(Ordering::SeqCst), 3);
        mat.handle.command(MatCommand::Refresh).unwrap();
    }

    #[test]
    fn a_fault_that_comes_back_at_once_backs_off() {
        let fake = Fake::default();
        fake.panic_always.store(true, Ordering::SeqCst);
        let mat = started(fake, |f| f);
        wait_until("the first fault", || mat.seen.panics() > 0);
        // Reopening is a `FACTORY_RETRY_MS` apart, so the next fault is a second off at the
        // earliest and the one after it two: within 1.5 s of the first there is at most one more.
        std::thread::sleep(Duration::from_millis(1_500));
        let panics = mat.seen.panics();
        assert!((1..=2).contains(&panics), "{panics} panics in 1.5 s");
    }

    #[test]
    fn refresh_reads_what_the_secretary_wrote() {
        let mat = mat();
        let db = mat.dir.path().join("training.db");
        let mut secretary = Store::open(&db).unwrap();
        let first = secretary.list_divisions().unwrap()[0];
        let (mut d, b, s) = secretary.load_division(first).unwrap();
        d.name = Some("Юноши, перенесено".into());
        secretary.save_division(&d, b.as_ref(), s.as_ref()).unwrap();
        let label = |mat: &Mat| {
            mat.handle.operator_view().unwrap().divisions[0]
                .label
                .clone()
        };
        mat.handle
            .command(MatCommand::SelectDivision {
                division: first,
                confirmed: false,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(3 * EMIT_MIN_MS));
        assert!(
            !label(&mat).ends_with("Юноши, перенесено"),
            "not read before the refresh"
        );
        mat.handle.command(MatCommand::Refresh).unwrap();
        wait_until("the new name", || {
            label(&mat).ends_with("Юноши, перенесено")
        });
    }

    #[test]
    fn negative_sparring_cards_move_the_live_hall_votes() {
        let mat = on_the_board();
        let mut state = idle();
        state.flags.main_timer_running = true;
        state.votes = champ_bout::Votes {
            red: 0,
            draw: 4,
            blue: 0,
        };
        mat.fake.push(DeviceEvent::State(state.clone()));
        wait_until(
            "four neutral votes before a penalty",
            || matches!(mat.seen.last_board(), Some(BoardView::Sparring { votes: Some(v), paused: false, .. }) if v.draw == 4),
        );

        for (remarks, warnings) in [(3, 0), (6, 0), (6, 1), (6, 2)] {
            state.red.remarks = remarks;
            state.red.warnings = warnings;
            mat.fake.push(DeviceEvent::State(state.clone()));
            wait_until("the cast votes move during the round", || {
                matches!(
                    mat.seen.last_board(),
                    Some(BoardView::Sparring { red, votes: Some(v), winner: None, paused: false, .. })
                        if red.remarks == remarks && red.warnings == warnings && v.blue == 4 && v.draw == 0
                )
            });
        }

        state.red.remarks = 0;
        state.red.warnings = 0;
        state.blue.warnings = 1;
        mat.fake.push(DeviceEvent::State(state));
        wait_until("a warning for blue moves the live votes to red", || {
            matches!(
                mat.seen.last_board(),
                Some(BoardView::Sparring { votes: Some(v), winner: None, .. }) if v.red == 4 && v.draw == 0
            )
        });
    }

    #[test]
    fn zero_clock_tul_moves_judges_on_the_published_board_before_and_after_capture() {
        let mat = started(Fake::default(), |mut open| {
            Box::new(move || Ok(open()?.with_explicit_hardware_tul()))
        });
        wait_until("the mat opens", || mat.handle.operator_view().is_some());
        let mut store = Store::open(&mat.dir.path().join("training.db")).unwrap();
        let (mut division, bracket, _) = store
            .list_divisions()
            .unwrap()
            .into_iter()
            .map(|id| store.load_division(id).unwrap())
            .find(|(division, _, _)| division.discipline == champ_core::Discipline::Tul)
            .unwrap();
        division.tuls_per_meeting = champ_core::TulsPerMeeting::Two;
        store
            .save_division(&division, bracket.as_ref(), None)
            .unwrap();
        mat.handle.command(MatCommand::Refresh).unwrap();
        mat.handle
            .command(MatCommand::SelectDivision {
                division: division.id,
                confirmed: false,
            })
            .unwrap();
        mat.handle.command(MatCommand::ShowOnBoard).unwrap();

        let publish = |stage, red, blue, expected_votes, expected_stage| {
            let mut state = BoutState::blank(Mode::Tul);
            state.timer = ClockTime::from_seconds(stage);
            state.red.points = red;
            state.blue.points = blue;
            mat.fake.push(DeviceEvent::State(state));
            wait_until("the hall receives the new tul scores and votes", || {
                matches!(
                    mat.seen.last_board(),
                    Some(BoardView::Tul { red: board_red, blue: board_blue, stage, votes: Some(votes), winner: None, .. })
                        if board_red.cells == red.map(|value| Some(u16::from(value)))
                            && board_blue.cells == blue.map(|value| Some(u16::from(value)))
                            && (votes.red, votes.draw, votes.blue) == expected_votes
                            && stage.stage == expected_stage
                )
            });
        };
        use crate::views::TulStage::{FirstTul, SecondTul};
        publish(0, [100; 5], [100; 5], (0, 5, 0), FirstTul);
        publish(0, [100, 100, 40, 100, 100], [100; 5], (0, 4, 1), FirstTul);
        publish(0, [100, 100, 38, 100, 100], [100; 5], (0, 4, 1), FirstTul);
        publish(1, [100, 100, 38, 100, 100], [100; 5], (0, 4, 1), FirstTul);
        wait_until("the save control sees the performance stage", || {
            mat.handle
                .operator_view()
                .and_then(|view| view.tul_capture)
                .is_some_and(|capture| capture.can_capture)
        });
        mat.handle.command(MatCommand::CaptureTul).unwrap();
        publish(0, [100; 5], [100; 5], (0, 5, 0), SecondTul);
        publish(0, [100; 5], [100, 40, 100, 100, 100], (1, 4, 0), SecondTul);

        let capture = mat.handle.operator_view().unwrap().tul_capture.unwrap();
        assert_eq!(capture.captured, 1);
        assert!(!capture.can_capture);
        let path = journal_of(mat.dir.path());
        drop(mat.handle);
        let states = snapshots_in(&path);
        assert!(states
            .iter()
            .any(|state| state.timer == ClockTime::ZERO && state.red.points[2] == 38));
        assert!(states
            .iter()
            .any(|state| state.timer == ClockTime::ZERO && state.blue.points[1] == 40));
    }

    #[test]
    fn worker_panic_restarts_from_recovery() {
        let mat = on_the_board();
        let on_board = |mat: &Mat| mat.handle.operator_view().and_then(|v| v.bout);
        let before = on_board(&mat).unwrap();
        mat.fake.push(DeviceEvent::State(sparring(3, 100, true)));
        wait_until("the points on the board", || {
            mat.handle.board_view().as_ref().and_then(red_cell) == Some(3)
        });
        let path = journal_of(mat.dir.path());

        mat.fake.panic_next.store(true, Ordering::SeqCst);
        mat.fake.push(DeviceEvent::State(sparring(4, 99, true)));
        wait_until("the panic reported", || mat.seen.panics() > 0);
        assert!(mat.seen.panics.lock().unwrap()[0].contains("a fault while the box was read"));
        // Opened again by itself, the same bout on the board, its journal going on.
        mat.fake.push(DeviceEvent::State(sparring(5, 98, true)));
        wait_until("the next state on the board", || {
            mat.handle.board_view().as_ref().and_then(red_cell) == Some(5)
        });
        let after = on_board(&mat).unwrap();
        assert_eq!((after.division, after.key), (before.division, before.key));
        assert!(after.on_board);
        assert_eq!(journal_of(mat.dir.path()), path, "one journal");
        drop(mat.handle);
        let journaled: Vec<Option<u8>> = snapshots_in(&path)
            .iter()
            .map(|s| Some(s.red.points[0]))
            .collect();
        assert_eq!(journaled, vec![Some(0), Some(3), Some(5)]);
    }
}
