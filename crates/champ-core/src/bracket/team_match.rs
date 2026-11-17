//! Team sparring match: the score is the sum of the judges' votes across the bouts, not bouts won
//! (09 section 5.2). A voted bout has no winner of its own; equal scores go to an extra bout.

use serde::{Deserialize, Serialize};

use super::{BoutKey, Bracket, BracketError, RevertCause, RevertedResult, WinMethod};
use crate::{EntryId, JudgeTotal, Side, SideStats, VoteDecision, VoteTally};

pub const TEAM_REGULAR_BOUTS: u8 = 5;
/// Withdrawn, injured, disqualified, three warnings: SP6 d, К26 п. 3; the +15 penalty is gone.
pub const TEAM_FORFEIT_VOTES: u16 = 4;
const TEAM_JUDGES: u8 = 4;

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

/// Ruling P27: exactly four votes, from four judges or from a manual entry with none. The tally is
/// taken as entered, not recomputed from the judges.
fn check_team_card(judges: &[JudgeTotal], tally: VoteTally) -> Result<(), BracketError> {
    let votes = u16::from(tally.red) + u16::from(tally.tie) + u16::from(tally.blue);
    let got = if judges.is_empty() || judges.len() == usize::from(TEAM_JUDGES) {
        usize::from(votes)
    } else {
        judges.len()
    };
    if got == usize::from(TEAM_JUDGES) {
        Ok(())
    } else {
        Err(BracketError::WrongJudgeCount {
            expected: TEAM_JUDGES,
            got: u8::try_from(got).unwrap_or(u8::MAX),
        })
    }
}

impl TeamMatch {
    /// Always `TEAM_REGULAR_BOUTS`: an incomplete team still fights all five bouts, another member
    /// goes out again, and the penalty for each absent member is added on top (owner's ruling).
    pub fn regular_bouts(&self) -> u8 {
        TEAM_REGULAR_BOUTS
    }

    /// The regular bouts and the absence penalties. An extra bout decides by its own votes and
    /// stays out of the score.
    pub fn score(&self) -> TeamScore {
        let mut score = TeamScore {
            red: self
                .absent_penalty
                .saturating_mul(u16::from(self.blue_absent)),
            blue: self
                .absent_penalty
                .saturating_mul(u16::from(self.red_absent)),
            tie: 0,
        };
        for bout in &self.bouts {
            match &bout.result {
                TeamBoutResult::Voted { tally, .. } => {
                    score.red = score.red.saturating_add(u16::from(tally.red));
                    score.blue = score.blue.saturating_add(u16::from(tally.blue));
                    score.tie = score.tie.saturating_add(u16::from(tally.tie));
                }
                TeamBoutResult::Forfeit {
                    loser: Side::Red, ..
                } => score.blue = score.blue.saturating_add(TEAM_FORFEIT_VOTES),
                TeamBoutResult::Forfeit {
                    loser: Side::Blue, ..
                } => score.red = score.red.saturating_add(TEAM_FORFEIT_VOTES),
            }
        }
        score
    }

    fn status(&self) -> TeamMatchStatus {
        let score = self.score();
        let regular = self.regular_bouts();
        let played = u8::try_from(self.bouts.len()).unwrap_or(u8::MAX);
        if played < regular {
            return TeamMatchStatus::InProgress {
                score,
                played,
                regular,
            };
        }
        let by_score = match score.red.cmp(&score.blue) {
            std::cmp::Ordering::Greater => Some(Side::Red),
            std::cmp::Ordering::Less => Some(Side::Blue),
            std::cmp::Ordering::Equal => None,
        };
        if let Some(side) = by_score {
            return TeamMatchStatus::Decided {
                side,
                score,
                method: WinMethod::TeamVotes,
            };
        }
        let by_extra = match self.extra.last().map(|extra| &extra.result) {
            None => return TeamMatchStatus::NeedsExtraBout { score },
            Some(TeamExtraResult::Votes { tally, .. }) => match tally.decision() {
                VoteDecision::Winner(side) => side,
                VoteDecision::Tie => return TeamMatchStatus::ExtraBoutTied { score },
            },
            Some(TeamExtraResult::FirstTechnique { winner }) => *winner,
            Some(TeamExtraResult::Forfeit { loser, .. }) => loser.other(),
        };
        TeamMatchStatus::Decided {
            side: by_extra,
            score,
            method: WinMethod::TeamExtraBout,
        }
    }
}

impl Bracket {
    /// Absent above two gives `TooManyAbsent`. Equal arguments on a started match are a no-op,
    /// others give `AlreadyDecided`, and so does a bout that already has another result.
    pub fn start_team_match(
        &mut self,
        key: BoutKey,
        coin_winner: Option<Side>,
        first_out: Option<Side>,
        red_absent: u8,
        blue_absent: u8,
        absent_penalty: u16,
    ) -> Result<(), BracketError> {
        let absent = red_absent.max(blue_absent);
        if absent > 2 {
            return Err(BracketError::TooManyAbsent { absent });
        }
        let bout = self.bout_to_play(key)?;
        if let Some(team) = &bout.team {
            let equal = team.coin_winner == coin_winner
                && team.first_out == first_out
                && team.red_absent == red_absent
                && team.blue_absent == blue_absent
                && team.absent_penalty == absent_penalty;
            return if equal {
                Ok(())
            } else {
                Err(BracketError::AlreadyDecided(key))
            };
        }
        if bout.winner.is_some() || !bout.attempts.is_empty() {
            return Err(BracketError::AlreadyDecided(key));
        }
        if let Some(bout) = self.bouts.get_mut(&key) {
            bout.team = Some(TeamMatch {
                coin_winner,
                first_out,
                red_absent,
                blue_absent,
                absent_penalty,
                bouts: Vec::new(),
                extra: Vec::new(),
            });
        }
        Ok(())
    }

