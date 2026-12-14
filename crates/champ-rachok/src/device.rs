//! The device as the program sees it: a command gate over the reader thread and a queue to poll.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use champ_bout::guesses::{DEVICE_APPLIES_RESTORE, SIDE_A_IS_RED};
use champ_bout::{
    BoutState, Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, DeviceKind,
    Journal, JudgingDevice, LinkEvent, Mode, RecordBody, SideState, SoundCue,
};

use crate::frame::{encode_restore, SideCells, StateFrame};
use crate::link::{
    lock, LineClock, LinkStatus, PendingRestore, Ports, Reader, Shared, SystemLineClock,
    DEVICE_NAME,
};
use crate::queue::{EventQueue, LatencyStats, QUEUE_CAPACITY};
use crate::serial::SerialPorts;
use crate::tracker::Tracker;
use crate::tx::{next_id, PendingSetup, SetupStatus};

pub struct RachokDevice {
    queue: Arc<EventQueue>,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// `DEVICE_APPLIES_RESTORE`; tests drive the restore path with it set.
    applies_restore: bool,
}

/// A board as the `B0` frame the device would show for it, the frame a `B2` is cut from.
fn device_frame(state: &BoutState) -> StateFrame {
    let side = |s: &SideState| SideCells {
        cells: s.points,
        remarks: s.remarks,
        warnings: s.warnings,
    };
    let (a, b) = if SIDE_A_IS_RED {
        (side(&state.red), side(&state.blue))
    } else {
        (side(&state.blue), side(&state.red))
    };
    let round = match state.mode {
        Mode::Tul => 0x37,
        Mode::TeamTul => 0x38,
        Mode::TraditionalSparring => 0x39,
        Mode::Sparring | Mode::TeamSparring => state.round,
    };
    StateFrame {
        minutes: state.timer.minutes,
        seconds: state.timer.seconds,
        a,
        b,
        round,
        votes: [state.votes.red, state.votes.draw, state.votes.blue],
        // Not in `B2`.
        flags: 0,
    }
}

/// The journal's last word on the round is `D4`: the bout ended there, after the last `B6 00`.
fn stop_after_round_start(journal: &Journal) -> bool {
    let last_cue = journal.records().iter().rev().find_map(|r| match r.body {
        RecordBody::Sound(cue @ (SoundCue::Stop | SoundCue::Silence)) => Some(cue),
        _ => None,
    });
    last_cue == Some(SoundCue::Stop)
}

/// Between restarts of a reader that panicked; the last repeats.
const PANIC_BACKOFF_MS: [u64; 3] = [250, 1_000, 5_000];
/// How often a backoff looks at the stop flag.
const STOP_POLL_MS: u64 = 20;

impl RachokDevice {
    pub fn start() -> RachokDevice {
        RachokDevice::start_with(Box::new(SerialPorts), None)
    }

    /// `resume`: the journal's last state after a program restart (spec 4.4).
    pub fn start_with(ports: Box<dyn Ports>, resume: Option<BoutState>) -> RachokDevice {
        RachokDevice::start_with_clock(ports, resume, Arc::new(SystemLineClock::new()))
    }

    /// As `start_with`, with every timer of the line on `clock`: a recording replayed at its
    /// recorded times instead of the wall clock's.
    pub fn start_with_clock(
        ports: Box<dyn Ports>,
        resume: Option<BoutState>,
        clock: Arc<dyn LineClock>,
    ) -> RachokDevice {
        let tracker = resume.map_or_else(Tracker::new, Tracker::resume);
        RachokDevice::spawn_on(ports, tracker, DEVICE_APPLIES_RESTORE, clock)
    }

    /// After a program restart, from the bout's journal: its last state, in a tul-like meeting the
    /// stages of the attempt on the board (`Tracker::resume_with`), and a `D4` it ended with.
    pub fn resume_from(ports: Box<dyn Ports>, journal: &Journal) -> RachokDevice {
        let mut tracker = match journal.last_state() {
            Some(last) => Tracker::resume_with(last.clone(), journal.derived_tul().as_ref()),
            None => Tracker::new(),
        };
        if stop_after_round_start(journal) {
            tracker.stop_was_heard();
        }
        RachokDevice::spawn(ports, tracker, DEVICE_APPLIES_RESTORE)
    }

