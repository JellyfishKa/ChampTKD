//! Tul meetings: data types. Their operations come in Task 13.

use serde::{Deserialize, Serialize};

use crate::{Side, TulName, TulScore, TulSelection, VoteTally};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TulPassKind {
    Regular,
    TieBreak,
}

/// A judge's score per tul.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgeTulScore {
    /// 0..=4.
    pub seat: u8,
    pub red: TulScore,
    pub blue: TulScore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulPass {
    pub kind: TulPassKind,
    /// Equal in personal tul; may differ in team tul; `None` in traditional sparring.
    pub red_tul: Option<TulName>,
    pub blue_tul: Option<TulName>,
    pub selection: TulSelection,
    /// Exactly 5.
    pub scores: Vec<JudgeTulScore>,
    /// Traditional sparring: actual performance time.
    pub red_seconds: Option<u16>,
    pub blue_seconds: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TulMeetingStatus {
    InProgress {
        performed: u8,
        required: u8,
    },
    /// `performed` feeds `draw_tie_tul`.
    Tied {
        tally: VoteTally,
        performed: Vec<TulName>,
    },
    Decided {
        side: Side,
        tally: VoteTally,
    },
}

pub const TRADITIONAL_MIN_SECONDS: u16 = 60;
pub const TRADITIONAL_MAX_SECONDS: u16 = 75;