    /// Idempotent by seq: an equal stored bout changes nothing, a different one gives
    /// `AlreadyDecided`. A voted card that is not valid gives `WrongJudgeCount`. A seq outside
    /// `1..=regular_bouts` gives `ExtraBoutNotDue`. A bout entered late takes its place by seq. On
    /// any error the bracket is unchanged.
    pub fn record_team_bout(
        &mut self,
        key: BoutKey,
        bout: TeamBout,
    ) -> Result<TeamMatchStatus, BracketError> {
        let stored = self.bout_to_play(key)?;
        let decided = stored.winner.is_some();
        let mut team = stored
            .team
            .clone()
            .ok_or(BracketError::TeamMatchNotStarted(key))?;
        if let Some(same_seq) = team.bouts.iter().find(|b| b.seq == bout.seq) {
            return if *same_seq == bout {
                self.settle_team_match(key, team)
            } else {
                Err(BracketError::AlreadyDecided(key))
            };
        }
        if let TeamBoutResult::Voted { judges, tally, .. } = &bout.result {
            check_team_card(judges, *tally)?;
        }
        if !(1..=team.regular_bouts()).contains(&bout.seq) {
            return Err(BracketError::ExtraBoutNotDue(key));
        }
        if decided {
            return Err(BracketError::AlreadyDecided(key));
        }
        let at = team.bouts.partition_point(|b| b.seq < bout.seq);
        team.bouts.insert(at, bout);
        self.settle_team_match(key, team)
    }

    /// Idempotent by seq like `record_team_bout`. Votes come first and first technique only after a
    /// tie, otherwise `ExtraBoutNotDue`; a forfeit may end either. After a tie the fighters stay.
    pub fn record_team_extra(
        &mut self,
        key: BoutKey,
        extra: TeamExtraBout,
    ) -> Result<TeamMatchStatus, BracketError> {
        let stored = self.bout_to_play(key)?;
        let decided = stored.winner.is_some();
        let mut team = stored
            .team
            .clone()
            .ok_or(BracketError::TeamMatchNotStarted(key))?;
        if let Some(same_seq) = team.extra.iter().find(|b| b.seq == extra.seq) {
            return if *same_seq == extra {
                self.settle_team_match(key, team)
            } else {
                Err(BracketError::AlreadyDecided(key))
            };
        }
        if let TeamExtraResult::Votes { judges, tally, .. } = &extra.result {
            check_team_card(judges, *tally)?;
        }
        let due = match team.status() {
            TeamMatchStatus::NeedsExtraBout { .. } => {
                !matches!(extra.result, TeamExtraResult::FirstTechnique { .. })
            }
            TeamMatchStatus::ExtraBoutTied { .. } => {
                !matches!(extra.result, TeamExtraResult::Votes { .. })
            }
            TeamMatchStatus::InProgress { .. } | TeamMatchStatus::Decided { .. } => false,
        };
        if !due {
            return Err(BracketError::ExtraBoutNotDue(key));
        }
        if decided {
            return Err(BracketError::AlreadyDecided(key));
        }
        if let Some(last) = team.extra.last() {
            if (last.red_fighter, last.blue_fighter) != (extra.red_fighter, extra.blue_fighter) {
                return Err(BracketError::ExtraFightersChanged(key));
            }
            if extra.seq < last.seq {
                return Err(BracketError::AlreadyDecided(key));
            }
        }
        team.extra.push(extra);
        self.settle_team_match(key, team)
    }

    /// Read from the record of the bouts fought. A bout decided from outside the match, by a
    /// withdrawal, keeps the status it had: its result is `Bout::winner`.
    pub fn team_match_status(&self, key: BoutKey) -> Result<TeamMatchStatus, BracketError> {
        self.bout(key)?
            .team
            .as_ref()
            .map(TeamMatch::status)
            .ok_or(BracketError::TeamMatchNotStarted(key))
    }

    /// Takes back the last record, the extra bout first, else the last regular bout. The whole match
    /// as it stood goes into `Bout::reverted` with `RevertCause::Correction`. A decided match has its
    /// winner attempt undone first, so `LaterBoutPlayed` as in `undo_last_attempt`. With no record,
    /// or no match, `TeamMatchNotStarted`. On any error the bracket is unchanged.
    pub fn undo_team_bout(&mut self, key: BoutKey) -> Result<(), BracketError> {
        let team = self
            .bout(key)?
            .team
            .as_ref()
            .ok_or(BracketError::TeamMatchNotStarted(key))?;
        if team.bouts.is_empty() && team.extra.is_empty() {
            return Err(BracketError::TeamMatchNotStarted(key));
        }
        let snapshot = self.undo_team_winner(key)?;
        if let Some(bout) = self.bouts.get_mut(&key) {
            if let Some(team) = &mut bout.team {
                if team.extra.pop().is_none() {
                    team.bouts.pop();
                }
            }
            bout.reverted.push(snapshot);
        }
        Ok(())
    }

    /// Takes back the whole match, which goes into `Bout::reverted` with `RevertCause::Correction`,
    /// and leaves the bout ready for `start_team_match` with other arguments. A decided match has its
    /// winner attempt undone first, so `LaterBoutPlayed` as in `undo_last_attempt`. With no match,
    /// `TeamMatchNotStarted`. On any error the bracket is unchanged.
    pub fn reset_team_match(&mut self, key: BoutKey) -> Result<(), BracketError> {
        if self.bout(key)?.team.is_none() {
            return Err(BracketError::TeamMatchNotStarted(key));
        }
        let snapshot = self.undo_team_winner(key)?;
        if let Some(bout) = self.bouts.get_mut(&key) {
            bout.team = None;
            bout.attempts.clear();
            bout.reverted.push(snapshot);
        }
        Ok(())
    }

    /// The match as it stands, for `Bout::reverted`, then its winner attempt undone if it has one.
    fn undo_team_winner(&mut self, key: BoutKey) -> Result<RevertedResult, BracketError> {
        let bout = self.bout(key)?;
        let snapshot = RevertedResult {
            attempts: bout.attempts.clone(),
            team: bout.team.clone(),
            winner: bout.winner,
            cause: RevertCause::Correction,
        };
        if snapshot.winner.is_some() {
            self.undo_last_attempt(key)?;
        }
        Ok(snapshot)
    }

