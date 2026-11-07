//! Interface between the program and a judging device (hardware, emulator or manual entry).

use serde::{Deserialize, Serialize};

use crate::{BoutSetup, BoutState, Output, SetupError, SoundCue};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeviceKind {
    Hardware,
    Emulator,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub kind: DeviceKind,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkEvent {
    Connected(DeviceInfo),
    Lost,
    Restarted,
}

/// What a device sent that the program keeps but does not interpret. Opaque here: the hex is the
/// adapter's, and no result is ever read from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceRaw {
    TulCounters { hex: String },
    Unknown { hex: String },
    EventsDropped { count: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceEvent {
    State(BoutState),
    Sound(SoundCue),
    Link(LinkEvent),
    Raw(DeviceRaw),
}

/// `BoutSetup.rules` never reaches the device (the firmware does not know it);
/// the rules layer applies it on the program side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceCommand {
    SetupBout(BoutSetup),
    RestoreState(BoutState),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Capabilities {
    pub accepts_setup: bool,
    pub accepts_restore: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum DeviceError {
    #[error("the device is not connected")]
    NotConnected,
    #[error("the device does not support this command")]
    Unsupported,
    #[error("a bout is in progress on the device")]
    BoutInProgress,
    #[error("invalid bout setup: {0}")]
    InvalidSetup(#[from] SetupError),
}

/// What a device shows or sounds for the engine's outputs; the rest is for the operator's screen.
pub(crate) fn output_events(outputs: &[Output]) -> impl Iterator<Item = DeviceEvent> + '_ {
    outputs.iter().filter_map(|output| match output {
        Output::StateChanged(state) => Some(DeviceEvent::State(state.clone())),
        Output::Sound(cue) => Some(DeviceEvent::Sound(*cue)),
        Output::RuleTimerExpired { .. } | Output::Ignored { .. } => None,
    })
}

/// Poll-based so that a hardware implementation can feed a queue from its own
/// thread while the trait stays free of threads.
pub trait JudgingDevice {
    fn info(&self) -> DeviceInfo;
    fn capabilities(&self) -> Capabilities;
    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError>;
    /// Next queued event, first in first out; `None` when empty. Never blocks.
    fn poll(&mut self) -> Option<DeviceEvent>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Null;

    impl JudgingDevice for Null {
        fn info(&self) -> DeviceInfo {
            DeviceInfo {
                kind: DeviceKind::Manual,
                description: "null".into(),
            }
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                accepts_setup: false,
                accepts_restore: false,
            }
        }
        fn command(&mut self, _cmd: DeviceCommand) -> Result<(), DeviceError> {
            Err(DeviceError::Unsupported)
        }
        fn poll(&mut self) -> Option<DeviceEvent> {
            None
        }
    }

    #[test]
    fn trait_is_object_safe() {
        let mut d: Box<dyn JudgingDevice> = Box::new(Null);
        assert!(d.poll().is_none());
        assert_eq!(d.info().kind, DeviceKind::Manual);
        assert!(!d.capabilities().accepts_setup);
        let setup = BoutSetup::sparring(crate::ROUND_PRESETS[0]);
        assert_eq!(
            d.command(DeviceCommand::SetupBout(setup)),
            Err(DeviceError::Unsupported)
        );
    }

    #[test]
    fn device_events_serialize() {
        let events = [
            DeviceEvent::Link(LinkEvent::Lost),
            DeviceEvent::Link(LinkEvent::Connected(Null.info())),
            DeviceEvent::Sound(SoundCue::Stop),
        ];
        for ev in events {
            let json = serde_json::to_string(&ev).unwrap();
            assert_eq!(serde_json::from_str::<DeviceEvent>(&json).unwrap(), ev);
        }
    }

    #[test]
    fn setup_error_converts_into_device_error() {
        let e: DeviceError = SetupError::RoundsOutOfRange(0).into();
        assert_eq!(
            e,
            DeviceError::InvalidSetup(SetupError::RoundsOutOfRange(0))
        );
    }
}
