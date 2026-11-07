//! The device as the program sees it: a command gate over the reader thread and a queue to poll.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use champ_bout::guesses::DEVICE_APPLIES_RESTORE;
use champ_bout::{
    BoutState, Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, DeviceKind,
    JudgingDevice,
};

use crate::link::{lock, LinkStatus, Ports, Reader, Shared, DEVICE_NAME};
use crate::queue::{EventQueue, LatencyStats, QUEUE_CAPACITY};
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
        let queue = Arc::new(EventQueue::new(QUEUE_CAPACITY));
        let shared = Arc::new(Mutex::new(Shared {
            tracker: resume.map_or_else(Tracker::new, Tracker::resume),
            status: LinkStatus::Searching,
            setup: None,
            written_to: None,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let reader = Reader::new(ports, queue.clone(), shared.clone(), stop.clone());
        let thread = std::thread::spawn(move || reader.run());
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
            // Capture check 1 has not been run, see `DEVICE_APPLIES_RESTORE`.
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