    /// A panic in the reader never leaves a dead device: it goes out as `Lost`, is logged, and the
    /// reader starts again after a backoff with the tracker resumed from the last state.
    fn spawn(ports: Box<dyn Ports>, tracker: Tracker, applies_restore: bool) -> RachokDevice {
        RachokDevice::spawn_on(
            ports,
            tracker,
            applies_restore,
            Arc::new(SystemLineClock::new()),
        )
    }

    fn spawn_on(
        ports: Box<dyn Ports>,
        tracker: Tracker,
        applies_restore: bool,
        clock: Arc<dyn LineClock>,
    ) -> RachokDevice {
        let queue = Arc::new(EventQueue::with_clock(QUEUE_CAPACITY, clock.clone()));
        let shared = Arc::new(Mutex::new(Shared {
            tracker,
            status: LinkStatus::Searching,
            setup: None,
            setup_status: SetupStatus::Idle,
            setup_category: None,
            restore: None,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let mut reader = Reader::new(ports, queue.clone(), shared.clone(), stop.clone(), clock);
        let thread = std::thread::spawn({
            let (queue, shared, stop) = (queue.clone(), shared.clone(), stop.clone());
            move || {
                for panics in 0.. {
                    if catch_unwind(AssertUnwindSafe(|| reader.run())).is_ok() {
                        return;
                    }
                    let backoff_ms = PANIC_BACKOFF_MS[panics.min(PANIC_BACKOFF_MS.len() - 1)];
                    tracing::error!(backoff_ms, "panel reader panicked, reconnecting");
                    lock(&shared).tracker.resume_after_reader_panic();
                    reader.after_panic(backoff_ms);
                    queue.push(DeviceEvent::Link(LinkEvent::Lost));
                    let mut waited = 0;
                    while waited < backoff_ms && !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(STOP_POLL_MS));
                        waited += STOP_POLL_MS;
                    }
                }
            }
        });
        RachokDevice {
            queue,
            shared,
            stop,
            thread: Some(thread),
            applies_restore,
        }
    }

    /// `B2` under `applies_restore`: only while nothing runs, cut by `encode_restore`, written once by
    /// the reader and checked against the next frames (`link::PendingRestore`).
    fn restore(&mut self, state: &BoutState) -> Result<(), DeviceError> {
        let id = next_id();
        if !self.applies_restore {
            // Capture check 1 has not been run, see `DEVICE_APPLIES_RESTORE`: `B2` is never sent.
            // After a power cut the operator continues by hand (`ManualDevice::take_over`).
            tracing::warn!(
                command = "B2",
                id,
                reason = "restore_disabled",
                "panel command refused"
            );
            return Err(DeviceError::Unsupported);
        }
        let mut shared = lock(&self.shared);
        shared.cancel_restore("superseded");
        if shared.tracker.bout_in_progress() {
            tracing::warn!(
                command = "B2",
                id,
                reason = "bout_in_progress",
                "panel command refused"
            );
            return Err(DeviceError::BoutInProgress);
        }
        let sent = device_frame(state);
        // A value equal to `B3` would end the frame early.
        let Some(bytes) = encode_restore(&sent) else {
            tracing::warn!(
                command = "B2",
                id,
                reason = "invalid_field",
                "panel command refused"
            );
            return Err(DeviceError::Unsupported);
        };
        tracing::info!(
            command = "B2",
            id,
            len = bytes.len(),
            "panel command queued"
        );
        shared.restore = Some(PendingRestore::new(id, bytes, sent));
        Ok(())
    }

    /// For the equipment check screen.
    pub fn link_status(&self) -> LinkStatus {
        lock(&self.shared).status.clone()
    }

    /// State of the current B1 request. A driver write does not prove application.
    pub fn setup_status(&self) -> SetupStatus {
        lock(&self.shared).setup_status
    }

    /// Mapping for this request, not evidence that the panel displayed a number.
    pub fn setup_category(&self) -> Option<crate::PanelCategory> {
        lock(&self.shared).setup_category
    }

    /// Retire the meeting's pending writes and any automatic restart replay.
    /// A write already handed to the driver cannot be recalled.
    pub fn cancel_setup(&self) {
        lock(&self.shared).cancel_setup("meeting_closed");
    }

    /// From the read that completed a frame to `poll` returning its event, over all events so far.
    pub fn latency(&self) -> LatencyStats {
        self.queue.latency()
    }
}

impl JudgingDevice for RachokDevice {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Hardware,
            description: DEVICE_NAME.to_string(),
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: self.applies_restore,
        }
    }

    /// A setup is stored here and written by the thread. The gate and `expect_mode` go under one lock:
    /// a refused setup never changes the tracker or leaves a stale command to send later.
    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
        match cmd {
            DeviceCommand::SetupBout(setup) => {
                let id = next_id();
                let mut shared = lock(&self.shared);
                shared.cancel_setup("superseded");
                shared.setup_category = crate::PanelCategory::from_label(&setup.category);
                if let Some(category) = shared.setup_category {
                    tracing::info!(
                        command = "B1", id, category = category.full,
                        panel_category = category.local, shortened = true,
                        mapping = %format_args!("{:05} -> {:02}", category.full, category.local),
                        "panel category uses only the last two digits"
                    );
                }
                if shared.tracker.bout_in_progress() {
                    shared.setup_status = SetupStatus::Refused;
                    tracing::warn!(
                        command = "B1",
                        id,
                        reason = "bout_in_progress",
                        category = crate::outgoing::category_code(&setup.category).unwrap_or("-"),
                        bout = setup.bout_number,
                        "panel command refused"
                    );
                    return Err(DeviceError::BoutInProgress);
                }
                if let Err(error) = setup.validate() {
                    shared.setup_status = SetupStatus::Refused;
                    tracing::warn!(
                        command = "B1",
                        id,
                        reason = "invalid_setup",
                        category = crate::outgoing::category_code(&setup.category).unwrap_or("-"),
                        bout = setup.bout_number,
                        ?error,
                        "panel command refused"
                    );
                    return Err(error.into());
                }
                shared.tracker.expect_mode(setup.mode);
                shared.setup = Some(PendingSetup::new(id, &setup));
                shared.setup_status = SetupStatus::Queued;
                Ok(())
            }
            DeviceCommand::RestoreState(state) => self.restore(&state),
        }
    }

    fn poll(&mut self) -> Option<DeviceEvent> {
        self.queue.pop()
    }
}

