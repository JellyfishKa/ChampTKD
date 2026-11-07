//! The one crate that knows the bytes of the «Рачок» judging device line.
//! Device authority: `docs/legacy/10-rachok-capture.md`.
#![forbid(unsafe_code)]

pub mod frame;
pub mod outgoing;
pub mod parser;
pub mod tracker;

pub use frame::{
    checksum, encode_restore, SideCells, StateFrame, FRAME_END, LINE_BAUD, STATE_FRAME_LEN,
};
pub use outgoing::{encode_text, setup_frame, SETUP_FRAME_LEN};
pub use parser::{Frame, Parser};
pub use tracker::{
    Tracker, BLINK_WINDOW_MS, FIRST_TECHNICAL_SETTLED_MS, TALLY_SETTLE_MS,
    TRADITIONAL_BLINK_WINDOW_MS,
};
