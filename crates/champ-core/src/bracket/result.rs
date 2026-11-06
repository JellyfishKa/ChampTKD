//! Bout results: data types. Their operations come in Task 11.

use serde::{Deserialize, Serialize};

use super::{BoutKey, Bracket, BracketError, TeamMatch, TulPass};
use crate::{JudgeTotal, ProtestId, Side, SideStats, VoteTally};

/// The winner's view of how the bout ended (09 section 2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WinMethod {
    /// T32, SP5; `JudgesVotes` also ends tul meetings.
    JudgesVotes,
    ExtraRound,
    FirstTechnique,
    /// T38 c; full-light/light-low: the sum (Task 6).
    OpponentAccumulatedPenalties,
    /// Other T38 grounds.
    OpponentDisqualified,
    /// T22, 1 minute.
    OpponentNoShow,
    /// T23, 3 minutes.
    OpponentEquipmentNotReplaced,
    /// T14 i, 2 minutes.
    OpponentCoachNotReplaced,
    /// T39 a, over 3 minutes in the bout.
    OpponentMedicalTimeExceeded,
    /// T39 b, the opponent is not to blame.
    OpponentUnableToContinue,
    /// T39 b, the injured side wins.
    InjuredByOpponentFault,
    /// T39 e.
    BothInjuredPointsAtStop,
    /// T39 e.
    BothInjuredBrigadeDecision,
    /// T39 d.
    OpponentRefusedMedicalOrders,
    OpponentWithdrew,
    OpponentRemovedAtWeighIn,
    /// Task 14.
    TeamVotes,
    /// Task 14.
    TeamExtraBout,
    /// T52 i, Task 18.
    ProtestDecision,
    /// Result typed in, or an old result with no method.
    ManualEntry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttemptOutcome {
    Winner {
        side: Side,
        method: WinMethod,
    },
    Tie,
    /// First tul of two, no decision yet.
    Continues,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SparringScores {
    /// Empty or 4.
    pub judges: Vec<JudgeTotal>,
    pub red: SideStats,
    pub blue: SideStats,
    /// From `sparring_tally`.
    pub tally: VoteTally,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttemptScores {
    None,
    Sparring(SparringScores),
    Tul(TulPass),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub seq: u8,
    pub scores: AttemptScores,
    pub outcome: AttemptOutcome,
    pub duration_seconds: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RevertCause {
    Protest(ProtestId),
    Cascade { from: BoutKey },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertedResult {
    pub attempts: Vec<Attempt>,
    pub team: Option<TeamMatch>,
    pub winner: Option<Side>,
    pub cause: RevertCause,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bout {
    pub key: BoutKey,
    pub number: u32,
    pub attempts: Vec<Attempt>,
    pub team: Option<TeamMatch>,
    pub winner: Option<Side>,
    pub reverted: Vec<RevertedResult>,
}

impl Bracket {
    /// Task 11 replaces this body; the tests that need it are ignored until then.
    pub fn decide(
        &mut self,
        key: BoutKey,
        _side: Side,
        _method: WinMethod,
    ) -> Result<(), BracketError> {
        // Task 11
        Err(BracketError::NoSuchBout(key))
    }
}
