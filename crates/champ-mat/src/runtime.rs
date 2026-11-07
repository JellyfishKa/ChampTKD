//! The mat's worker thread. It owns the session: commands come in over a channel and are answered,
//! the device is pumped every `PUMP_MS`, sounds go out at once and views at most every
//! `EMIT_MIN_MS`, the last change always. A panic in the session is reported, and the mat is opened
//! again from its file and journal (`MatSession::open` resumes the bout on the board).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use champ_bout::{SoundCue, UnixMillis};

use crate::session::{MatCommand, MatError, MatSession};
use crate::views::{BoardView, OperatorView};

/// How long the worker waits for a command before it pumps the device again.
pub const PUMP_MS: u64 = 10;
/// At most 20 view updates a second.
pub const EMIT_MIN_MS: u64 = 50;
/// How long `MatHandle::command` waits for its answer.
pub const COMMAND_TIMEOUT_MS: u64 = 2_000;
/// The wait before the next try when the session cannot be opened.
pub const FACTORY_RETRY_MS: u64 = 1_000;

/// Where the worker's output goes: the shell's windows and its sound player.
pub trait ViewSink: Send {
    fn operator(&self, v: &OperatorView);
    fn board(&self, v: &BoardView);
    fn sound(&self, c: SoundCue);
    /// The session panicked and is being opened again; `text` is the panic's message, for the log.
    fn panicked(&self, text: &str);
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
            open_at: Some(Instant::now()),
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
        }
    }

    /// The command's own answer; `NoAnswer` after `COMMAND_TIMEOUT_MS`, and `Restarting` while the
    /// mat is being opened again.
    pub fn command(&self, cmd: MatCommand) -> Result<(), MatError> {
        let (reply, answer) = mpsc::channel();
        self.sender
            .send(Message::Command(cmd, reply))
            .map_err(|_| MatError::NoAnswer)?;
        answer
            .recv_timeout(Duration::from_millis(COMMAND_TIMEOUT_MS))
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
    /// When to open the mat next, while there is no session.
    open_at: Option<Instant>,
    /// Something changed since the views were last sent.
    dirty: bool,
    emitted_at: Option<Instant>,
    sent_operator: Option<OperatorView>,
    sent_board: Option<BoardView>,
}

impl Worker {
    fn run(mut self, receiver: &Receiver<Message>) {
        loop {
            self.open_when_due();
            let mut messages = match receiver.recv_timeout(Duration::from_millis(PUMP_MS)) {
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
                self.open_at = None;
                self.dirty = true;
            }
            Ok(Err(e)) => {
                eprintln!("the mat could not be opened, next try in {FACTORY_RETRY_MS} ms: {e}");
                self.retry_later();
            }
            Err(payload) => {
                let text = panic_text(payload.as_ref());
                eprintln!(
                    "the mat panicked while opening, next try in {FACTORY_RETRY_MS} ms: {text}"
                );
                self.sink.panicked(&text);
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
                Err(MatError::Restarting)
            }
        }
    }