    /// Stores the record. A decided match also stores its winner attempt (ruling P16) and advances;
    /// this comes first, as it can refuse, and it is a no-op when the bout is decided already. So a
    /// replay after `undo_last_attempt`, which keeps the record, decides once more.
    fn settle_team_match(
        &mut self,
        key: BoutKey,
        team: TeamMatch,
    ) -> Result<TeamMatchStatus, BracketError> {
        let status = team.status();
        if let TeamMatchStatus::Decided { side, method, .. } = status {
            self.decide(key, side, method)?;
        }
        if let Some(bout) = self.bouts.get_mut(&key) {
            bout.team = Some(team);
        }
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{places, Attempt, AttemptOutcome, AttemptScores, Place, SlotRef};
    use super::*;
    use crate::{DivisionEntryId, DivisionState};

    const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };

    fn s(round: u8, position: u32) -> SlotRef {
        SlotRef { round, position }
    }

    fn filled(depth: u8, n: i64) -> Bracket {
        let mut b = Bracket::empty(depth);
        for i in 1..=n {
            b.place_entrant(s(depth, (i - 1) as u32), DivisionEntryId(i))
                .unwrap();
        }
        b
    }

    fn team_bracket() -> Bracket {
        filled(1, 2)
    }

    fn tally(red: u8, tie: u8, blue: u8) -> VoteTally {
        VoteTally { red, blue, tie }
    }

    fn voted(seq: u8, red: u8, tie: u8, blue: u8) -> TeamBout {
        TeamBout {
            seq,
            red_fighter: None,
            blue_fighter: None,
            result: TeamBoutResult::Voted {
                judges: vec![JudgeTotal::default(); 4],
                red: SideStats::default(),
                blue: SideStats::default(),
                tally: tally(red, tie, blue),
            },
        }
    }

    fn forfeit(seq: u8, loser: Side) -> TeamBout {
        TeamBout {
            seq,
            red_fighter: None,
            blue_fighter: None,
            result: TeamBoutResult::Forfeit {
                loser,
                reason: ForfeitReason::Withdrawn,
            },
        }
    }

    fn extra(seq: u8, red: EntryId, blue: EntryId, result: TeamExtraResult) -> TeamExtraBout {
        TeamExtraBout {
            seq,
            red_fighter: red,
            blue_fighter: blue,
            result,
        }
    }

    fn extra_votes(
        seq: u8,
        red_fighter: EntryId,
        blue_fighter: EntryId,
        red: u8,
        tie: u8,
        blue: u8,
    ) -> TeamExtraBout {
        extra(
            seq,
            red_fighter,
            blue_fighter,
            TeamExtraResult::Votes {
                judges: vec![JudgeTotal::default(); 4],
                red: SideStats::default(),
                blue: SideStats::default(),
                tally: tally(red, tie, blue),
            },
        )
    }

    const RULES_EXAMPLE: [(u8, u8, u8); 5] =
        [(1, 1, 2), (3, 1, 0), (1, 2, 1), (1, 0, 3), (1, 3, 0)];

    /// Started on `key`, with all but the last bout of the example from 09 section 5.2.
    fn one_bout_from_the_end(b: &mut Bracket, key: BoutKey) {
        b.start_team_match(key, None, None, 0, 0, 5).unwrap();
        for (seq, (red, tie, blue)) in (1..).zip(&RULES_EXAMPLE[..4]) {
            b.record_team_bout(key, voted(seq, *red, *tie, *blue))
                .unwrap();
        }
    }

    fn decide_by_votes(b: &mut Bracket, key: BoutKey) -> TeamMatchStatus {
        one_bout_from_the_end(b, key);
        b.record_team_bout(key, voted(5, 1, 3, 0)).unwrap()
    }

    /// Five bouts of 2–0–2 in the final.
    fn tied_match() -> Bracket {
        let mut b = team_bracket();
        b.start_team_match(FINAL, None, None, 0, 0, 5).unwrap();
        for seq in 1..=5 {
            b.record_team_bout(FINAL, voted(seq, 2, 0, 2)).unwrap();
        }
        b
    }

    #[test]
    fn score_is_the_sum_of_votes_as_in_the_rules_example() {
        let mut b = team_bracket();
        let k = FINAL;
        b.start_team_match(k, Some(Side::Red), Some(Side::Blue), 0, 0, 5)
            .unwrap();
        for bout in [
            voted(1, 1, 1, 2),
            voted(2, 3, 1, 0),
            voted(3, 1, 2, 1),
            voted(4, 1, 0, 3),
        ] {
            b.record_team_bout(k, bout).unwrap();
        }
        let st = b.record_team_bout(k, voted(5, 1, 3, 0)).unwrap();
        assert_eq!(
            st,
            TeamMatchStatus::Decided {
                side: Side::Red,
                score: TeamScore {
                    red: 7,
                    blue: 6,
                    tie: 7
                },
                method: WinMethod::TeamVotes
            }
        );
    }

    #[test]
    fn votes_decide_even_against_bouts_won() {
        let won = |s| {
            RULES_EXAMPLE
                .iter()
                .filter(|(r, t, b)| tally(*r, *t, *b).decision() == VoteDecision::Winner(s))
                .count()
        };
        assert_eq!((won(Side::Red), won(Side::Blue)), (1, 2));

        let mut b = team_bracket();
        one_bout_from_the_end(&mut b, FINAL);
        let (red, tie, blue) = RULES_EXAMPLE[4];
        assert!(matches!(
            b.record_team_bout(FINAL, voted(5, red, tie, blue)).unwrap(),
            TeamMatchStatus::Decided {
                side: Side::Red,
                ..
            }
        ));
    }

    #[test]
    fn equal_votes_need_one_extra_bout_with_chosen_fighters() {
        let mut b = team_bracket();
        let k = FINAL;
        b.start_team_match(k, None, None, 0, 0, 5).unwrap();
        for bout in [
            voted(1, 2, 0, 2),
            voted(2, 2, 0, 2),
            voted(3, 2, 0, 2),
            voted(4, 2, 0, 2),
        ] {
            b.record_team_bout(k, bout).unwrap();
        }
        assert!(matches!(
            b.record_team_bout(k, voted(5, 2, 0, 2)).unwrap(),
            TeamMatchStatus::NeedsExtraBout { .. }
        ));
        let st = b
            .record_team_extra(k, extra_votes(6, EntryId(11), EntryId(21), 3, 0, 1))
            .unwrap();
        assert!(matches!(
            st,
            TeamMatchStatus::Decided {
                side: Side::Red,
                method: WinMethod::TeamExtraBout,
                ..
            }
        ));
        let m = b.bout(k).unwrap().team.as_ref().unwrap();
        assert_eq!(
            (m.extra[0].red_fighter, m.extra[0].blue_fighter),
            (EntryId(11), EntryId(21))
        );
    }

