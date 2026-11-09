//! Diagnostics have their own output to the hall window and never send commands to a mat session.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use champ_bout::{BoutState, DeviceEvent, JudgeId, JudgingDevice, LinkEvent, JUDGE_COUNT};
use champ_mat::{BoardView, LinkLine};
use champ_rachok::serial::{ftdi_connected_without_port, port_names, SelectedPorts};
use champ_rachok::RachokDevice;
use serde::Serialize;

use crate::board_window::MonitorInfo;
use crate::mat::{link_line, CommandError};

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
    pub test_picture: bool,
    pub simulation_allowed: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EquipmentScreen {
    Equipment,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct EquipmentPicture {
    screen: EquipmentScreen,
    pub judge: Option<JudgeId>,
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
}

impl JudgeLamps {
    fn observe(&mut self, event: &DeviceEvent, now: Instant) {
        match event {
            DeviceEvent::State(frame) => {
                if let Some(previous) = self
                    .last_frame
                    .as_ref()
                    .filter(|last| last.mode == frame.mode && last.round == frame.round)
                {
                    for judge in JudgeId::ALL {
                        let i = judge.index();
                        if previous.red.points[i] != frame.red.points[i]
                            || previous.blue.points[i] != frame.blue.points[i]
                        {
                            self.last_change[i] = Some(now);
                        }
                    }
                }
                self.last_frame = Some(frame.clone());
            }
            DeviceEvent::Link(LinkEvent::Lost | LinkEvent::Restarted) => *self = Self::default(),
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

#[derive(Default)]
pub(crate) struct EquipmentState {
    bout_on_board: bool,
    live_board: Option<BoardView>,
    picture: Option<EquipmentPicture>,
    lamps: JudgeLamps,
    hardware_link: Option<LinkLine>,
    /// An input-only reader while the equipment page is open with no tournament.
    probe: Option<RachokDevice>,
}

impl EquipmentState {
    pub(crate) fn allowed(&self) -> bool {
        !self.bout_on_board
    }

    pub(crate) fn has_picture(&self) -> bool {
        self.picture.is_some()
    }

    pub(crate) fn presentation(&self) -> Option<PresentedBoard> {
        if let Some(picture) = self.picture {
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
        on && self.picture.take().is_some()
    }

    pub(crate) fn opening_mat(&mut self) -> bool {
        self.stop_probe();
        self.reset_hardware_observation();
        self.live_board = None;
        self.set_bout_on_board(true)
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
        });
        Ok(())
    }

    pub(crate) fn reset_hardware_observation(&mut self) {
        self.hardware_link = None;
        self.lamps = JudgeLamps::default();
    }

    pub(crate) fn observe_hardware(&mut self, link: LinkLine, event: Option<&DeviceEvent>) {
        self.hardware_link = Some(link);
        if let Some(event) = event {
            self.lamps.observe(event, Instant::now());
        }
    }

    pub(crate) fn hardware_link(&self) -> Option<LinkLine> {
        self.hardware_link.clone()
    }

    pub(crate) fn active_judges(&self) -> Vec<JudgeId> {
        self.lamps.active_at(Instant::now())
    }

    pub(crate) fn stop_probe(&mut self) {
        if self.probe.take().is_some() {
            self.lamps = JudgeLamps::default();
        }
    }

    pub(crate) fn probe_link(&mut self, ports: &SelectedPorts) -> LinkLine {
        let probe = self
            .probe
            .get_or_insert_with(|| RachokDevice::start_with(Box::new(ports.clone()), None));
        while let Some(event) = probe.poll() {
            self.lamps.observe(&event, Instant::now());
        }
        link_line(probe.link_status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::Mode;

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
