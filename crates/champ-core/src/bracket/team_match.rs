//! Team sparring match: data types. Their operations come in Task 14.

use serde::{Deserialize, Serialize};

use super::WinMethod;
use crate::{EntryId, JudgeTotal, Side, SideStats, VoteTally};

pub const TEAM_REGULAR_BOUTS: u8 = 5;
/// Withdrawn, injured, disqualified, three warnings: SP6 d, К26 п. 3; the +15 penalty is gone.
pub const TEAM_FORFEIT_VOTES: u16 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ForfeitReason {
    Withdrawn,
    Injured,
    Disqualified,
    ThreeWarnings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TeamBoutResult {
    Voted {
        judges: Vec<JudgeTotal>,
        red: SideStats,
        blue: SideStats,
        tally: VoteTally,
    },
    Forfeit {
        loser: Side,
        reason: ForfeitReason,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamBout {
    /// The order fought.
    pub seq: u8,
    pub red_fighter: Option<EntryId>,
    pub blue_fighter: Option<EntryId>,
    pub result: TeamBoutResult,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TeamExtraResult {
    Votes {
        judges: Vec<JudgeTotal>,
        red: SideStats,
        blue: SideStats,
        tally: VoteTally,
    },
    FirstTechnique {
        winner: Side,
    },
    Forfeit {
        loser: Side,
        reason: ForfeitReason,
    },
}

/// Fighters chosen by the coaches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamExtraBout {
    pub seq: u8,
    pub red_fighter: EntryId,
    pub blue_fighter: EntryId,
    pub result: TeamExtraResult,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMatch {
    /// T40 b.
    pub coin_winner: Option<Side>,
    pub first_out: Option<Side>,
    pub red_absent: u8,
    pub blue_absent: u8,
    pub absent_penalty: u16,
    pub bouts: Vec<TeamBout>,
    pub extra: Vec<TeamExtraBout>,
}

/// `tie` is the accumulated column; it never decides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TeamScore {
    pub red: u16,
    pub blue: u16,
    pub tie: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TeamMatchStatus {
    InProgress {
        score: TeamScore,
        played: u8,
        regular: u8,
    },
    NeedsExtraBout {
        score: TeamScore,
    },
    /// The same fighters go to first technique.
    ExtraBoutTied {
        score: TeamScore,
    },
    Decided {
        side: Side,
        score: TeamScore,
        method: WinMethod,
    },
}
