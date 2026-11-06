//! Every unconfirmed rule or firmware guess lives here as a `pub const`.

/// Frame side A corresponds to the red competitor (07-firmware-analysis 4.3, marked [Г]).
/// Open question: which physical side of the frame is red is unconfirmed.
/// Used only by stage 2b; declared here so all guesses live in one file.
pub const SIDE_A_IS_RED: bool = true;

/// Technical pause length (07-firmware-analysis 4.5, key D0, "по умолчанию 1:00", marked [Г]).
/// Open question: the default is read from the manual text only, not confirmed on a device.
pub const TECH_PAUSE_SECONDS: u16 = 60;

/// Index into `EXTRA_TIMER_PRESETS` that is active at power-on.
/// Open question: the manual gives only the cycle, not the starting preset; the old plan's `9 11` is kept.
pub const EXTRA_TIMER_DEFAULT_INDEX: usize = 3;
