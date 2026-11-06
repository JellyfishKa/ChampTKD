//! The one crate that knows the bytes of the «Рачок» judging device line.
//! Device authority: `docs/legacy/10-rachok-capture.md`.
#![forbid(unsafe_code)]

pub mod frame;
pub mod parser;

pub use frame::{
    checksum, encode_restore, SideCells, StateFrame, FRAME_END, LINE_BAUD, STATE_FRAME_LEN,
};
pub use parser::{Frame, Parser};
