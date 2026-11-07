//! One mat's work, without the desktop shell: roster and bout setup first.
#![forbid(unsafe_code)]

pub mod bridge;
pub mod roster;
pub mod setup;

pub use roster::Roster;
pub use setup::{bout_setup, category_label, device_mode, Lang, SetupMapError};
