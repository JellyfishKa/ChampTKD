//! The judging device of a mat: the box, the emulator or manual entry, behind one interface.

use champ_bout::{
    DeviceError, DeviceKind, Edit, EditError, Emulator, Input, Journal, JudgingDevice,
    ManualAction, ManualDevice, Output, Ticks,
};
use serde::{Deserialize, Serialize};

/// What the link to the box is doing, for the operator's device line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkLine {
    /// No port for the box: not plugged in, or the link is lost.
    Searching,
    /// The box's USB chip is there without a port: its driver is missing (spec 6.2).
    DriverMissing,
    PortOpenSilent {
        port: String,
    },
    Connected {
        port: String,
    },
}

/// A completed write is not an acknowledgement from the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SetupStatus {
    Idle,
    Queued,
    WaitingForPort,
    WaitingForIdle,
    Written,
    WriteFailed,
    Refused,
    Uncertain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PanelCategory {
    pub full: u32,
    pub local: u8,
}

/// The box as the desktop shell wraps it; `champ-mat` never names the adapter itself.
pub trait HardwareDevice: JudgingDevice + Send {
    fn link_line(&self) -> LinkLine;
    fn setup_status(&self) -> SetupStatus {
        SetupStatus::Idle
    }
    fn setup_category(&self) -> Option<PanelCategory> {
        None
    }
    fn cancel_setup(&self) {}
}

/// Opens the box anew, for a switch back to it and after a restart of the program. The journal of
/// the bout on the board, when there is one, seeds the box's tracker
/// (`RachokDevice::resume_from`).
pub type HardwareFactory = Box<dyn FnMut(Option<&Journal>) -> Box<dyn HardwareDevice> + Send>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceChoice {
    /// The box; the shell falls back to the emulator when there is none.
    Auto,
    Hardware,
    Emulator,
    Manual,
}

pub enum DeviceSlot {
    Hardware(Box<dyn HardwareDevice>),
    Emulator(Emulator),
    Manual(ManualDevice),
}

impl DeviceSlot {
    pub fn device(&mut self) -> &mut dyn JudgingDevice {
        match self {
            DeviceSlot::Hardware(d) => d.as_mut(),
            DeviceSlot::Emulator(d) => d,
            DeviceSlot::Manual(d) => d,
        }
    }

    pub fn kind(&self) -> DeviceKind {
        match self {
            DeviceSlot::Hardware(_) => DeviceKind::Hardware,
            DeviceSlot::Emulator(_) => DeviceKind::Emulator,
            DeviceSlot::Manual(_) => DeviceKind::Manual,
        }
    }

    /// `None` for the emulator and manual entry, which have no link.
    pub fn link_line(&self) -> Option<LinkLine> {
        match self {
            DeviceSlot::Hardware(d) => Some(d.link_line()),
            DeviceSlot::Emulator(_) | DeviceSlot::Manual(_) => None,
        }
    }

    /// Brings the emulator's or manual entry's clock to `at`; the box keeps its own time.
    pub fn advance(&mut self, at: Ticks) {
        match self {
            DeviceSlot::Hardware(_) => {}
            DeviceSlot::Emulator(d) => {
                d.advance(at);
            }
            DeviceSlot::Manual(d) => {
                d.advance(at);
            }
        }
    }

    /// A press on the screen's handsets. The box is pressed only by its own handsets:
    /// `Unsupported`. Manual entry's own refusal comes back as it is.
    pub fn press(&mut self, input: Input, at: Ticks) -> Result<Result<(), EditError>, DeviceError> {
        Ok(self.press_with_output(input, at)?.map(|_| ()))
    }

    /// The phone must distinguish an engine refusal from a successful delivery.
    pub(crate) fn press_with_output(
        &mut self,
        input: Input,
        at: Ticks,
    ) -> Result<Result<Vec<Output>, EditError>, DeviceError> {
        match self {
            DeviceSlot::Hardware(_) => Err(DeviceError::Unsupported),
            DeviceSlot::Emulator(d) => Ok(Ok(d.press(input, at))),
            DeviceSlot::Manual(d) => Ok(d.act(ManualAction::Press(input), at)),
        }
    }

    /// An edit of the board, which only manual entry takes: the box and the emulator model a
    /// device that has no such thing, so they are `Unsupported`.
    pub fn edit(&mut self, edit: Edit, at: Ticks) -> Result<Result<(), EditError>, DeviceError> {
        match self {
            DeviceSlot::Hardware(_) | DeviceSlot::Emulator(_) => Err(DeviceError::Unsupported),
            DeviceSlot::Manual(d) => Ok(d.act(ManualAction::Edit(edit), at).map(|_| ())),
        }
    }
}
