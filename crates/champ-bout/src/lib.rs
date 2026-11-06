#![forbid(unsafe_code)]

mod decision;
pub mod device;
pub mod diff;
pub mod emulator;
pub mod engine;
pub mod guesses;
pub mod input;
pub mod journal;
pub mod manual;
mod penalties;
pub mod rule_timers;
pub mod rules;
mod scoring;
pub mod setup;
pub mod team;
mod timer;
pub mod traditional;
pub mod tul;
pub mod types;
pub use decision::*;
pub use device::*;
pub use diff::*;
pub use emulator::*;
pub use engine::*;
pub use input::*;
pub use journal::*;
pub use manual::*;
pub use penalties::*;
pub use rule_timers::*;
pub use rules::*;
pub use setup::*;
pub use team::*;
pub use traditional::*;
pub use tul::*;
pub use types::*;

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

#[cfg(test)]
pub(crate) mod test_support {
    use crate::{
        BoutSetup, Engine, IgnoreReason, Input, JudgeButton, JudgeId, Output, PenaltyKind, Side,
        TkButton, ROUND_PRESETS,
    };

    /// 2:00 x 2 sparring.
    pub(crate) fn eng() -> Engine {
        Engine::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap()
    }

    pub(crate) fn tk(e: &mut Engine, b: TkButton) -> Vec<Output> {
        e.apply(Input::Timekeeper(b))
    }

    /// Judge `j` (1..=5) presses a point button of `value` for `side`.
    pub(crate) fn pt(e: &mut Engine, j: u8, side: Side, value: u8) -> Vec<Output> {
        e.apply(Input::Judge {
            judge: JudgeId::new(j).unwrap(),
            button: JudgeButton::Point { side, value },
        })
    }

    /// The + button of a remark.
    pub(crate) fn rk(e: &mut Engine, side: Side) -> Vec<Output> {
        e.apply(Input::Penalty {
            side,
            kind: PenaltyKind::Remark,
            cancel: false,
        })
    }

    /// The + button of a warning.
    pub(crate) fn wn(e: &mut Engine, side: Side) -> Vec<Output> {
        e.apply(Input::Penalty {
            side,
            kind: PenaltyKind::Warning,
            cancel: false,
        })
    }

    /// The reason of an output list that is a single `Ignored`.
    pub(crate) fn reason(out: &[Output]) -> IgnoreReason {
        match out {
            [Output::Ignored { reason, .. }] => *reason,
            other => panic!("expected one Ignored output, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches_package() {
        assert_eq!(super::CRATE_NAME, env!("CARGO_PKG_NAME"));
    }
}
