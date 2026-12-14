//! The one crate that knows the bytes of the «Рачок» judging device line.
//! Device authority: `docs/legacy/10-rachok-capture.md`.
#![forbid(unsafe_code)]

pub mod device;
pub mod frame;
pub mod link;
pub mod outgoing;
pub mod parser;
pub mod queue;
pub mod serial;
pub mod tracker;
mod tx;

pub use device::RachokDevice;
pub use frame::{
    checksum, encode_restore, SideCells, StateFrame, FRAME_END, LINE_BAUD, STATE_FRAME_LEN,
};
pub use link::{
    LineClock, LinkStatus, ManualLineClock, Port, Ports, SilenceWatch, SystemLineClock, BACKOFF_MS,
    FTDI_USB_IDS, LINE_QUIET_MS, READ_TIMEOUT_MS, SILENCE_LOST_MS,
};
pub use outgoing::{encode_text, setup_frame, PanelCategory, SETUP_FRAME_LEN};
pub use parser::{Frame, Parser};
pub use queue::{EventQueue, LatencyStats, QUEUE_CAPACITY};
pub use serial::SerialPorts;
pub use tracker::{
    Tracker, BLINK_WINDOW_MS, FIRST_TECHNICAL_SETTLED_MS, TALLY_SETTLE_MS,
    TRADITIONAL_BLINK_WINDOW_MS,
};
pub use tx::SetupStatus;