    fn pump(&mut self) {
        let now = self.clock.now();
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match catch_unwind(AssertUnwindSafe(|| session.pump(now))) {
            Ok(pumped) => {
                for cue in pumped.sounds {
                    self.sink.sound(cue);
                }
                self.dirty |= pumped.changed;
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
        if self.sent_operator.as_ref() != Some(&operator) {
            self.sink.operator(&operator);
            self.sent_operator = Some(operator.clone());
        }
        if self.sent_board.as_ref() != Some(&board) {
            self.sink.board(&board);
            self.sent_board = Some(board.clone());
        }
        let mut latest = lock(&self.latest);
        latest.operator = Some(operator);
        latest.board = Some(board);
    }

    /// The session is dropped and the mat opened again at once from what is on disk.
    fn crashed(&mut self, payload: &(dyn std::any::Any + Send)) {
        let text = panic_text(payload);
        eprintln!("the mat stopped on a panic and is opened again from its journal: {text}");
        self.sink.panicked(&text);
        let session = self.session.take();
        // A session that panics while it is dropped is gone all the same.
        let _ = catch_unwind(AssertUnwindSafe(move || drop(session)));
        self.open_at = Some(Instant::now());
        self.open_when_due();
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

    use super::*;

    use std::collections::VecDeque;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use champ_bout::{
        BoutState, Capabilities, ClockTime, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo,
        DeviceKind, Journal, JudgingDevice, Mode, RecordBody,
    };
    use champ_store::{bout_journal, Store};

    use crate::device_slot::{DeviceSlot, HardwareDevice, HardwareFactory, LinkLine};
    use crate::training::create_training_tournament;
    use crate::Lang;

    // ---- a scripted box ----

    #[derive(Clone, Default)]
    struct Fake {
        queue: Arc<Mutex<VecDeque<DeviceEvent>>>,
        /// A slow disk: each state the session takes costs this long.
        slow_ms: Arc<AtomicU64>,
        panic_next: Arc<AtomicBool>,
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
            Ok(())
        }
        fn poll(&mut self) -> Option<DeviceEvent> {
            let event = self.queue.lock().unwrap().pop_front()?;
            assert!(
                !self.panic_next.swap(false, Ordering::SeqCst),
                "a fault while the box was read"
            );
            if matches!(event, DeviceEvent::State(_)) {
                std::thread::sleep(Duration::from_millis(self.slow_ms.load(Ordering::SeqCst)));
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
        boards: Arc<Mutex<Vec<BoardView>>>,
        sounds: Arc<Mutex<Vec<SoundCue>>>,
        panics: Arc<Mutex<Vec<String>>>,
    }

    impl ViewSink for Seen {
        fn operator(&self, v: &OperatorView) {
            self.operators.lock().unwrap().push(v.clone());
        }
        fn board(&self, v: &BoardView) {
            self.boards.lock().unwrap().push(v.clone());
        }
        fn sound(&self, c: SoundCue) {
            self.sounds.lock().unwrap().push(c);
        }
        fn panicked(&self, text: &str) {
            self.panics.lock().unwrap().push(text.to_string());
        }
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "not in 10 s: {what}"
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

    fn mat() -> Mat {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("training.db");
        drop(create_training_tournament(&db, Lang::Ru, 11).unwrap());
        let fake = Fake::default();
        let seen = Seen::default();
        let handle = MatHandle::spawn(
            factory(db, dir.path().join("journals"), &fake),
            Box::new(seen.clone()),
            Box::new(SystemClock),
        );
        wait_until("the mat opens", || handle.operator_view().is_some());
        Mat {
            dir,
            fake,
            seen,
            handle,
        }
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
    fn burst_is_coalesced_and_the_last_view_arrives() {
        let mat = on_the_board();
        mat.fake.slow_ms.store(4, Ordering::SeqCst);
        mat.seen.boards.lock().unwrap().clear();
        // 160 states, a point each, spread over a little less than a second.
        let began = Instant::now();
        let mut pushed: u8 = 0;
        while pushed < 160 {
            let due = u8::try_from(began.elapsed().as_millis() * 160 / 960 + 1)
                .unwrap_or(u8::MAX)
                .min(160);
            while pushed < due {
                pushed += 1;
                mat.fake
                    .push(DeviceEvent::State(sparring(pushed, 90, true)));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        wait_until("the last state on the board", || {
            mat.seen.boards.lock().unwrap().last().and_then(red_cell) == Some(160)
        });
        std::thread::sleep(Duration::from_millis(3 * EMIT_MIN_MS));
        let boards = mat.seen.boards.lock().unwrap().clone();
        assert!(boards.len() <= 21, "{} boards", boards.len());
        assert!(boards.len() >= 2, "the burst went out in steps");
        assert_eq!(
            Some(boards.last().unwrap().clone()),
            mat.handle.board_view()
        );
        let path = journal_of(mat.dir.path());
        drop(mat.handle);
        let journaled = snapshots_in(&path);
        assert_eq!(journaled.len(), 161, "the idle board and every state");
        assert_eq!(journaled.last(), Some(&sparring(160, 90, true)));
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
            mat.handle
                .command(MatCommand::UndoResult { confirmed: false }),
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
            .command(MatCommand::SelectDivision(first))
            .unwrap();
        std::thread::sleep(Duration::from_millis(3 * EMIT_MIN_MS));
        assert_ne!(
            label(&mat),
            "Юноши, перенесено",
            "not read before the refresh"
        );
        mat.handle.command(MatCommand::Refresh).unwrap();
        wait_until("the new name", || {
            label(&mat).starts_with("Юноши, перенесено")
        });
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
        wait_until("the panic reported", || {
            !mat.seen.panics.lock().unwrap().is_empty()
        });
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
