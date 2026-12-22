//! One mat's work, without the desktop shell: roster and bout setup, the journal's results in the
//! bracket, the device and the session that runs the mat.
#![forbid(unsafe_code)]

pub mod bridge;
pub mod device_slot;
pub mod hybrid;
mod queue;
pub mod recovery;
pub mod results;
pub mod roster;
pub mod runtime;
pub mod session;
pub mod setup;
pub mod training;
pub mod views;

pub use device_slot::{
    DeviceChoice, DeviceSlot, HardwareDevice, HardwareFactory, LinkLine, PanelCategory, SetupStatus,
};
pub use hybrid::{HybridConfig, HybridOverlay, JudgeSource};
pub use recovery::Banner;
pub use roster::Roster;
pub use runtime::{
    Clock, MatHandle, SessionFactory, SystemClock, ViewSink, COMMAND_TIMEOUT_MS, EMIT_MIN_MS,
    FACTORY_RETRY_MS, PUMP_MS,
};
pub use session::{
    BoutTarget, Hint, MatCommand, MatError, MatSession, PhoneSeat, PromptId, Pumped, ShownPrompt,
    UndoScope,
};
pub use setup::{board_category, bout_setup, category_label, device_mode, Lang, SetupMapError};
pub use training::create_training_tournament;
pub use views::{BoardView, OperatorView, PrimaryAction};
