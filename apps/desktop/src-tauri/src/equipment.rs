//! Diagnostics have their own output to the hall window and never send commands to a mat session.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use champ_bout::{BoutState, DeviceEvent, DeviceRaw, JudgeId, JudgingDevice, Mode, JUDGE_COUNT};
use champ_mat::{BoardView, LinkLine};
use champ_rachok::serial::{ftdi_connected_without_port, port_names, SelectedPorts};
use champ_rachok::RachokDevice;
use serde::Serialize;

use crate::board_window::MonitorInfo;
use crate::mat::{link_line, CommandError};

mod handsets;
pub use handsets::{HandsetAction, HandsetCheck};

const LAMP_ON_FOR: Duration = Duration::from_millis(1_250);
const PORT_REFRESH: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EquipmentStatus {
    pub link: LinkLine,
    pub driver_missing: bool,
    pub sound: bool,
    pub monitors: Vec<MonitorInfo>,
    pub board_on: Option<String>,
    pub board_monitor: Option<String>,
    pub preview_on: bool,
    pub port_override: Option<String>,
    pub ports: Vec<String>,
    pub active_judges: Vec<JudgeId>,
    pub handset_check: HandsetCheck,
    pub test_picture: bool,
    pub simulation_allowed: bool,
    pub winner_display: crate::settings::WinnerDisplay,
    pub device: crate::settings::DeviceChoice,
    pub animations: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EquipmentScreen {
    Equipment,
}

#[derive(Debug, Clone, Serialize)]
pub struct EquipmentPicture {
    screen: EquipmentScreen,
    pub judge: Option<JudgeId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<EquipmentLive>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EquipmentLive {
    mode: &'static str,
    minutes: u8,
    seconds: u8,
    red: [u8; JUDGE_COUNT],
    blue: [u8; JUDGE_COUNT],
    round: u8,
    active_judges: Vec<JudgeId>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum PresentedBoard {
    Live(Box<BoardView>),
    Equipment(EquipmentPicture),
}

#[derive(Default)]
struct JudgeLamps {
    last_frame: Option<BoutState>,
    last_change: [Option<Instant>; JUDGE_COUNT],
    check: HandsetCheck,
}

impl JudgeLamps {
    fn reset(&mut self, reason: &str) {
        self.check.reset(reason);
        self.last_frame = None;
        self.last_change.fill(None);
    }

    fn observe(&mut self, event: &DeviceEvent, now: Instant) {
        match event {
            DeviceEvent::State(frame) => {
                if self
                    .last_frame
                    .as_ref()
                    .is_some_and(|last| !handsets::same_round(last, frame))
                {
                    self.reset("mode or round changed");
                }
                let changed = self
                    .last_frame
                    .as_ref()
                    .and_then(|last| handsets::changed_judge(last, frame));
                if let Some(judge) = changed {
                    self.last_change[judge.index()] = Some(now);
                }
                self.check.observe(frame, changed, now);
                self.last_frame = Some(frame.clone());
            }
            DeviceEvent::Link(_) => self.reset("link changed"),
            DeviceEvent::Raw(DeviceRaw::EventsDropped { .. }) => self.reset("input dropped"),
            _ => {}
        }
    }

    fn active_at(&self, now: Instant) -> Vec<JudgeId> {
        JudgeId::ALL
            .into_iter()
            .filter(|judge| {
                self.last_change[judge.index()]
                    .is_some_and(|at| now.duration_since(at) < LAMP_ON_FOR)
            })
            .collect()
    }
}

/// Slow OS inventory is guarded separately from the mat's frame and board observations.
#[derive(Default)]
pub(crate) struct PortInventory {
    checked: Option<Instant>,
    names: Vec<String>,
    driver_missing: bool,
}

impl PortInventory {
    pub(crate) fn read(&mut self) -> (Vec<String>, bool) {
        if self.checked.is_none_or(|at| at.elapsed() >= PORT_REFRESH) {
            self.names = port_names();
            self.driver_missing = ftdi_connected_without_port();
            self.checked = Some(Instant::now());
        }
        (self.names.clone(), self.driver_missing)
    }
}

pub(crate) type SharedEquipment = Arc<Mutex<EquipmentState>>;

/// The equipment under its lock. A reader stopped meanwhile is closed once the lock is released,
/// still before the caller's statement ends: closing joins its thread, and the mat's worker must
/// not wait on that for the lock.
pub(crate) struct EquipmentGuard<'a>(Option<MutexGuard<'a, EquipmentState>>);

pub(crate) fn lock(shared: &SharedEquipment) -> EquipmentGuard<'_> {
    EquipmentGuard(Some(shared.lock().unwrap_or_else(PoisonError::into_inner)))
}

impl Deref for EquipmentGuard<'_> {
    type Target = EquipmentState;
    fn deref(&self) -> &EquipmentState {
        self.0.as_ref().expect("held until dropped")
    }
}

