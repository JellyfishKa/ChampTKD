//! Every unconfirmed rule or firmware guess lives here as a `pub const`.

/// Frame side A corresponds to the red competitor (07-firmware-analysis 4.3, marked [Г]).
/// Open question: which physical side of the frame is red is unconfirmed.
/// Used only by stage 2b; declared here so all guesses live in one file.
pub const SIDE_A_IS_RED: bool = true;
