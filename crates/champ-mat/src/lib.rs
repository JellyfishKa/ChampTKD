//! One mat's work, without the desktop shell: roster and bout setup, the journal's results in the
//! bracket, the device and the session that runs the mat.
#![forbid(unsafe_code)]

pub mod bridge;
pub mod device_slot;
pub mod recovery;
pub mod results;
pub mod roster;
pub mod session;
pub mod setup;
pub mod views;

pub use device_slot::{DeviceChoice, DeviceSlot, HardwareDevice, HardwareFactory, LinkLine};
pub use recovery::Banner;
pub use roster::Roster;
pub use session::{Hint, MatCommand, MatError, MatSession, PromptId, Pumped, ShownPrompt};
pub use setup::{board_category, bout_setup, category_label, device_mode, Lang, SetupMapError};
pub use views::{BoardView, OperatorView, PrimaryAction};