impl DerefMut for EquipmentGuard<'_> {
    fn deref_mut(&mut self) -> &mut EquipmentState {
        self.0.as_mut().expect("held until dropped")
    }
}

impl Drop for EquipmentGuard<'_> {
    fn drop(&mut self) {
        let stopped = self
            .0
            .as_mut()
            .map(|state| std::mem::take(&mut state.stopped));
        drop(self.0.take());
        drop(stopped);
    }
}

#[derive(Default)]
pub(crate) struct EquipmentState {
    bout_on_board: bool,
    live_board: Option<BoardView>,
    picture: Option<EquipmentPicture>,
    lamps: JudgeLamps,
    hardware_link: Option<LinkLine>,
    /// An input-only reader while no mat needs the port or has a bout on the board.
    probe: Option<RachokDevice>,
    /// Readers stopped under the lock, closed once it is released (`EquipmentGuard`).
    stopped: Vec<RachokDevice>,
}

impl EquipmentState {
    pub(crate) fn allowed(&self) -> bool {
        !self.bout_on_board
    }

    pub(crate) fn has_picture(&self) -> bool {
        self.picture.is_some()
    }

    pub(crate) fn presentation(&self) -> Option<PresentedBoard> {
        if let Some(mut picture) = self.picture.clone() {
            picture.live = self.lamps.last_frame.as_ref().and_then(|frame| {
                let mode = match frame.mode {
                    Mode::Sparring | Mode::TeamSparring => "sparring",
                    Mode::Tul | Mode::TeamTul => "tul",
                    Mode::TraditionalSparring => return None,
                };
                Some(EquipmentLive {
                    mode,
                    minutes: frame.timer.minutes,
                    seconds: frame.timer.seconds,
                    red: frame.red.points,
                    blue: frame.blue.points,
                    round: frame.round,
                    active_judges: self.active_judges(),
                })
            });
            return Some(PresentedBoard::Equipment(picture));
        }
        self.live_board
            .as_ref()
            .map(|view| PresentedBoard::Live(Box::new(view.clone())))
    }

    pub(crate) fn set_live_board(&mut self, view: &BoardView) {
        self.live_board = Some(view.clone());
    }

    /// A real bout immediately takes the hall window back, including after recovery.
    pub(crate) fn set_bout_on_board(&mut self, on: bool) -> bool {
        self.bout_on_board = on;
        if on {
            self.stop_probe();
            return self.picture.take().is_some();
        }
        false
    }

    pub(crate) fn opening_mat(&mut self) -> bool {
        self.release_hardware();
        self.live_board = None;
        self.set_bout_on_board(true)
    }

    pub(crate) fn closing_mat(&mut self) {
        self.stop_probe();
        self.release_hardware();
        self.live_board = None;
        self.picture = None;
        self.bout_on_board = false;
    }

    pub(crate) fn require_idle(&self) -> Result<(), CommandError> {
        if self.allowed() {
            Ok(())
        } else {
            Err(CommandError::new(
                "BoutRunning",
                "the mat is not ready for an equipment test",
            ))
        }
    }

