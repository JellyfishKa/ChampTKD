//! The device as the program sees it: a command gate over the reader thread and a queue to poll.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use champ_bout::guesses::DEVICE_APPLIES_RESTORE;
use champ_bout::{
    BoutState, Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, DeviceKind,
    Journal, JudgingDevice, LinkEvent,
};

use crate::link::{lock, LinkStatus, Ports, Reader, Shared, DEVICE_NAME};
use crate::queue::{EventQueue, QUEUE_CAPACITY};
use crate::serial::SerialPorts;
use crate::tracker::Tracker;

pub struct RachokDevice {
    queue: Arc<EventQueue>,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl RachokDevice {
    pub fn start() -> RachokDevice {
        RachokDevice::start_with(Box::new(SerialPorts), None)
    }

    /// `resume`: the journal's last state after a program restart (spec 4.4).
    pub fn start_with(ports: Box<dyn Ports>, resume: Option<BoutState>) -> RachokDevice {
        RachokDevice::spawn(ports, resume.map_or_else(Tracker::new, Tracker::resume))
    }

    /// After a program restart, from the bout's journal: its last state, and in a tul-like meeting
    /// the stages of the attempt on the board (`Tracker::resume_with`).
    pub fn resume_from(ports: Box<dyn Ports>, journal: &Journal) -> RachokDevice {
        let tracker = match journal.last_state() {
            Some(last) => Tracker::resume_with(last.clone(), journal.derived_tul().as_ref()),
            None => Tracker::new(),
        };
        RachokDevice::spawn(ports, tracker)
    }

    /// A panic in the reader would leave `poll` empty for good: it goes out as `Lost` instead.
    fn spawn(ports: Box<dyn Ports>, tracker: Tracker) -> RachokDevice {
        let queue = Arc::new(EventQueue::new(QUEUE_CAPACITY));
        let shared = Arc::new(Mutex::new(Shared {
            tracker,
            status: LinkStatus::Searching,
            setup: None,
            written_to: None,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let reader = Reader::new(ports, queue.clone(), shared.clone(), stop.clone());
        let thread = std::thread::spawn({
            let (queue, shared) = (queue.clone(), shared.clone());
            move || {
                if catch_unwind(AssertUnwindSafe(|| reader.run())).is_err() {
                    eprintln!("{DEVICE_NAME}: the reader thread stopped on a panic; link lost");
                    lock(&shared).status = LinkStatus::Searching;
                    queue.push(DeviceEvent::Link(LinkEvent::Lost));
                }
            }
        });
        RachokDevice {
            queue,
            shared,
            stop,
            thread: Some(thread),
        }
    }

    /// For the equipment check screen.
    pub fn link_status(&self) -> LinkStatus {
        lock(&self.shared).status.clone()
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
            accepts_restore: DEVICE_APPLIES_RESTORE,
        }
    }

    /// A setup is stored here and written by the thread. The gate and `expect_mode` go under one lock:
    /// a refused setup changes nothing, and no frame can come between the two.
    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
        match cmd {
            DeviceCommand::SetupBout(setup) => {
                let mut shared = lock(&self.shared);
                if shared.tracker.bout_in_progress() {
                    return Err(DeviceError::BoutInProgress);
                }
                setup.validate()?;
                shared.tracker.expect_mode(setup.mode);
                shared.setup = Some(setup);
                shared.written_to = None;
                Ok(())
            }
            // Capture check 1 has not been run, see `DEVICE_APPLIES_RESTORE`: `B2` is never sent while
            // it is false. After a power cut the operator continues by hand (`ManualDevice::take_over`).
            DeviceCommand::RestoreState(_) => Err(DeviceError::Unsupported),
        }
    }

    fn poll(&mut self) -> Option<DeviceEvent> {
        self.queue.pop()
    }
}

impl Drop for RachokDevice {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{SideCells, StateFrame};
    use crate::link::Port;
    use champ_bout::{BoutSetup, Mode, ROUND_PRESETS};
    use std::collections::VecDeque;
    use std::io;
    use std::time::{Duration, Instant};

    type Written = Arc<Mutex<Vec<Vec<u8>>>>;

    /// One port whose reads hand out `sends` one at a time, `gap_ms` apart, then nothing.
    struct Scripted {
        sends: Mutex<Option<VecDeque<Vec<u8>>>>,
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
            let sends = self.sends.lock().unwrap().take();
            let sends = sends.ok_or(io::ErrorKind::NotFound)?;
            Ok(Box::new(ScriptedPort {
                sends,
                gap_ms: self.gap_ms,
                next_at: Instant::now(),
                written: self.written.clone(),
            }))
        }
    }

    fn scripted(sends: Vec<Vec<u8>>, gap_ms: u64) -> (Box<Scripted>, Written) {
        let written = Written::default();
        let ports = Scripted {
            sends: Mutex::new(Some(sends.into())),
            gap_ms,
            written: written.clone(),
        };
        (Box::new(ports), written)
    }

    struct Panicking;

    impl Ports for Panicking {
        fn candidates(&self) -> Vec<String> {
            panic!("a port list that fails");
        }

        fn open(&self, _: &str) -> io::Result<Box<dyn Port>> {
            Err(io::ErrorKind::NotFound.into())
        }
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
    fn a_panic_in_the_reader_is_a_lost_link() {
        let mut d = RachokDevice::start_with(Box::new(Panicking), None);
        wait_for(&mut d, |e| *e == DeviceEvent::Link(LinkEvent::Lost));
        assert_eq!(d.link_status(), LinkStatus::Searching);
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
}