    #[test]
    fn tied_extra_goes_to_first_technique_with_the_same_fighters() {
        let mut b = tied_match();
        let (red, blue) = (EntryId(11), EntryId(21));
        assert!(matches!(
            b.record_team_extra(FINAL, extra_votes(6, red, blue, 1, 3, 0))
                .unwrap(),
            TeamMatchStatus::ExtraBoutTied { .. }
        ));
        let first_technique = TeamExtraResult::FirstTechnique { winner: Side::Blue };
        let before = b.clone();
        assert_eq!(
            b.record_team_extra(FINAL, extra(7, EntryId(12), blue, first_technique.clone())),
            Err(BracketError::ExtraFightersChanged(FINAL))
        );
        assert_eq!(
            b.record_team_extra(FINAL, extra(7, red, EntryId(22), first_technique.clone())),
            Err(BracketError::ExtraFightersChanged(FINAL))
        );
        assert_eq!(b, before);
        assert!(matches!(
            b.record_team_extra(FINAL, extra(7, red, blue, first_technique))
                .unwrap(),
            TeamMatchStatus::Decided {
                side: Side::Blue,
                method: WinMethod::TeamExtraBout,
                ..
            }
        ));
        assert_eq!(b.bout(FINAL).unwrap().winner, Some(Side::Blue));
    }

    #[test]
    fn the_extra_bout_runs_votes_first_then_first_technique() {
        let mut b = tied_match();
        let (red, blue) = (EntryId(11), EntryId(21));
        let first_technique = || TeamExtraResult::FirstTechnique { winner: Side::Red };
        assert_eq!(
            b.record_team_extra(FINAL, extra(6, red, blue, first_technique())),
            Err(BracketError::ExtraBoutNotDue(FINAL)),
            "first technique only after a tied extra bout"
        );
        b.record_team_extra(FINAL, extra_votes(6, red, blue, 1, 3, 0))
            .unwrap();
        assert_eq!(
            b.record_team_extra(FINAL, extra_votes(7, red, blue, 4, 0, 0)),
            Err(BracketError::ExtraBoutNotDue(FINAL)),
            "a tied extra bout is not voted again"
        );
        assert_eq!(
            b.record_team_extra(FINAL, extra(5, red, blue, first_technique())),
            Err(BracketError::AlreadyDecided(FINAL)),
            "a stale seq"
        );
    }

    #[test]
    fn extra_bout_won_by_forfeit_decides_the_match() {
        let mut b = tied_match();
        let result = TeamExtraResult::Forfeit {
            loser: Side::Red,
            reason: ForfeitReason::Injured,
        };
        assert!(matches!(
            b.record_team_extra(FINAL, extra(6, EntryId(11), EntryId(21), result))
                .unwrap(),
            TeamMatchStatus::Decided {
                side: Side::Blue,
                method: WinMethod::TeamExtraBout,
                ..
            }
        ));
    }

    #[test]
    fn extra_bout_votes_stay_out_of_the_match_score() {
        let mut b = tied_match();
        let st = b
            .record_team_extra(FINAL, extra_votes(6, EntryId(11), EntryId(21), 3, 0, 1))
            .unwrap();
        let level = TeamScore {
            red: 10,
            blue: 10,
            tie: 0,
        };
        assert!(matches!(st, TeamMatchStatus::Decided { score, .. } if score == level));
    }

    #[test]
    fn withdrawn_fighter_gives_four_never_fifteen() {
        let m = TeamMatch {
            coin_winner: None,
            first_out: None,
            red_absent: 0,
            blue_absent: 0,
            absent_penalty: 5,
            extra: vec![],
            bouts: vec![forfeit(1, Side::Red), voted(2, 1, 1, 2)],
        };
        assert_eq!(
            m.score(),
            TeamScore {
                red: 1,
                blue: 6,
                tie: 1
            }
        );
    }

    #[test]
    fn absent_member_penalty_is_a_setting() {
        let mut m = TeamMatch {
            coin_winner: None,
            first_out: None,
            red_absent: 1,
            blue_absent: 0,
            absent_penalty: 5,
            bouts: vec![],
            extra: vec![],
        };
        assert_eq!(
            m.score(),
            TeamScore {
                red: 0,
                blue: 5,
                tie: 0
            }
        );
        assert_eq!(m.regular_bouts(), 5);
        m.absent_penalty = 4;
        assert_eq!(m.score().blue, 4);
        m.red_absent = 2;
        m.blue_absent = 1;
        assert_eq!(
            m.score(),
            TeamScore {
                red: 4,
                blue: 8,
                tie: 0
            }
        );
        assert_eq!(m.regular_bouts(), 5);
    }