    pub(crate) fn set_picture(&mut self, on: bool) -> Result<(), CommandError> {
        if on {
            self.show_picture(None)
        } else {
            self.picture = None;
            Ok(())
        }
    }

    pub(crate) fn simulate(&mut self, judge: JudgeId) -> Result<(), CommandError> {
        self.show_picture(Some(judge))
    }

    fn show_picture(&mut self, judge: Option<JudgeId>) -> Result<(), CommandError> {
        self.require_idle()?;
        self.picture = Some(EquipmentPicture {
            screen: EquipmentScreen::Equipment,
            judge,
            live: None,
        });
        Ok(())
    }

    pub(crate) fn claim_hardware(&mut self) {
        self.stop_probe();
        self.hardware_link = Some(LinkLine::Searching);
    }

    pub(crate) fn release_hardware(&mut self) {
        if self.hardware_link.take().is_some() {
            self.lamps.reset("hardware released");
        }
    }

    pub(crate) fn observe_hardware(&mut self, link: LinkLine, event: Option<&DeviceEvent>) {
        if self.hardware_link.as_ref() != Some(&link) {
            self.lamps.reset("port changed");
        }
        self.hardware_link = Some(link);
        if let Some(event) = event {
            self.lamps.observe(event, Instant::now());
        }
    }

    pub(crate) fn hardware_link(&self) -> Option<LinkLine> {
        self.hardware_link.clone()
    }

    pub(crate) fn may_probe(&self) -> bool {
        self.allowed() && self.hardware_link.is_none()
    }

    pub(crate) fn active_judges(&self) -> Vec<JudgeId> {
        self.lamps.active_at(Instant::now())
    }

    pub(crate) fn handset_check(&mut self) -> HandsetCheck {
        self.lamps.check.expire(Instant::now());
        self.lamps.check.clone()
    }

    pub(crate) fn check_handsets(
        &mut self,
        action: HandsetAction,
        expected: Option<JudgeId>,
    ) -> Result<(), CommandError> {
        self.require_idle()?;
        // Consume buffered frames before arming a step. An earlier press must
        // never be credited to a judge who has not been prompted yet.
        self.drain_probe();
        self.lamps.check.act(action, expected, Instant::now())
    }

    fn drain_probe(&mut self) -> LinkLine {
        if let Some(probe) = self.probe.as_mut() {
            while let Some(event) = probe.poll() {
                self.lamps.observe(&event, Instant::now());
            }
            return link_line(probe.link_status());
        }
        LinkLine::Searching
    }

    /// The reader is closed when the lock is released, not here.
    pub(crate) fn stop_probe(&mut self) {
        self.lamps.reset("reader stopped");
        if let Some(probe) = self.probe.take() {
            self.stopped.push(probe);
        }
    }