impl Drop for RachokDevice {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        lock(&self.shared).cancel_setup("reader_stopped");
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::link::Port;
    use champ_bout::{BoutSetup, ClockTime, UnixMillis, ROUND_PRESETS};
    use std::collections::VecDeque;
    use std::io;
    use std::time::{Duration, Instant};

    type Written = Arc<Mutex<Vec<Vec<u8>>>>;

    /// An empty send in a script: the read panics there.
    const PANIC: Vec<u8> = Vec::new();

    /// One port, one script per open: reads hand out the sends one at a time, `gap_ms` apart, then
    /// nothing.
    struct Scripted {
        opens: Mutex<VecDeque<VecDeque<Vec<u8>>>>,
        gap_ms: u64,
        written: Written,
    }

    struct ScriptedPort {
        sends: VecDeque<Vec<u8>>,
        gap_ms: u64,
        next_at: Instant,
        written: Written,
    }

    impl Port for ScriptedPort {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_millis(5));
            if Instant::now() < self.next_at {
                return Ok(0);
            }
            let Some(send) = self.sends.pop_front() else {
                return Ok(0);
            };
            assert!(!send.is_empty(), "an injected panic in the reader");
            self.next_at = Instant::now() + Duration::from_millis(self.gap_ms);
            buf[..send.len()].copy_from_slice(&send);
            Ok(send.len())
        }

        fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.written.lock().unwrap().push(bytes.to_vec());
            Ok(())
        }
    }

    impl Ports for Scripted {
        fn candidates(&self) -> Vec<String> {
            vec!["COM3".into()]
        }

        fn open(&self, _: &str) -> io::Result<Box<dyn Port>> {
            let sends = self.opens.lock().unwrap().pop_front();
            let sends = sends.ok_or(io::ErrorKind::NotFound)?;
            Ok(Box::new(ScriptedPort {
                sends,
                gap_ms: self.gap_ms,
                next_at: Instant::now(),
                written: self.written.clone(),
            }))
        }
    }

    fn scripted_opens(opens: Vec<Vec<Vec<u8>>>, gap_ms: u64) -> (Box<Scripted>, Written) {
        let written = Written::default();
        let ports = Scripted {
            opens: Mutex::new(opens.into_iter().map(VecDeque::from).collect()),
            gap_ms,
            written: written.clone(),
        };
        (Box::new(ports), written)
    }

    fn scripted(sends: Vec<Vec<u8>>, gap_ms: u64) -> (Box<Scripted>, Written) {
        scripted_opens(vec![sends], gap_ms)
    }

    /// One `B0` send as the line carries it.
    fn send_of(f: StateFrame) -> Vec<u8> {
        let raw = f.encode();
        [raw.to_vec(), raw.to_vec(), vec![0xB3], vec![0xFF; 6]].concat()
    }

    fn frame(minutes: u8, seconds: u8, round: u8) -> StateFrame {
        let empty = SideCells {
            cells: [0; 5],
            remarks: 0,
            warnings: 0,
        };
        StateFrame {
            minutes,
            seconds,
            a: empty,
            b: empty,
            round,
            votes: [0; 3],
            flags: 0,
        }
    }

    fn wait_for(d: &mut RachokDevice, pred: impl Fn(&DeviceEvent) -> bool) -> Vec<DeviceEvent> {
        let began = Instant::now();
        let mut seen = vec![];
        while began.elapsed() < Duration::from_secs(5) {
            while let Some(event) = d.poll() {
                let hit = pred(&event);
                seen.push(event);
                if hit {
                    return seen;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("not seen in 5 s: {seen:#?}");
    }

    fn setups_in(written: &Written) -> usize {
        let written = written.lock().unwrap();
        written
            .iter()
            .filter(|w| w[0] == 0xB1 && w.len() == 50)
            .count()
    }

    #[test]
    fn restore_is_refused_while_the_check_is_open() {
        let (ports, written) = scripted(vec![send_of(frame(2, 0, 2))], 0);
        let mut d = RachokDevice::start_with(ports, None);
        assert!(!d.capabilities().accepts_restore);
        assert_eq!(
            d.command(DeviceCommand::RestoreState(BoutState::blank(
                Mode::Sparring
            ))),
            Err(DeviceError::Unsupported)
        );
        wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)));
        assert!(
            written.lock().unwrap().iter().all(|w| w[0] != 0xB2),
            "B2 is never sent"
        );
    }

    #[test]
    fn a_panic_in_the_reader_is_lost_then_the_reader_goes_on_from_the_last_state() {
        let mut mid = frame(1, 20, 1);
        mid.a.cells[0] = 3;
        let (ports, _) = scripted_opens(vec![vec![send_of(mid), PANIC], vec![send_of(mid)]], 50);
        let mut d = RachokDevice::start_with(ports, None);
        let seen = wait_for(&mut d, |e| *e == DeviceEvent::Link(LinkEvent::Lost));
        assert!(seen.iter().any(|e| matches!(e, DeviceEvent::State(_))));
        assert_eq!(
            d.command(DeviceCommand::SetupBout(BoutSetup::sparring(
                ROUND_PRESETS[0]
            ))),
            Err(DeviceError::BoutInProgress),
            "the tracker resumed from the last state, not a frozen one"
        );
        wait_for(&mut d, |e| {
            matches!(e, DeviceEvent::Link(LinkEvent::Connected(_)))
        });
        assert_eq!(
            d.link_status(),
            LinkStatus::Connected {
                port: "COM3".into()
            }
        );
    }

    #[test]
    fn a_power_cycled_box_gets_the_setup_again_on_the_same_port() {
        let mut mid = frame(1, 20, 1);
        mid.a.cells[0] = 3;
        let sends = vec![
            send_of(frame(2, 0, 2)),
            send_of(mid),
            send_of(frame(2, 0, 2)),
            send_of(frame(2, 0, 2)),
        ];
        let (ports, written) = scripted(sends, 300);
        let mut d = RachokDevice::start_with(ports, None);
        d.command(DeviceCommand::SetupBout(BoutSetup::sparring(
            ROUND_PRESETS[0],
        )))
        .unwrap();
        wait_for(&mut d, |e| *e == DeviceEvent::Link(LinkEvent::Restarted));
        let began = Instant::now();
        while setups_in(&written) < 2 {
            assert!(
                began.elapsed() < Duration::from_secs(5),
                "written once only"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn resume_from_the_journal_seeds_the_meeting() {
        let tul = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul);
        let mut j = Journal::new();
        j.record_setup(champ_bout::UnixMillis(0), tul);
        let mut result = BoutState::blank(Mode::Tul);
        result.red.points = [100; 5];
        result.blue.points = [100; 5];
        result.timer.seconds = 1;
        j.record_snapshot(champ_bout::UnixMillis(1), result.clone());
        result.timer.seconds = 3;
        result.red.points[4] = 0;
        result.blue.points[4] = 0;
        j.record_snapshot(champ_bout::UnixMillis(2), result);
        let mut clear = frame(0, 0, 0x37);
        clear.votes = [0, 5, 0];
        let (ports, _) = scripted(vec![send_of(clear)], 0);
        let mut d = RachokDevice::resume_from(ports, &j);
        let seen = wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)));
        let Some(DeviceEvent::State(s)) = seen.last() else {
            unreachable!()
        };
        assert_eq!(
            s.round, 2,
            "the tie on the journal's stages makes the next attempt"
        );
    }

    #[test]
    fn resume_from_a_journal_ending_on_d4_takes_the_clear_for_no_reset() {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(0), BoutSetup::sparring(ROUND_PRESETS[0]));
        let mut ended = BoutState::blank(Mode::Sparring);
        ended.timer.minutes = 1;
        ended.red.warnings = 3;
        j.record_sound(UnixMillis(1), SoundCue::Silence);
        j.record_snapshot(UnixMillis(2), ended);
        let resumed_on_the_clear = |j: &Journal| {
            let (ports, _) = scripted(vec![send_of(frame(2, 0, 2))], 0);
            let mut d = RachokDevice::resume_from(ports, j);
            wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)))
                .contains(&DeviceEvent::Link(LinkEvent::Restarted))
        };
        assert!(
            resumed_on_the_clear(&j),
            "with no D4 in the journal: a reset"
        );
        j.record_sound(UnixMillis(3), SoundCue::Stop);
        assert!(!resumed_on_the_clear(&j), "the bout ended by D4");
        j.record_sound(UnixMillis(4), SoundCue::Silence);
        assert!(resumed_on_the_clear(&j), "a round began after it");
    }

    fn restoring(sends: Vec<Vec<u8>>) -> (RachokDevice, Written) {
        let (ports, written) = scripted(sends, 300);
        (RachokDevice::spawn(ports, Tracker::new(), true), written)
    }

    fn restored_board() -> BoutState {
        let mut state = BoutState::blank(Mode::Sparring);
        state.timer = ClockTime {
            minutes: 1,
            seconds: 20,
        };
        state.red.points[0] = 3;
        state.blue.remarks = 1;
        state
    }

    fn b2s_in(written: &Written) -> Vec<Vec<u8>> {
        let written = written.lock().unwrap();
        written.iter().filter(|w| w[0] == 0xB2).cloned().collect()
    }

    #[test]
    fn with_the_check_passed_a_restore_is_written_once_and_checked() {
        let shown = device_frame(&restored_board());
        let sends = vec![send_of(frame(2, 0, 2)), send_of(shown), send_of(shown)];
        let (mut d, written) = restoring(sends);
        assert!(d.capabilities().accepts_restore);
        wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)));
        d.command(DeviceCommand::RestoreState(restored_board()))
            .unwrap();
        let seen = wait_for(
            &mut d,
            |e| matches!(e, DeviceEvent::State(s) if s.red.points[0] == 3),
        );
        assert!(!seen.contains(&DeviceEvent::Link(LinkEvent::Restarted)));
        std::thread::sleep(Duration::from_millis(400));
        let b2s = b2s_in(&written);
        assert_eq!(b2s, vec![encode_restore(&shown).unwrap().to_vec()]);
        while let Some(event) = d.poll() {
            assert_ne!(event, DeviceEvent::Link(LinkEvent::Restarted));
        }
    }

    #[test]
    fn a_restore_the_device_does_not_show_keeps_the_fallback() {
        let idle = send_of(frame(2, 0, 2));
        let (mut d, written) = restoring(vec![idle.clone(), idle.clone(), idle.clone(), idle]);
        wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)));
        d.command(DeviceCommand::RestoreState(restored_board()))
            .unwrap();
        wait_for(&mut d, |e| *e == DeviceEvent::Link(LinkEvent::Restarted));
        assert_eq!(b2s_in(&written).len(), 1);
    }

    #[test]
    fn a_restore_is_refused_in_a_bout_and_for_a_value_that_ends_the_frame() {
        let mut mid = frame(1, 20, 1);
        mid.a.cells[0] = 3;
        let (mut d, _) = restoring(vec![send_of(mid)]);
        wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)));
        assert_eq!(
            d.command(DeviceCommand::RestoreState(restored_board())),
            Err(DeviceError::BoutInProgress)
        );

        let (mut d, _) = restoring(vec![send_of(frame(2, 0, 2))]);
        wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)));
        let mut tul = BoutState::blank(Mode::Tul);
        tul.red.points[0] = 0xB3;
        assert_eq!(
            d.command(DeviceCommand::RestoreState(tul)),
            Err(DeviceError::Unsupported)
        );
    }
}
