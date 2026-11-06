//! What goes into the engine and what comes out.

use serde::{Deserialize, Serialize};

use crate::penalties::PenaltyKind;
use crate::rule_timers::RuleTimerKind;
use crate::types::{BoutState, JudgeId, Side, SoundCue};

/// Physical handset buttons 1/2/3 in tul-like modes; meaning in `guesses::TUL_BUTTON_EFFECTS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TulButton {
    B1,
    B2,
    B3,
}

/// `value` is 1..=3; anything else is ignored with `BadValue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JudgeButton {
    Point { side: Side, value: u8 },
    Cancel { side: Side, value: u8 },
    Tul { performer: Side, button: TulButton },
    TulCancel { performer: Side, button: TulButton },
}

/// Timekeeper console. Hex numbers are the firmware's key codes (07-firmware-analysis 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TkButton {
    /// Starts each round, see `guesses::START_IS_FIRMWARE_20H`.
    Start,
    /// 10h.
    Stop,
    /// 30h.
    Pause,
    /// 40h.
    RoundAbort,
    /// 11h.
    TechPause,
    /// 21h.
    Equipment,
    /// 41h.
    Doctor,
    /// 31h, "до ТЕХ Д".
    FirstTechnical,
    F1,
    F2,
    F3,
    F4,
}

/// No firmware button: program side, operator screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperatorInput {
    RuleTimer { kind: RuleTimerKind, side: Side },
    DisqualifyFighter { side: Side },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Input {
    Judge {
        judge: JudgeId,
        button: JudgeButton,
    },
    Timekeeper(TkButton),
    Operator(OperatorInput),
    /// The + and − panel buttons of a side (03-sparring-2); `cancel` is the − button.
    Penalty {
        side: Side,
        kind: PenaltyKind,
        cancel: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IgnoreReason {
    Paused,
    Finished,
    NotInThisPhase,
    NotInThisMode,
    NotInTheseRules,
    CancelledByRules,
    NothingToCancel,
    AtCap,
    ExtraTimerActive,
    RuleTimerExhausted,
    BadValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Output {
    StateChanged(BoutState),
    Sound(SoundCue),
    RuleTimerExpired { kind: RuleTimerKind, side: Side },
    Ignored { input: Input, reason: IgnoreReason },
}