    pub(crate) fn input_link(&mut self, ports: &SelectedPorts, idle: bool) -> LinkLine {
        if let Some(link) = self.hardware_link() {
            return link;
        }
        if !idle || !self.may_probe() {
            self.stop_probe();
            return LinkLine::Searching;
        }
        self.probe
            .get_or_insert_with(|| RachokDevice::start_with(Box::new(ports.clone()), None));
        self.drain_probe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::LinkEvent;

    #[test]
    fn the_test_board_follows_hardware_mode_and_clears_on_link_loss() {
        let mut equipment = EquipmentState::default();
        equipment.set_picture(true).unwrap();
        let mut frame = BoutState::blank(Mode::Sparring);
        equipment
            .lamps
            .observe(&DeviceEvent::State(frame.clone()), Instant::now());
        frame.red.points[0] = 1;
        equipment
            .lamps
            .observe(&DeviceEvent::State(frame), Instant::now());
        let Some(PresentedBoard::Equipment(picture)) = equipment.presentation() else {
            panic!("expected equipment presentation");
        };
        let live = picture.live.unwrap();
        assert_eq!(live.mode, "sparring");
        assert_eq!(live.red[0], 1);
        assert_eq!(live.active_judges, vec![JudgeId::ALL[0]]);

        equipment.lamps.observe(
            &DeviceEvent::State(BoutState::blank(Mode::Tul)),
            Instant::now(),
        );
        assert!(
            matches!(equipment.presentation(), Some(PresentedBoard::Equipment(picture))
            if picture.live.as_ref().is_some_and(|live| live.mode == "tul"))
        );
        equipment
            .lamps
            .observe(&DeviceEvent::Link(LinkEvent::Lost), Instant::now());
        assert!(
            matches!(equipment.presentation(), Some(PresentedBoard::Equipment(picture))
            if picture.live.is_none())
        );
    }
    use champ_rachok::{Port, Ports};
    use std::io;
    use std::sync::mpsc::{self, Sender};

    /// Tells when it is opened and closed; with the equipment, whether its lock was free then.
    struct ProbePort(Sender<&'static str>, Option<SharedEquipment>);

    impl Port for ProbePort {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_millis(2));
            Err(io::ErrorKind::TimedOut.into())
        }

        fn write_all(&mut self, _: &[u8]) -> io::Result<()> {
            panic!("the equipment reader must only listen");
        }
    }

    impl Drop for ProbePort {
        fn drop(&mut self) {
            let held = self.1.as_ref().is_some_and(|e| e.try_lock().is_err());
            let _ = self.0.send(if held {
                "closed under the lock"
            } else {
                "closed"
            });
        }
    }

    struct ProbePorts(Sender<&'static str>, Option<SharedEquipment>);

    impl Ports for ProbePorts {
        fn candidates(&self) -> Vec<String> {
            vec!["COM3".into()]
        }

        fn open(&self, _: &str) -> io::Result<Box<dyn Port>> {
            self.0.send("opened").unwrap();
            Ok(Box::new(ProbePort(self.0.clone(), self.1.clone())))
        }
    }

    /// The equipment with a diagnostic reader listening on its port.
    fn probing(watch_lock: bool) -> (SharedEquipment, mpsc::Receiver<&'static str>) {
        let (events, observed) = mpsc::channel();
        let shared = SharedEquipment::default();
        let watched = watch_lock.then(|| shared.clone());
        lock(&shared).probe = Some(RachokDevice::start_with(
            Box::new(ProbePorts(events, watched)),
            None,
        ));
        assert_eq!(
            observed.recv_timeout(Duration::from_secs(2)).unwrap(),
            "opened"
        );
        (shared, observed)
    }

    #[test]
    fn the_mat_releases_the_diagnostic_port_before_claiming_hardware() {
        let (shared, observed) = probing(false);
        lock(&shared).claim_hardware();
        assert_eq!(observed.try_recv().unwrap(), "closed");
        let equipment = lock(&shared);
        assert_eq!(equipment.hardware_link(), Some(LinkLine::Searching));
        assert!(equipment.probe.is_none());
    }

    #[test]
    fn a_stopped_reader_is_closed_after_the_lock_is_released() {
        let (shared, observed) = probing(true);
        lock(&shared).stop_probe();
        assert_eq!(observed.try_recv().unwrap(), "closed");

        let (shared, observed) = probing(true);
        // No test picture was on the board.
        assert!(!lock(&shared).set_bout_on_board(true));
        assert_eq!(observed.try_recv().unwrap(), "closed");
    }

    #[test]
    fn lamps_track_the_changed_judge_then_expire() {
        let mut lamps = JudgeLamps::default();
        let now = Instant::now();
        let mut frame = BoutState::blank(Mode::Sparring);
        lamps.observe(&DeviceEvent::State(frame.clone()), now);
        frame.blue.points[2] = 3;
        lamps.observe(&DeviceEvent::State(frame), now);
        assert_eq!(lamps.active_at(now), [JudgeId::ALL[2]]);
        assert!(lamps.active_at(now + LAMP_ON_FOR).is_empty());
    }
}