    #[test]
    fn a_team_one_member_short_fights_five_bouts_and_the_penalty_decides() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, None, None, 1, 0, 5).unwrap();
        for seq in 1..=4 {
            let mut bout = voted(seq, 2, 0, 2);
            bout.red_fighter = Some(EntryId(10 + i64::from(seq)));
            assert!(matches!(
                b.record_team_bout(FINAL, bout).unwrap(),
                TeamMatchStatus::InProgress { regular: 5, .. }
            ));
        }
        assert_eq!(
            b.record_team_bout(FINAL, voted(6, 2, 0, 2)),
            Err(BracketError::ExtraBoutNotDue(FINAL))
        );
        // Red takes the fifth bout 3:1 with a member who already fought the first: 11 against 9 + 5.
        let mut fifth = voted(5, 3, 0, 1);
        fifth.red_fighter = Some(EntryId(11));
        fifth.blue_fighter = Some(EntryId(21));
        assert_eq!(
            b.record_team_bout(FINAL, fifth).unwrap(),
            TeamMatchStatus::Decided {
                side: Side::Blue,
                score: TeamScore {
                    red: 11,
                    blue: 14,
                    tie: 0
                },
                method: WinMethod::TeamVotes
            }
        );
    }

    #[test]
    fn a_team_two_members_short_fights_five_bouts() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, None, None, 2, 0, 5).unwrap();
        for seq in 1..=4 {
            assert!(matches!(
                b.record_team_bout(FINAL, voted(seq, 2, 0, 2)).unwrap(),
                TeamMatchStatus::InProgress { regular: 5, .. }
            ));
        }
        // Red wins the fifth 4:0 and it is not enough against 10 on top.
        assert_eq!(
            b.record_team_bout(FINAL, voted(5, 4, 0, 0)).unwrap(),
            TeamMatchStatus::Decided {
                side: Side::Blue,
                score: TeamScore {
                    red: 12,
                    blue: 18,
                    tie: 0
                },
                method: WinMethod::TeamVotes
            }
        );
    }

    #[test]
    fn too_many_absent_is_refused() {
        let mut b = team_bracket();
        let fresh = b.clone();
        assert_eq!(
            b.start_team_match(FINAL, None, None, 3, 0, 5),
            Err(BracketError::TooManyAbsent { absent: 3 })
        );
        assert_eq!(
            b.start_team_match(FINAL, None, None, 0, 3, 5),
            Err(BracketError::TooManyAbsent { absent: 3 })
        );
        assert_eq!(b, fresh);
    }

    #[test]
    fn starting_again_is_a_no_op_only_with_equal_arguments() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, Some(Side::Red), None, 1, 0, 5)
            .unwrap();
        b.record_team_bout(FINAL, voted(1, 2, 0, 2)).unwrap();
        let started = b.clone();
        assert_eq!(
            b.start_team_match(FINAL, Some(Side::Red), None, 1, 0, 5),
            Ok(())
        );
        assert_eq!(b, started);
        for different in [
            (Some(Side::Blue), None, 1, 0, 5),
            (Some(Side::Red), Some(Side::Red), 1, 0, 5),
            (Some(Side::Red), None, 0, 0, 5),
            (Some(Side::Red), None, 1, 1, 5),
            (Some(Side::Red), None, 1, 0, 4),
        ] {
            let (coin, first, red_absent, blue_absent, penalty) = different;
            assert_eq!(
                b.start_team_match(FINAL, coin, first, red_absent, blue_absent, penalty),
                Err(BracketError::AlreadyDecided(FINAL))
            );
        }
        assert_eq!(b, started);
    }

    #[test]
    fn a_bout_with_another_result_cannot_become_a_team_match() {
        let mut b = team_bracket();
        b.decide(FINAL, Side::Red, WinMethod::ManualEntry).unwrap();
        assert_eq!(
            b.start_team_match(FINAL, None, None, 0, 0, 5),
            Err(BracketError::AlreadyDecided(FINAL))
        );
    }

    #[test]
    fn a_match_needs_a_ready_bout() {
        let mut b = filled(2, 4);
        assert_eq!(
            b.start_team_match(FINAL, None, None, 0, 0, 5),
            Err(BracketError::BoutNotReady(FINAL))
        );
        let unknown = BoutKey::Main { round: 9, pair: 0 };
        assert_eq!(
            b.team_match_status(unknown),
            Err(BracketError::NoSuchBout(unknown))
        );
    }

    #[test]
    fn order_and_fighters_are_recorded() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, Some(Side::Blue), Some(Side::Red), 0, 0, 5)
            .unwrap();
        let bouts: Vec<TeamBout> = (1..=3)
            .map(|seq| TeamBout {
                red_fighter: Some(EntryId(10 + i64::from(seq))),
                blue_fighter: Some(EntryId(20 + i64::from(seq))),
                ..voted(seq, 2, 0, 2)
            })
            .collect();
        for bout in &bouts {
            b.record_team_bout(FINAL, bout.clone()).unwrap();
        }
        let m = b.bout(FINAL).unwrap().team.as_ref().unwrap();
        assert_eq!(m.coin_winner, Some(Side::Blue));
        assert_eq!(m.first_out, Some(Side::Red));
        assert_eq!(m.bouts, bouts);
    }

    #[test]
    fn a_bout_entered_late_takes_its_place_in_the_order() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, None, None, 0, 0, 5).unwrap();
        for seq in [2, 1, 5, 3] {
            b.record_team_bout(FINAL, voted(seq, 1, 2, 1)).unwrap();
        }
        let seqs = |b: &Bracket| -> Vec<u8> {
            let team = b.bout(FINAL).unwrap().team.as_ref().unwrap();
            team.bouts.iter().map(|bout| bout.seq).collect()
        };
        assert_eq!(seqs(&b), vec![1, 2, 3, 5]);
        assert!(matches!(
            b.team_match_status(FINAL).unwrap(),
            TeamMatchStatus::InProgress {
                played: 4,
                regular: 5,
                ..
            }
        ));
        assert!(matches!(
            b.record_team_bout(FINAL, voted(4, 1, 2, 1)).unwrap(),
            TeamMatchStatus::NeedsExtraBout { .. }
        ));
        assert_eq!(
            b.record_team_bout(FINAL, voted(0, 1, 2, 1)),
            Err(BracketError::ExtraBoutNotDue(FINAL)),
            "bouts count from one"
        );
    }

    #[test]
    fn no_extra_when_decided_or_before_the_end() {
        let bout = || extra_votes(6, EntryId(11), EntryId(21), 3, 0, 1);

        let mut b = team_bracket();
        assert_eq!(
            b.record_team_extra(FINAL, bout()),
            Err(BracketError::TeamMatchNotStarted(FINAL))
        );
        assert_eq!(
            b.record_team_bout(FINAL, voted(1, 2, 0, 2)),
            Err(BracketError::TeamMatchNotStarted(FINAL))
        );
        assert_eq!(
            b.team_match_status(FINAL),
            Err(BracketError::TeamMatchNotStarted(FINAL))
        );

        b.start_team_match(FINAL, None, None, 0, 0, 5).unwrap();
        for seq in 1..=3 {
            b.record_team_bout(FINAL, voted(seq, 2, 0, 2)).unwrap();
        }
        assert_eq!(
            b.record_team_extra(FINAL, bout()),
            Err(BracketError::ExtraBoutNotDue(FINAL))
        );

        let mut b = team_bracket();
        decide_by_votes(&mut b, FINAL);
        assert_eq!(
            b.record_team_extra(FINAL, bout()),
            Err(BracketError::ExtraBoutNotDue(FINAL))
        );
        assert_eq!(
            b.record_team_bout(FINAL, voted(6, 2, 0, 2)),
            Err(BracketError::ExtraBoutNotDue(FINAL))
        );
    }

    #[test]
    fn replayed_team_bout_is_a_no_op() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, None, None, 0, 0, 5).unwrap();
        let first = b.record_team_bout(FINAL, voted(1, 2, 0, 2)).unwrap();
        let once = b.clone();
        assert_eq!(b.record_team_bout(FINAL, voted(1, 2, 0, 2)), Ok(first));
        assert_eq!(b, once);
        assert_eq!(
            b.record_team_bout(FINAL, voted(1, 3, 0, 1)),
            Err(BracketError::AlreadyDecided(FINAL))
        );
        assert_eq!(b, once);

        let mut b = team_bracket();
        let decided = decide_by_votes(&mut b, FINAL);
        let once = b.clone();
        assert_eq!(b.record_team_bout(FINAL, voted(5, 1, 3, 0)), Ok(decided));
        assert_eq!(b, once);
    }

    #[test]
    fn replayed_extra_bout_is_a_no_op() {
        let mut b = tied_match();
        let bout = extra_votes(6, EntryId(11), EntryId(21), 3, 0, 1);
        let decided = b.record_team_extra(FINAL, bout.clone()).unwrap();
        let once = b.clone();
        assert_eq!(b.record_team_extra(FINAL, bout), Ok(decided));
        assert_eq!(b, once);
        assert_eq!(
            b.record_team_extra(FINAL, extra_votes(6, EntryId(11), EntryId(21), 1, 0, 3)),
            Err(BracketError::AlreadyDecided(FINAL))
        );
        assert_eq!(b, once);
    }

    #[test]
    fn decided_match_advances_the_bracket() {
        let mut b = filled(2, 4);
        let semifinal = BoutKey::Main { round: 2, pair: 0 };
        assert!(matches!(
            decide_by_votes(&mut b, semifinal),
            TeamMatchStatus::Decided {
                side: Side::Red,
                ..
            }
        ));
        assert_eq!(b.slot(s(1, 0)).unwrap().entrant, Some(DivisionEntryId(1)));
        assert_eq!(b.state(), DivisionState::Running);

        let other = BoutKey::Main { round: 2, pair: 1 };
        decide_by_votes(&mut b, other);
        decide_by_votes(&mut b, FINAL);
        assert_eq!(b.slot(s(0, 0)).unwrap().entrant, Some(DivisionEntryId(1)));
        assert_eq!(b.state(), DivisionState::Finished);
        let placed = places(&b);
        assert_eq!(placed[&DivisionEntryId(1)], Place::Exact(1));
        assert_eq!(placed[&DivisionEntryId(3)], Place::Exact(2));
        assert_eq!(placed[&DivisionEntryId(2)], Place::SharedThird);
    }

    #[test]
    fn a_decided_match_stores_a_winner_attempt() {
        let mut b = team_bracket();
        decide_by_votes(&mut b, FINAL);
        let bout = b.bout(FINAL).unwrap();
        assert_eq!(bout.winner, Some(Side::Red));
        assert_eq!(bout.attempts.len(), 1);
        let attempt = &bout.attempts[0];
        assert_eq!(attempt.seq, 1);
        assert_eq!(attempt.scores, AttemptScores::None);
        assert_eq!(
            attempt.outcome,
            AttemptOutcome::Winner {
                side: Side::Red,
                method: WinMethod::TeamVotes
            }
        );
        assert_eq!(attempt.duration_seconds, None);

        let mut b = tied_match();
        assert!(b.bout(FINAL).unwrap().attempts.is_empty());
        b.record_team_extra(FINAL, extra_votes(6, EntryId(11), EntryId(21), 0, 1, 3))
            .unwrap();
        let bout = b.bout(FINAL).unwrap();
        assert_eq!(bout.winner, Some(Side::Blue));
        assert_eq!(
            bout.attempts[0].outcome,
            AttemptOutcome::Winner {
                side: Side::Blue,
                method: WinMethod::TeamExtraBout
            }
        );
    }

    #[test]
    fn a_started_match_holds_the_bracket_and_its_numbers() {
        let mut b = filled(2, 4);
        let semifinal = BoutKey::Main { round: 2, pair: 0 };
        let number = b.bout(semifinal).unwrap().number;
        b.start_team_match(semifinal, None, None, 0, 0, 5).unwrap();
        assert!(b.has_played_bouts());
        assert_eq!(
            b.remove_entrant(DivisionEntryId(1), false),
            Err(BracketError::BoutsPlayed)
        );
        assert_eq!(b.bout(semifinal).unwrap().number, number);
    }

    #[test]
    fn undo_keeps_the_team_record_and_a_replay_decides_again() {
        let mut b = filled(2, 4);
        let semifinal = BoutKey::Main { round: 2, pair: 0 };
        let decided = decide_by_votes(&mut b, semifinal);
        let once = b.clone();

        b.undo_last_attempt(semifinal).unwrap();
        let bout = b.bout(semifinal).unwrap();
        assert_eq!(bout.winner, None);
        assert!(bout.attempts.is_empty());
        assert_eq!(bout.team.as_ref().unwrap().bouts.len(), 5);
        assert_eq!(b.slot(s(1, 0)).unwrap().entrant, None);
        assert_eq!(b.team_match_status(semifinal), Ok(decided.clone()));
        assert!(b.pending_bouts().contains(&semifinal));

        assert_eq!(
            b.record_team_bout(semifinal, voted(5, 1, 3, 0)),
            Ok(decided)
        );
        assert_eq!(b, once);
    }

    #[test]
    fn undo_of_an_extra_bout_decision_decides_again_on_replay() {
        let mut b = tied_match();
        let bout = extra_votes(6, EntryId(11), EntryId(21), 3, 0, 1);
        let decided = b.record_team_extra(FINAL, bout.clone()).unwrap();
        let once = b.clone();
        b.undo_last_attempt(FINAL).unwrap();
        assert_eq!(b.slot(s(0, 0)).unwrap().entrant, None);
        assert_eq!(b.record_team_extra(FINAL, bout), Ok(decided));
        assert_eq!(b, once);
    }

    #[test]
    fn a_bout_decided_otherwise_takes_no_more_team_records() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, None, None, 0, 0, 5).unwrap();
        b.decide(FINAL, Side::Blue, WinMethod::OpponentWithdrew)
            .unwrap();
        let decided = b.clone();
        assert_eq!(
            b.record_team_bout(FINAL, voted(1, 2, 0, 2)),
            Err(BracketError::AlreadyDecided(FINAL))
        );
        assert_eq!(b, decided);
    }

    // --- Correcting a mistyped match (ruling P49) ---

    fn snapshot_of(b: &Bracket, key: BoutKey) -> RevertedResult {
        RevertedResult {
            attempts: b.bout(key).unwrap().attempts.clone(),
            team: b.bout(key).unwrap().team.clone(),
            winner: b.bout(key).unwrap().winner,
            cause: RevertCause::Correction,
        }
    }

    #[test]
    fn a_mistyped_absence_is_corrected_by_a_reset_and_a_new_start() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, None, None, 1, 0, 5).unwrap();
        b.record_team_bout(FINAL, voted(1, 4, 0, 0)).unwrap();
        assert_eq!(
            b.start_team_match(FINAL, None, None, 0, 0, 5),
            Err(BracketError::AlreadyDecided(FINAL))
        );
        let snapshot = snapshot_of(&b, FINAL);

        b.reset_team_match(FINAL).unwrap();
        let bout = b.bout(FINAL).unwrap();
        assert_eq!(bout.team, None);
        assert_eq!(bout.reverted, vec![snapshot]);

        b.start_team_match(FINAL, None, None, 0, 0, 5).unwrap();
        let team = b.bout(FINAL).unwrap().team.as_ref().unwrap();
        assert_eq!(team.red_absent, 0);
        assert!(team.bouts.is_empty());
    }

    #[test]
    fn a_match_with_nothing_recorded_can_be_reset_but_has_no_bout_to_undo() {
        let mut b = team_bracket();
        assert_eq!(
            b.reset_team_match(FINAL),
            Err(BracketError::TeamMatchNotStarted(FINAL))
        );
        assert_eq!(
            b.undo_team_bout(FINAL),
            Err(BracketError::TeamMatchNotStarted(FINAL))
        );
        b.start_team_match(FINAL, None, None, 1, 0, 5).unwrap();
        assert_eq!(
            b.undo_team_bout(FINAL),
            Err(BracketError::TeamMatchNotStarted(FINAL))
        );
        b.reset_team_match(FINAL).unwrap();
        assert_eq!(b.bout(FINAL).unwrap().team, None);
        assert_eq!(b.bout(FINAL).unwrap().reverted.len(), 1);
    }

    #[test]
    fn undo_takes_the_last_regular_bout_and_keeps_a_snapshot() {
        let mut b = team_bracket();
        one_bout_from_the_end(&mut b, FINAL);
        let snapshot = snapshot_of(&b, FINAL);
        b.undo_team_bout(FINAL).unwrap();
        let bout = b.bout(FINAL).unwrap();
        let seqs: Vec<u8> = bout
            .team
            .as_ref()
            .unwrap()
            .bouts
            .iter()
            .map(|x| x.seq)
            .collect();
        assert_eq!(seqs, vec![1, 2, 3]);
        assert_eq!(bout.reverted, vec![snapshot]);
        // The seq is free again, for other numbers.
        b.record_team_bout(FINAL, voted(4, 4, 0, 0)).unwrap();
    }

    #[test]
    fn undo_on_a_decided_match_undoes_the_winner_first() {
        let mut b = team_bracket();
        decide_by_votes(&mut b, FINAL);
        assert_eq!(b.state(), DivisionState::Finished);
        let snapshot = snapshot_of(&b, FINAL);
        assert_eq!(snapshot.winner, Some(Side::Red));
        assert_eq!(snapshot.attempts.len(), 1);

        b.undo_team_bout(FINAL).unwrap();
        let bout = b.bout(FINAL).unwrap();
        assert_eq!(bout.winner, None);
        assert!(bout.attempts.is_empty());
        assert_eq!(bout.team.as_ref().unwrap().bouts.len(), 4);
        assert_eq!(bout.reverted, vec![snapshot]);
        assert_eq!(b.slot(s(0, 0)).unwrap().entrant, None);
        assert_eq!(b.slot(s(1, 0)).unwrap().outcome, crate::Outcome::None);
        assert_eq!(b.slot(s(1, 1)).unwrap().outcome, crate::Outcome::None);
        assert_eq!(b.pending_bouts(), vec![FINAL]);
        // The last bout goes in again, with the other side ahead.
        let status = b.record_team_bout(FINAL, voted(5, 0, 0, 4)).unwrap();
        assert!(matches!(
            status,
            TeamMatchStatus::Decided {
                side: Side::Blue,
                ..
            }
        ));
    }

    #[test]
    fn undo_takes_the_extra_bout_first() {
        let mut b = tied_match();
        let (red, blue) = (EntryId(1), EntryId(2));
        b.record_team_extra(FINAL, extra_votes(1, red, blue, 3, 0, 1))
            .unwrap();
        assert_eq!(b.bout(FINAL).unwrap().winner, Some(Side::Red));
        b.undo_team_bout(FINAL).unwrap();
        let team = b.bout(FINAL).unwrap().team.clone().unwrap();
        assert!(team.extra.is_empty());
        assert_eq!(team.bouts.len(), 5);
        assert_eq!(b.bout(FINAL).unwrap().winner, None);
        assert!(matches!(
            b.team_match_status(FINAL),
            Ok(TeamMatchStatus::NeedsExtraBout { .. })
        ));
    }

    #[test]
    fn reset_on_a_decided_match_takes_the_advancement_back() {
        let mut b = team_bracket();
        decide_by_votes(&mut b, FINAL);
        let snapshot = snapshot_of(&b, FINAL);
        b.reset_team_match(FINAL).unwrap();
        let bout = b.bout(FINAL).unwrap();
        assert_eq!(bout.winner, None);
        assert!(bout.attempts.is_empty());
        assert_eq!(bout.team, None);
        assert_eq!(bout.reverted, vec![snapshot]);
        assert_eq!(b.slot(s(0, 0)).unwrap().entrant, None);
        b.start_team_match(FINAL, None, None, 2, 0, 5).unwrap();
    }

    #[test]
    fn a_correction_is_refused_once_the_next_bout_is_played() {
        let semifinal = BoutKey::Main { round: 2, pair: 0 };
        let mut b = filled(2, 4);
        decide_by_votes(&mut b, semifinal);
        b.decide(
            BoutKey::Main { round: 2, pair: 1 },
            Side::Red,
            WinMethod::ManualEntry,
        )
        .unwrap();
        b.decide(FINAL, Side::Red, WinMethod::ManualEntry).unwrap();
        let before = b.clone();
        assert_eq!(
            b.undo_team_bout(semifinal),
            Err(BracketError::LaterBoutPlayed)
        );
        assert_eq!(
            b.reset_team_match(semifinal),
            Err(BracketError::LaterBoutPlayed)
        );
        assert_eq!(b, before);
    }

    #[test]
    fn a_failed_decision_leaves_the_team_record_unchanged() {
        let mut b = team_bracket();
        one_bout_from_the_end(&mut b, FINAL);
        b.record_attempt(
            FINAL,
            Attempt {
                // No seq is left after this one, so the winner attempt is refused.
                seq: u8::MAX,
                scores: AttemptScores::None,
                outcome: AttemptOutcome::Tie,
                duration_seconds: None,
            },
        )
        .unwrap();
        let before = b.clone();
        assert_eq!(
            b.record_team_bout(FINAL, voted(5, 1, 3, 0)),
            Err(BracketError::AlreadyDecided(FINAL))
        );
        assert_eq!(b, before);
    }

    fn card(judges: usize, votes: VoteTally) -> TeamBoutResult {
        TeamBoutResult::Voted {
            judges: vec![JudgeTotal::default(); judges],
            red: SideStats::default(),
            blue: SideStats::default(),
            tally: votes,
        }
    }

    fn extra_card(judges: usize, votes: VoteTally) -> TeamExtraResult {
        TeamExtraResult::Votes {
            judges: vec![JudgeTotal::default(); judges],
            red: SideStats::default(),
            blue: SideStats::default(),
            tally: votes,
        }
    }

    fn wrong_count(got: u8) -> Result<TeamMatchStatus, BracketError> {
        Err(BracketError::WrongJudgeCount { expected: 4, got })
    }

    #[test]
    fn a_regular_bout_needs_four_votes_and_zero_or_four_judges() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, None, None, 0, 0, 5).unwrap();
        let before = b.clone();
        let bout = |result| TeamBout {
            result,
            ..voted(1, 2, 0, 2)
        };
        for (result, got) in [
            (card(4, tally(3, 1, 1)), 5),
            (card(0, tally(3, 1, 1)), 5),
            (card(4, tally(0, 0, 0)), 0),
            (card(0, tally(0, 0, 0)), 0),
            (card(4, tally(1, 1, 1)), 3),
            (card(0, tally(255, 255, 255)), u8::MAX),
            (card(3, tally(2, 0, 2)), 3),
            (card(5, tally(2, 0, 2)), 5),
        ] {
            assert_eq!(b.record_team_bout(FINAL, bout(result)), wrong_count(got));
            assert_eq!(b, before);
        }
        for judges in [0, 4] {
            let mut b = before.clone();
            let st = b.record_team_bout(FINAL, bout(card(judges, tally(2, 1, 1))));
            assert!(matches!(
                st,
                Ok(TeamMatchStatus::InProgress { played: 1, .. })
            ));
            let team = b.bout(FINAL).unwrap().team.as_ref().unwrap();
            assert_eq!(team.bouts[0].result, card(judges, tally(2, 1, 1)));
        }
    }

    #[test]
    fn an_extra_bout_needs_four_votes_and_zero_or_four_judges() {
        let before = tied_match();
        let bout = |result| extra(6, EntryId(11), EntryId(21), result);
        for (result, got) in [
            (extra_card(4, tally(3, 1, 1)), 5),
            (extra_card(4, tally(0, 0, 0)), 0),
            (extra_card(0, tally(0, 0, 0)), 0),
            (extra_card(3, tally(2, 0, 2)), 3),
        ] {
            let mut b = before.clone();
            assert_eq!(b.record_team_extra(FINAL, bout(result)), wrong_count(got));
            assert_eq!(b, before);
        }
        for judges in [0, 4] {
            let mut b = before.clone();
            let st = b.record_team_extra(FINAL, bout(extra_card(judges, tally(3, 0, 1))));
            assert!(matches!(
                st,
                Ok(TeamMatchStatus::Decided {
                    side: Side::Red,
                    ..
                })
            ));
        }
    }

    #[test]
    fn results_without_votes_carry_no_card_to_check() {
        let mut b = team_bracket();
        b.start_team_match(FINAL, None, None, 0, 0, 5).unwrap();
        assert!(b.record_team_bout(FINAL, forfeit(1, Side::Red)).is_ok());

        let mut b = tied_match();
        let result = TeamExtraResult::Forfeit {
            loser: Side::Blue,
            reason: ForfeitReason::ThreeWarnings,
        };
        assert!(b
            .record_team_extra(FINAL, extra(6, EntryId(11), EntryId(21), result))
            .is_ok());
    }

    #[test]
    fn team_match_round_trips_through_json() {
        let mut b = tied_match();
        b.record_team_extra(FINAL, extra_votes(6, EntryId(11), EntryId(21), 1, 3, 0))
            .unwrap();
        let text = serde_json::to_string(&b).unwrap();
        assert_eq!(serde_json::from_str::<Bracket>(&text).unwrap(), b);
    }
}
