//! Bout results: attempts checked against the votes, idempotent replay and winner advancement.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::tul_meeting::tul_passes;
use super::{
    has_result, tul_votes, BoutKey, Bracket, BracketError, Outcome, PlannedTul, Slot, SlotRef,
    TeamMatch, TulPass, TulPassKind,
};
use crate::{
    DivisionEntryId, JudgeTotal, ProtestId, Side, SideStats, TulsPerMeeting, VoteDecision,
    VoteTally,
};

const TUL_JUDGES: u8 = 5;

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

impl WinMethod {
    /// The only methods checked against the judges' votes.
    pub fn needs_votes(self) -> bool {
        matches!(self, WinMethod::JudgesVotes | WinMethod::ExtraRound)
    }

    pub fn disqualifies_loser(self) -> bool {
        matches!(
            self,
            WinMethod::OpponentAccumulatedPenalties
                | WinMethod::OpponentDisqualified
                | WinMethod::OpponentNoShow
                | WinMethod::OpponentEquipmentNotReplaced
                | WinMethod::OpponentCoachNotReplaced
                | WinMethod::OpponentRefusedMedicalOrders
        )
    }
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
    Cascade {
        from: BoutKey,
    },
    /// A mistyped team match taken back by the secretary (ruling P49).
    Correction,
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
    /// Frozen by the first pass of the current result; `None` until started.
    pub tuls_required: Option<TulsPerMeeting>,
    /// Sorted by `pass_no`.
    pub planned_tuls: Vec<PlannedTul>,
}

/// The votes of one tul attempt: regular passes are voted together on each judge's sum, a tie-break
/// pass on its own.
pub(super) fn tul_tally(pass: &TulPass, earlier: &[Attempt]) -> VoteTally {
    let mut passes: Vec<&TulPass> = tul_passes(earlier)
        .filter(|p| pass.kind == TulPassKind::Regular && p.kind == TulPassKind::Regular)
        .collect();
    passes.push(pass);
    tul_votes(&passes)
}

/// Exactly one card from each seat, so that a judge's sum is over the same seat in every pass.
fn check_tul_cards(pass: &TulPass) -> Result<(), BracketError> {
    let seats: BTreeSet<u8> = pass
        .scores
        .iter()
        .map(|score| score.seat)
        .filter(|&seat| seat < TUL_JUDGES)
        .collect();
    let got = if pass.scores.len() == usize::from(TUL_JUDGES) {
        seats.len()
    } else {
        pass.scores.len()
    };
    if got == usize::from(TUL_JUDGES) {
        Ok(())
    } else {
        Err(BracketError::WrongJudgeCount {
            expected: TUL_JUDGES,
            got: u8::try_from(got).unwrap_or(u8::MAX),
        })
    }
}

/// `AttemptScores::None` and a sparring card with no judges carry no votes to check.
fn check_votes(key: BoutKey, attempt: &Attempt, earlier: &[Attempt]) -> Result<(), BracketError> {
    let tally = match &attempt.scores {
        AttemptScores::None => return Ok(()),
        AttemptScores::Sparring(scores) => match scores.judges.len() {
            0 => return Ok(()),
            4 => scores.tally,
            got => {
                return Err(BracketError::WrongJudgeCount {
                    expected: 4,
                    got: u8::try_from(got).unwrap_or(u8::MAX),
                })
            }
        },
        AttemptScores::Tul(pass) => {
            check_tul_cards(pass)?;
            tul_tally(pass, earlier)
        }
    };
    let decision = tally.decision();
    let agrees = match attempt.outcome {
        AttemptOutcome::Winner { side, method } => {
            !method.needs_votes() || decision == VoteDecision::Winner(side)
        }
        AttemptOutcome::Tie => decision == VoteDecision::Tie,
        AttemptOutcome::Continues => true,
    };
    if agrees {
        Ok(())
    } else {
        Err(BracketError::OutcomeContradictsVotes(key))
    }
}

impl Bracket {
    pub fn bout(&self, key: BoutKey) -> Result<&Bout, BracketError> {
        self.bouts.get(&key).ok_or(BracketError::NoSuchBout(key))
    }

    /// Red and blue, known so far; red is the top entrant of the pair. A pair in range need not be
    /// complete.
    pub fn bout_entrants(
        &self,
        key: BoutKey,
    ) -> Result<(Option<DivisionEntryId>, Option<DivisionEntryId>), BracketError> {
        let [red, blue] = self.pair_slots(key).ok_or(BracketError::NoSuchBout(key))?;
        Ok((red.entrant, blue.entrant))
    }

    /// The red slot and the blue slot of a pair in range. `ThirdPlace` has its own slots, so it
    /// gives where its entrants lost: red the loser of semifinal pair 0, blue of pair 1, whichever
    /// side each had there; `BoutNotReady` until both are known.
    pub fn bout_sides(&self, key: BoutKey) -> Result<(SlotRef, SlotRef), BracketError> {
        if self.pair_slots(key).is_none() {
            return Err(BracketError::NoSuchBout(key));
        }
        let sides = match key {
            BoutKey::ThirdPlace => self
                .semifinal_loser_slot(0)
                .zip(self.semifinal_loser_slot(1)),
            BoutKey::Main { .. } => key.sides().map(|[red, blue]| (red, blue)),
        };
        sides.ok_or(BracketError::BoutNotReady(key))
    }

    /// `Ok(Some(side))` when the bout is now decided. Replays are safe: an attempt equal to the
    /// stored one with the same seq changes nothing. A different one with a stored seq, a seq below
    /// the last stored, or any new attempt on a decided bout gives `AlreadyDecided`. On any error
    /// the bracket is unchanged. A tul pass goes through `record_tul_pass`, which keeps the
    /// sequence of a meeting and freezes its count: here it gives `TulPassNeedsMeeting`.
    pub fn record_attempt(
        &mut self,
        key: BoutKey,
        attempt: Attempt,
    ) -> Result<Option<Side>, BracketError> {
        if matches!(attempt.scores, AttemptScores::Tul(_)) {
            return Err(BracketError::TulPassNeedsMeeting(key));
        }
        self.store_attempt(key, attempt)
    }

    /// The path of every attempt: the checks of `record_attempt`, the vote check, advancement.
    pub(super) fn store_attempt(
        &mut self,
        key: BoutKey,
        attempt: Attempt,
    ) -> Result<Option<Side>, BracketError> {
        let bout = self.bout_to_play(key)?;
        if let Some(stored) = bout.attempts.iter().find(|a| a.seq == attempt.seq) {
            return if *stored == attempt {
                Ok(bout.winner)
            } else {
                Err(BracketError::AlreadyDecided(key))
            };
        }
        let stale = bout.attempts.last().is_some_and(|l| attempt.seq < l.seq);
        if bout.winner.is_some() || stale {
            return Err(BracketError::AlreadyDecided(key));
        }
        check_votes(key, &attempt, &bout.attempts)?;

        let winner = match attempt.outcome {
            AttemptOutcome::Winner { side, .. } => Some(side),
            AttemptOutcome::Tie | AttemptOutcome::Continues => None,
        };
        if let Some(bout) = self.bouts.get_mut(&key) {
            bout.attempts.push(attempt);
            bout.winner = winner;
        }
        if let Some(side) = winner {
            self.advance(key, side);
        }
        Ok(winner)
    }

    /// One attempt with `AttemptScores::None`. A bout decided with the same side and method is a
    /// no-op; decided otherwise, `AlreadyDecided`.
    pub fn decide(
        &mut self,
        key: BoutKey,
        side: Side,
        method: WinMethod,
    ) -> Result<(), BracketError> {
        let bout = self.bout_to_play(key)?;
        let outcome = AttemptOutcome::Winner { side, method };
        if bout.winner.is_some() {
            return match bout.attempts.last() {
                Some(last) if last.outcome == outcome => Ok(()),
                _ => Err(BracketError::AlreadyDecided(key)),
            };
        }
        let attempt = Attempt {
            seq: bout.attempts.last().map_or(1, |l| l.seq.saturating_add(1)),
            scores: AttemptScores::None,
            outcome,
            duration_seconds: None,
        };
        self.record_attempt(key, attempt).map(|_| ())
    }

    /// Drops the last attempt, and if it decided the bout, retracts the advancement.
    /// `LaterBoutPlayed` if the winner's next bout, or the third-place bout after a semifinal, has
    /// anything recorded; `BoutNotDecided` with no attempt to undo.
    pub fn undo_last_attempt(&mut self, key: BoutKey) -> Result<(), BracketError> {
        let bout = self.bout(key)?;
        if bout.attempts.is_empty() {
            return Err(BracketError::BoutNotDecided(key));
        }
        let winner = bout.winner;
        if winner.is_some_and(|side| self.later_bout_played(key, side)) {
            return Err(BracketError::LaterBoutPlayed);
        }
        if let Some(bout) = self.bouts.get_mut(&key) {
            bout.attempts.pop();
            bout.winner = None;
            if bout.attempts.is_empty() {
                bout.tuls_required = None;
            }
        }
        if winner.is_some() {
            self.retract(key);
        }
        self.renumber_bouts();
        Ok(())
    }

    /// Takes a decided bout back to pending and returns every reverted key, this one first, then
    /// the bouts that rested on it. `BoutNotDecided` if undecided. The result moves whole into
    /// `Bout::reverted`, nothing is deleted, and the bout number stays.
    ///
    /// Cascade: the nearest later bout with a result, whether reached by the winner, a walkover or
    /// over a vacancy, is reopened first with `RevertCause::Cascade`, and so on upward; a semifinal
    /// also reverts the third-place bout and takes its loser out of it. Everything above this bout
    /// is derived from it, so all of it goes: the winner's copies and walkovers, and any `Vacant`.
    ///
    /// A side that withdrew, here or further up, comes back alive: the bout decided automatically
    /// by a withdrawal is pending again, and the method kept for it is dropped. The bracket has no
    /// link to the disqualification journal, so this is intended (ruling P35): the journal stays
    /// the record and the layer above core applies it again.
    pub fn reopen_bout(
        &mut self,
        key: BoutKey,
        cause: RevertCause,
    ) -> Result<Vec<BoutKey>, BracketError> {
        if self.bout(key)?.winner.is_none() {
            return Err(BracketError::BoutNotDecided(key));
        }
        let mut reverted = Vec::new();
        self.revert_with_later_bouts(key, cause, &mut reverted);
        self.drop_unused_withdraw_methods();
        self.settle_withdrawals();
        Ok(reverted)
    }

    /// `reopen_bout`, then both sides are `Withdrawn` and the parent slot `Vacant`, so the next
    /// opponent gets a walkover when known. Should a later revert put someone in one of these
    /// slots, the other side is beaten as `OpponentDisqualified`. An unplayed bout dropped and made
    /// again along the way keeps its number (ruling P22).
    pub fn disqualify_both(
        &mut self,
        key: BoutKey,
        cause: RevertCause,
    ) -> Result<Vec<BoutKey>, BracketError> {
        let numbers: BTreeMap<BoutKey, u32> = self
            .bouts
            .iter()
            .map(|(&bout, stored)| (bout, stored.number))
            .collect();
        let reverted = self.reopen_bout(key, cause)?;
        let sides = self
            .pair_slots(key)
            .map(|[red, blue]| [red.entrant, blue.entrant]);
        for entrant in sides.into_iter().flatten().flatten() {
            self.withdraw_methods
                .insert(entrant, WinMethod::OpponentDisqualified);
        }
        self.set_outcomes(key, [Outcome::Withdrawn, Outcome::Withdrawn]);
        if let Some(parent) = key.sides().and_then(|[red, _]| red.parent()) {
            self.set_slot(
                parent,
                Slot {
                    entrant: None,
                    outcome: Outcome::Vacant,
                },
            );
        }
        self.derive_walkovers();
        self.sync_bouts();
        self.settle_withdrawals();
        self.restore_numbers(&numbers);
        Ok(reverted)
    }

    /// Gives each bout still here its old number; a bout that has taken it meanwhile swaps, so
    /// numbers stay unique.
    fn restore_numbers(&mut self, numbers: &BTreeMap<BoutKey, u32>) {
        for (key, &number) in numbers {
            let Some(current) = self.bouts.get(key).map(|bout| bout.number) else {
                continue;
            };
            if let Some(taken) = self.bouts.values_mut().find(|b| b.number == number) {
                taken.number = current;
            }
            if let Some(bout) = self.bouts.get_mut(key) {
                bout.number = number;
            }
        }
    }

    fn revert_with_later_bouts(
        &mut self,
        key: BoutKey,
        cause: RevertCause,
        reverted: &mut Vec<BoutKey>,
    ) {
        reverted.push(key);
        for later in self.later_bouts_with_results(key) {
            self.revert_with_later_bouts(later, RevertCause::Cascade { from: key }, reverted);
        }
        self.revert_result(key, cause);
    }

    /// The nearest bout above with a result, then the third-place bout after a semifinal. The
    /// further ones above are found from the nearest, whose own result they rest on.
    fn later_bouts_with_results(&self, key: BoutKey) -> Vec<BoutKey> {
        let BoutKey::Main { round, pair } = key else {
            return Vec::new();
        };
        let above = (1..round).rev().map(|r| BoutKey::Main {
            round: r,
            pair: pair >> (round - r),
        });
        let third_place = std::iter::once(BoutKey::ThirdPlace).filter(|_| round == 2);
        let with_result = |k: &BoutKey| self.bouts.get(k).is_some_and(has_result);
        above
            .filter(with_result)
            .take(1)
            .chain(third_place.filter(with_result))
            .collect()
    }

    /// The bouts above are reverted by now, so every slot above holds only what was derived.
    fn revert_result(&mut self, key: BoutKey, cause: RevertCause) {
        if let Some(bout) = self.bouts.get_mut(&key) {
            let result = RevertedResult {
                attempts: std::mem::take(&mut bout.attempts),
                team: bout.team.take(),
                winner: bout.winner.take(),
                cause,
            };
            bout.reverted.push(result);
            bout.tuls_required = None;
        }
        let above = key.sides().and_then(|[red, _]| red.parent());
        for r in std::iter::successors(above, |r| r.parent()) {
            self.set_slot(r, Slot::EMPTY);
        }
        self.retract(key);
    }

    /// A method is kept only for an entrant still `Withdrawn` somewhere.
    fn drop_unused_withdraw_methods(&mut self) {
        let withdrawn: BTreeSet<DivisionEntryId> = self
            .slots
            .iter()
            .flatten()
            .chain(self.third_place.iter().flatten())
            .filter(|slot| slot.outcome == Outcome::Withdrawn)
            .filter_map(|slot| slot.entrant)
            .collect();
        self.withdraw_methods.retain(|e, _| withdrawn.contains(e));
    }

    /// `NoSuchBout` out of range, `BoutNotReady` until both entrants are known. An undecided bout
    /// with a `Withdrawn` side is not ready either: only the automatic decision plays it.
    pub(super) fn bout_to_play(&self, key: BoutKey) -> Result<&Bout, BracketError> {
        let Some(sides) = self.pair_slots(key) else {
            return Err(BracketError::NoSuchBout(key));
        };
        if !self.pair_complete(key) {
            return Err(BracketError::BoutNotReady(key));
        }
        let bout = self.bout(key)?;
        let withdrawn = sides.iter().any(|s| s.outcome == Outcome::Withdrawn);
        if withdrawn && bout.winner.is_none() {
            return Err(BracketError::BoutNotReady(key));
        }
        Ok(bout)
    }

    /// Withdraws an entrant still alive from where it stands and returns the bouts decided now,
    /// following any chain of decisions upward. A pending bout goes to the opponent at once with
    /// `method`; until the opponent is known the slot stays `Withdrawn`, the method is kept, and
    /// the bout decides itself when one arrives. If no one can arrive, a `Vacant` goes upward. A
    /// semifinal loser with a third-place bout ahead withdraws from that bout. An entrant with a
    /// final place, or already withdrawn, changes nothing. `UnknownEntrant` if not in the bracket.
    pub fn withdraw_entrant(
        &mut self,
        e: DivisionEntryId,
        method: WinMethod,
    ) -> Result<Vec<BoutKey>, BracketError> {
        let Some(top) = self.all_slots().find(|&r| self.holds(r, e)) else {
            return Err(BracketError::UnknownEntrant(e));
        };
        let lost = self.all_slots().any(|r| {
            self.holds(r, e) && self.slot(r).is_ok_and(|slot| slot.outcome == Outcome::Loss)
        });
        if lost {
            let bout_ahead = self.bout_position(BoutKey::ThirdPlace).is_ok();
            let third_place_slot = self
                .third_place
                .iter_mut()
                .flatten()
                .filter(|_| bout_ahead)
                .find(|slot| slot.entrant == Some(e) && slot.outcome == Outcome::None);
            match third_place_slot {
                Some(slot) => slot.outcome = Outcome::Withdrawn,
                None => return Ok(Vec::new()),
            }
        } else {
            let already = self.slot(top)?.outcome == Outcome::Withdrawn;
            if top.round == 0 || already {
                return Ok(Vec::new());
            }
            self.set_slot(
                top,
                Slot {
                    entrant: Some(e),
                    outcome: Outcome::Withdrawn,
                },
            );
        }
        self.withdraw_methods.insert(e, method);
        Ok(self.settle_withdrawals())
    }

    /// Plays out everything `Withdrawn` slots make due, until nothing is: returns the bouts decided.
    pub(super) fn settle_withdrawals(&mut self) -> Vec<BoutKey> {
        let mut decided = Vec::new();
        loop {
            if let Some((key, winner)) = self.forfeit_due() {
                self.forfeit(key, winner);
                decided.push(key);
            } else if let Some(r) = self.vacancy_due() {
                self.set_slot(
                    r,
                    Slot {
                        entrant: None,
                        outcome: Outcome::Vacant,
                    },
                );
                self.derive_walkovers();
                self.sync_bouts();
            } else {
                return decided;
            }
        }
    }

    /// An undecided complete pair with exactly one `Withdrawn` side, and the side that wins it.
    fn forfeit_due(&self) -> Option<(BoutKey, Side)> {
        self.main_pairs()
            .chain(std::iter::once(BoutKey::ThirdPlace))
            .filter(|&key| self.pair_complete(key))
            .filter(|key| self.bouts.get(key).is_none_or(|b| b.winner.is_none()))
            .find_map(|key| {
                let [red, blue] = self.pair_slots(key)?;
                match (red.outcome, blue.outcome) {
                    (Outcome::Withdrawn, Outcome::Withdrawn) => None,
                    (Outcome::Withdrawn, _) => Some((key, Side::Blue)),
                    (_, Outcome::Withdrawn) => Some((key, Side::Red)),
                    _ => None,
                }
            })
    }

    /// An empty slot both of whose children are closed, at least one by a withdrawal or a vacancy.
    fn vacancy_due(&self) -> Option<SlotRef> {
        let gone = |r: SlotRef| {
            self.slot(r)
                .is_ok_and(|slot| matches!(slot.outcome, Outcome::Withdrawn | Outcome::Vacant))
        };
        self.all_slots().find(|&r| {
            let children = r.children();
            self.slot(r) == Ok(&Slot::EMPTY)
                && children.iter().any(|&c| gone(c))
                && children.iter().all(|&c| gone(c) || !self.subtree_live(c))
        })
    }

    /// The automatic decision: one more attempt with no scores, the withdrawer's slot stays as it
    /// is.
    fn forfeit(&mut self, key: BoutKey, winner: Side) {
        let method = self
            .pair_slots(key)
            .and_then(|sides| match winner {
                Side::Red => sides[1].entrant,
                Side::Blue => sides[0].entrant,
            })
            .and_then(|e| self.withdraw_methods.remove(&e));
        if let Some(bout) = self.bouts.get_mut(&key) {
            let seq = bout.attempts.last().map_or(1, |a| a.seq.saturating_add(1));
            bout.attempts.push(Attempt {
                seq,
                scores: AttemptScores::None,
                outcome: AttemptOutcome::Winner {
                    side: winner,
                    method: method.unwrap_or(WinMethod::OpponentWithdrew),
                },
                duration_seconds: None,
            });
            bout.winner = Some(winner);
        }
        self.move_winner(key, winner, Outcome::Withdrawn);
    }

    fn advance(&mut self, key: BoutKey, winner: Side) {
        self.move_winner(key, winner, Outcome::Loss);
        self.settle_withdrawals();
    }

    fn move_winner(&mut self, key: BoutKey, winner: Side, loser_outcome: Outcome) {
        self.set_outcomes(
            key,
            match winner {
                Side::Red => [Outcome::Win, loser_outcome],
                Side::Blue => [loser_outcome, Outcome::Win],
            },
        );
        if let Some([red, blue]) = key.sides() {
            let won = match winner {
                Side::Red => red,
                Side::Blue => blue,
            };
            let entrant = self.slot(won).ok().and_then(|slot| slot.entrant);
            if let Some(parent) = won.parent() {
                self.set_slot(
                    parent,
                    Slot {
                        entrant,
                        outcome: Outcome::None,
                    },
                );
            }
        }
        self.settle_after_result(key);
        // The winner's copy may have replaced a `Withdrawn` slot (ruling P38).
        self.drop_unused_withdraw_methods();
    }

    fn retract(&mut self, key: BoutKey) {
        if key == BoutKey::ThirdPlace {
            self.set_outcomes(key, [Outcome::None, Outcome::None]);
        } else if let Some([red, blue]) = key.sides() {
            self.set_outcomes(
                key,
                [
                    self.outcome_before_bout(red),
                    self.outcome_before_bout(blue),
                ],
            );
            if let Some(parent) = red.parent() {
                self.set_slot(parent, Slot::EMPTY);
            }
        }
        self.settle_after_result(key);
    }

    /// A slot's copy of its entrant came by walkover unless a decided bout fed it. Only `Walkover`
    /// copies are wiped when walkovers are derived, so the outcome must be restored.
    fn outcome_before_bout(&self, r: SlotRef) -> Outcome {
        let feeder = BoutKey::Main {
            round: r.round + 1,
            pair: r.position,
        };
        let fed_by_bout = self.bouts.get(&feeder).is_some_and(|b| b.winner.is_some());
        if self.is_copy(r) && !fed_by_bout {
            Outcome::Walkover
        } else {
            Outcome::None
        }
    }

    /// Follows the winner's copies up through walkovers to the bout they lead to. A withdrawal
    /// waiting further up counts as played: it stands on this result. A bout with only reverted
    /// history stands on nothing.
    fn later_bout_played(&self, key: BoutKey, winner: Side) -> bool {
        let Some([red, blue]) = key.sides() else {
            return false;
        };
        let won = match winner {
            Side::Red => red,
            Side::Blue => blue,
        };
        let entrant = self.slot(won).ok().and_then(|slot| slot.entrant);
        let main_bout_played = entrant.is_some_and(|e| {
            std::iter::successors(won.parent(), |r| r.parent())
                .take_while(|&r| self.holds(r, e))
                .any(|r| {
                    let next = BoutKey::Main {
                        round: r.round,
                        pair: r.position / 2,
                    };
                    self.bouts.get(&next).is_some_and(has_result)
                        || self.slot(r).is_ok_and(|s| s.outcome == Outcome::Withdrawn)
                })
        });
        let third_place_played = matches!(key, BoutKey::Main { round: 2, .. })
            && (self.bouts.get(&BoutKey::ThirdPlace).is_some_and(has_result)
                || self.third_place_has_withdrawn_side());
        main_bout_played || third_place_played
    }

    /// Red first.
    fn set_outcomes(&mut self, key: BoutKey, outcomes: [Outcome; 2]) {
        if key == BoutKey::ThirdPlace {
            for (slot, outcome) in self.third_place.iter_mut().flatten().zip(outcomes) {
                slot.outcome = outcome;
            }
        } else {
            for (r, outcome) in key.sides().into_iter().flatten().zip(outcomes) {
                if let Ok(slot) = self.slot(r) {
                    let entrant = slot.entrant;
                    self.set_slot(r, Slot { entrant, outcome });
                }
            }
        }
    }

    /// A semifinal changes its slot of the third-place bout; then walkovers and bouts follow.
    fn settle_after_result(&mut self, key: BoutKey) {
        if let BoutKey::Main { round: 2, pair } = key {
            let loser = self.semifinal_loser(pair);
            let slot = self
                .third_place
                .as_mut()
                .and_then(|slots| slots.get_mut(pair as usize));
            if let Some(slot) = slot {
                *slot = loser;
            }
        }
        self.derive_walkovers();
        self.sync_bouts();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{BoutPosition, DrawEntrant, JudgeTulScore, RoundStage, TulPassKind};
    use super::*;
    use crate::bracket::{draw, places, Outcome, Place, SlotRef};
    use crate::{DivisionState, DrawMode, TulScore, TulSelection};

    fn e(i: i64) -> DivisionEntryId {
        DivisionEntryId(i)
    }

    fn s(round: u8, position: u32) -> SlotRef {
        SlotRef { round, position }
    }

    fn pair(round: u8, pair: u32) -> BoutKey {
        BoutKey::Main { round, pair }
    }

    fn holder(b: &Bracket, r: SlotRef) -> Option<DivisionEntryId> {
        b.slot(r).unwrap().entrant
    }

    fn outcome(b: &Bracket, r: SlotRef) -> Outcome {
        b.slot(r).unwrap().outcome
    }

    /// Entrants 1..=n at the first n entry-round positions.
    fn filled(depth: u8, n: i64) -> Bracket {
        let mut b = Bracket::empty(depth);
        for i in 1..=n {
            b.place_entrant(s(depth, (i - 1) as u32), e(i)).unwrap();
        }
        b
    }

    fn two_entrants() -> Bracket {
        filled(1, 2)
    }

    #[test]
    fn decide_takes_the_seq_after_the_last_attempt_not_after_the_count() {
        let mut b = two_entrants();
        let key = pair(1, 0);
        b.record_attempt(key, manual(2, AttemptOutcome::Tie))
            .unwrap();
        b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        let seqs: Vec<u8> = b
            .bout(key)
            .unwrap()
            .attempts
            .iter()
            .map(|a| a.seq)
            .collect();
        assert_eq!(seqs, vec![2, 3]);
    }

    fn drawn(n: i64, mode: DrawMode) -> Bracket {
        let entrants: Vec<DrawEntrant> = (1..=n)
            .map(|i| DrawEntrant {
                id: e(i),
                key: None,
                seed: None,
            })
            .collect();
        draw(&entrants, mode, 7).unwrap().0
    }

    fn votes(red: u8, tie: u8, blue: u8) -> VoteTally {
        VoteTally { red, blue, tie }
    }

    fn sparring(seq: u8, tally: VoteTally, outcome: AttemptOutcome) -> Attempt {
        Attempt {
            seq,
            scores: AttemptScores::Sparring(SparringScores {
                judges: vec![JudgeTotal::default(); 4],
                red: SideStats::default(),
                blue: SideStats::default(),
                tally,
            }),
            outcome,
            duration_seconds: None,
        }
    }

    fn manual(seq: u8, outcome: AttemptOutcome) -> Attempt {
        Attempt {
            seq,
            scores: AttemptScores::None,
            outcome,
            duration_seconds: None,
        }
    }

    fn won(side: Side, method: WinMethod) -> AttemptOutcome {
        AttemptOutcome::Winner { side, method }
    }

    fn red_wins(b: &mut Bracket, key: BoutKey) {
        b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
    }

    fn tul_pass(kind: TulPassKind, cards: [(u16, u16); 5]) -> TulPass {
        TulPass {
            kind,
            red_tul: None,
            blue_tul: None,
            selection: TulSelection::Manual,
            scores: (0u8..)
                .zip(cards)
                .map(|(seat, (red, blue))| JudgeTulScore {
                    seat,
                    red: TulScore::single(red).unwrap(),
                    blue: TulScore::single(blue).unwrap(),
                })
                .collect(),
            red_seconds: None,
            blue_seconds: None,
        }
    }

    fn tul(seq: u8, pass: TulPass, outcome: AttemptOutcome) -> Attempt {
        Attempt {
            seq,
            scores: AttemptScores::Tul(pass),
            outcome,
            duration_seconds: None,
        }
    }

    // --- Brief tests ---

    #[test]
    fn winner_moves_up_and_outcomes_are_set() {
        let mut b = two_entrants();
        b.decide(pair(1, 0), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(holder(&b, s(0, 0)), Some(e(1)));
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Win);
        assert_eq!(outcome(&b, s(1, 1)), Outcome::Loss);
        assert_eq!(b.bout(pair(1, 0)).unwrap().winner, Some(Side::Red));
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn blue_winner_moves_up() {
        let mut b = filled(2, 4);
        b.decide(pair(2, 1), Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(holder(&b, s(1, 1)), Some(e(4)));
        assert_eq!(outcome(&b, s(1, 1)), Outcome::None);
        assert_eq!(outcome(&b, s(2, 2)), Outcome::Loss);
        assert_eq!(outcome(&b, s(2, 3)), Outcome::Win);
    }

    #[test]
    fn replay_is_idempotent() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        b.decide(k, Side::Red, WinMethod::OpponentNoShow).unwrap();
        let once = b.clone();
        assert_eq!(b.decide(k, Side::Red, WinMethod::OpponentNoShow), Ok(()));
        assert_eq!(b, once);
        assert_eq!(
            b.decide(k, Side::Blue, WinMethod::OpponentNoShow),
            Err(BracketError::AlreadyDecided(k))
        );
        assert_eq!(
            b.decide(k, Side::Red, WinMethod::ManualEntry),
            Err(BracketError::AlreadyDecided(k)),
            "same side by another method is a different result"
        );
        assert_eq!(b, once);
    }

    #[test]
    fn not_ready_and_unknown() {
        let mut b = filled(2, 3);
        let not_ready = pair(1, 0);
        assert_eq!(
            b.decide(not_ready, Side::Red, WinMethod::ManualEntry),
            Err(BracketError::BoutNotReady(not_ready))
        );
        for unknown in [pair(2, 2), pair(3, 0), pair(0, 0)] {
            assert_eq!(
                b.decide(unknown, Side::Red, WinMethod::ManualEntry),
                Err(BracketError::NoSuchBout(unknown))
            );
            assert_eq!(b.bout(unknown), Err(BracketError::NoSuchBout(unknown)));
            assert_eq!(
                b.bout_entrants(unknown),
                Err(BracketError::NoSuchBout(unknown))
            );
        }
        assert_eq!(
            b.decide(BoutKey::ThirdPlace, Side::Red, WinMethod::ManualEntry),
            Err(BracketError::NoSuchBout(BoutKey::ThirdPlace))
        );
    }

    #[test]
    fn undo_respects_later_bouts() {
        let mut b = filled(2, 4);
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        red_wins(&mut b, pair(1, 0));
        assert_eq!(
            b.undo_last_attempt(pair(2, 0)),
            Err(BracketError::LaterBoutPlayed)
        );
        b.undo_last_attempt(pair(1, 0)).unwrap();
        assert_eq!(holder(&b, s(0, 0)), None);
        b.undo_last_attempt(pair(2, 0)).unwrap();
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(outcome(&b, s(1, 0)), Outcome::None);
        assert_eq!(outcome(&b, s(2, 0)), Outcome::None);
        assert_eq!(outcome(&b, s(2, 1)), Outcome::None);
        let bout = b.bout(pair(2, 0)).unwrap();
        assert_eq!(bout.winner, None);
        assert!(bout.attempts.is_empty());
        assert!(
            !b.bouts.contains_key(&pair(1, 0)),
            "the final lost its entrant"
        );
        assert_eq!(b.pending_bouts(), vec![pair(2, 0)]);
    }

    #[test]
    fn tie_keeps_bout_pending() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        assert_eq!(
            b.record_attempt(k, manual(1, AttemptOutcome::Tie)),
            Ok(None)
        );
        assert!(b.pending_bouts().contains(&k));
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(
            b.record_attempt(k, manual(2, won(Side::Blue, WinMethod::ExtraRound))),
            Ok(Some(Side::Blue))
        );
        assert_eq!(b.bout(k).unwrap().attempts.len(), 2);
        assert_eq!(holder(&b, s(0, 0)), Some(e(2)));
    }

    #[test]
    fn declared_winner_must_match_the_votes() {
        let mut b = two_entrants();
        let k = BoutKey::Main { round: 1, pair: 0 };
        let bad = sparring(
            1,
            votes(1, 3, 0),
            AttemptOutcome::Winner {
                side: Side::Red,
                method: WinMethod::JudgesVotes,
            },
        ); // 1–3–0 is a tie
        assert_eq!(
            b.record_attempt(k, bad),
            Err(BracketError::OutcomeContradictsVotes(k))
        );
        let bad_tie = sparring(1, votes(3, 0, 1), AttemptOutcome::Tie);
        assert_eq!(
            b.record_attempt(k, bad_tie),
            Err(BracketError::OutcomeContradictsVotes(k))
        );
        assert_eq!(
            b.record_attempt(k, sparring(1, votes(1, 3, 0), AttemptOutcome::Tie)),
            Ok(None)
        );
        assert_eq!(
            b.record_attempt(
                k,
                sparring(
                    2,
                    votes(3, 1, 0),
                    AttemptOutcome::Winner {
                        side: Side::Red,
                        method: WinMethod::ExtraRound
                    }
                )
            ),
            Ok(Some(Side::Red))
        );
    }

    #[test]
    fn non_vote_methods_are_not_checked_against_votes() {
        let mut b = two_entrants();
        let attempt = sparring(
            1,
            votes(0, 0, 4),
            won(Side::Red, WinMethod::OpponentAccumulatedPenalties),
        );
        assert_eq!(b.record_attempt(pair(1, 0), attempt), Ok(Some(Side::Red)));
    }

    #[test]
    fn every_method_round_trips_and_classifies() {
        use WinMethod::*;
        let all = [
            JudgesVotes,
            ExtraRound,
            FirstTechnique,
            OpponentAccumulatedPenalties,
            OpponentDisqualified,
            OpponentNoShow,
            OpponentEquipmentNotReplaced,
            OpponentCoachNotReplaced,
            OpponentMedicalTimeExceeded,
            OpponentUnableToContinue,
            InjuredByOpponentFault,
            BothInjuredPointsAtStop,
            BothInjuredBrigadeDecision,
            OpponentRefusedMedicalOrders,
            OpponentWithdrew,
            OpponentRemovedAtWeighIn,
            TeamVotes,
            TeamExtraBout,
            ProtestDecision,
            ManualEntry,
        ];
        for method in all {
            let text = serde_json::to_string(&method).unwrap();
            assert_eq!(serde_json::from_str::<WinMethod>(&text).unwrap(), method);
            assert_eq!(
                method.needs_votes(),
                matches!(method, JudgesVotes | ExtraRound),
                "{method:?}"
            );
            assert_eq!(
                method.disqualifies_loser(),
                matches!(
                    method,
                    OpponentAccumulatedPenalties
                        | OpponentDisqualified
                        | OpponentNoShow
                        | OpponentEquipmentNotReplaced
                        | OpponentCoachNotReplaced
                        | OpponentRefusedMedicalOrders
                ),
                "{method:?}"
            );
        }
        assert!(OpponentNoShow.disqualifies_loser());
        assert!(!OpponentUnableToContinue.disqualifies_loser());
    }

    #[test]
    fn bout_numbers_follow_pending_order() {
        let mut b = filled(3, 8);
        b.set_third_place_match(true).unwrap();
        let number = |b: &Bracket, key| b.bout(key).unwrap().number;
        for p in 0..4 {
            assert_eq!(number(&b, pair(3, p)), p + 1);
            red_wins(&mut b, pair(3, p));
        }
        assert_eq!(number(&b, pair(2, 0)), 5);
        assert_eq!(number(&b, pair(2, 1)), 6);
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        assert_eq!(number(&b, pair(1, 0)), 7);
        assert_eq!(number(&b, BoutKey::ThirdPlace), 8);
        assert_eq!(b.pending_bouts(), vec![pair(1, 0), BoutKey::ThirdPlace]);
    }

    #[test]
    fn scores_are_stored_verbatim() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        let scores = SparringScores {
            judges: vec![
                JudgeTotal { red: 5, blue: 3 },
                JudgeTotal { red: 4, blue: 4 },
                JudgeTotal { red: 6, blue: 2 },
                JudgeTotal { red: 1, blue: 7 },
            ],
            red: SideStats {
                warnings: 1,
                remarks: 2,
            },
            blue: SideStats {
                warnings: 0,
                remarks: 1,
            },
            tally: votes(2, 1, 1),
        };
        let attempt = Attempt {
            seq: 1,
            scores: AttemptScores::Sparring(scores.clone()),
            outcome: won(Side::Red, WinMethod::JudgesVotes),
            duration_seconds: Some(120),
        };
        b.record_attempt(k, attempt.clone()).unwrap();
        assert_eq!(b.bout(k).unwrap().attempts, vec![attempt]);

        let mut b = two_entrants();
        let three = Attempt {
            seq: 1,
            scores: AttemptScores::Sparring(SparringScores {
                judges: scores.judges[..3].to_vec(),
                ..scores
            }),
            outcome: won(Side::Red, WinMethod::JudgesVotes),
            duration_seconds: None,
        };
        assert_eq!(
            b.record_attempt(k, three),
            Err(BracketError::WrongJudgeCount {
                expected: 4,
                got: 3
            })
        );
        assert!(b.bout(k).unwrap().attempts.is_empty());
    }

    // --- Idempotent record_attempt ---

    #[test]
    fn the_exact_stored_attempt_is_a_no_op_at_any_time() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        let tie = sparring(1, votes(1, 3, 0), AttemptOutcome::Tie);
        let win = sparring(2, votes(3, 1, 0), won(Side::Red, WinMethod::ExtraRound));

        b.record_attempt(k, tie.clone()).unwrap();
        let tied = b.clone();
        assert_eq!(b.record_attempt(k, tie.clone()), Ok(None));
        assert_eq!(b, tied);

        b.record_attempt(k, win.clone()).unwrap();
        let decided = b.clone();
        assert_eq!(b.record_attempt(k, win), Ok(Some(Side::Red)));
        assert_eq!(b.record_attempt(k, tie), Ok(Some(Side::Red)));
        assert_eq!(b, decided);
    }

    #[test]
    fn a_different_attempt_with_a_stored_seq_is_refused() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        b.record_attempt(k, manual(1, AttemptOutcome::Tie)).unwrap();
        let tied = b.clone();
        assert_eq!(
            b.record_attempt(k, manual(1, won(Side::Red, WinMethod::ManualEntry))),
            Err(BracketError::AlreadyDecided(k)),
            "a seq already stored, even while the bout is still pending"
        );
        assert_eq!(b, tied);
    }

    #[test]
    fn a_new_attempt_on_a_decided_bout_is_refused() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        red_wins(&mut b, k);
        let decided = b.clone();
        assert_eq!(
            b.record_attempt(k, manual(2, won(Side::Red, WinMethod::ManualEntry))),
            Err(BracketError::AlreadyDecided(k))
        );
        assert_eq!(
            b.record_attempt(k, manual(2, AttemptOutcome::Tie)),
            Err(BracketError::AlreadyDecided(k))
        );
        assert_eq!(b, decided);
    }

    #[test]
    fn a_stale_seq_below_the_last_stored_is_refused() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        b.record_attempt(k, manual(2, AttemptOutcome::Tie)).unwrap();
        let tied = b.clone();
        assert_eq!(
            b.record_attempt(k, manual(1, AttemptOutcome::Tie)),
            Err(BracketError::AlreadyDecided(k))
        );
        assert_eq!(b, tied);
    }

    #[test]
    fn decide_takes_the_next_seq_after_a_tie() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        b.record_attempt(k, manual(1, AttemptOutcome::Tie)).unwrap();
        b.decide(k, Side::Blue, WinMethod::FirstTechnique).unwrap();
        let attempts = &b.bout(k).unwrap().attempts;
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[1].seq, 2);
        assert_eq!(attempts[1].scores, AttemptScores::None);
        assert_eq!(
            attempts[1].outcome,
            won(Side::Blue, WinMethod::FirstTechnique)
        );
    }

    #[test]
    fn a_refused_attempt_changes_nothing() {
        let mut b = filled(2, 4);
        let before = b.clone();
        let k = pair(2, 0);
        let bad = sparring(1, votes(0, 0, 4), won(Side::Red, WinMethod::JudgesVotes));
        assert_eq!(
            b.record_attempt(k, bad),
            Err(BracketError::OutcomeContradictsVotes(k))
        );
        assert_eq!(b, before);
    }

    // --- Vote check ---

    #[test]
    fn manual_scores_and_empty_judges_carry_no_votes_to_check() {
        let mut b = two_entrants();
        let manual_entry = manual(1, won(Side::Red, WinMethod::JudgesVotes));
        assert_eq!(
            b.record_attempt(pair(1, 0), manual_entry),
            Ok(Some(Side::Red))
        );

        let mut b = two_entrants();
        let no_cards = Attempt {
            seq: 1,
            scores: AttemptScores::Sparring(SparringScores {
                judges: Vec::new(),
                red: SideStats::default(),
                blue: SideStats::default(),
                tally: votes(0, 0, 4),
            }),
            outcome: won(Side::Red, WinMethod::JudgesVotes),
            duration_seconds: None,
        };
        assert_eq!(b.record_attempt(pair(1, 0), no_cards), Ok(Some(Side::Red)));
    }

    #[test]
    fn continues_is_stored_unchecked_and_keeps_the_bout_pending() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        let attempt = sparring(1, votes(4, 0, 0), AttemptOutcome::Continues);
        assert_eq!(b.record_attempt(k, attempt), Ok(None));
        assert_eq!(b.pending_bouts(), vec![k]);
    }

    #[test]
    fn tul_winner_is_checked_against_the_cards() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        let cards = [(80, 70), (80, 70), (80, 70), (60, 90), (60, 90)];
        let pass = || tul_pass(TulPassKind::Regular, cards);
        assert_eq!(
            b.store_attempt(k, tul(1, pass(), won(Side::Blue, WinMethod::JudgesVotes))),
            Err(BracketError::OutcomeContradictsVotes(k))
        );
        assert_eq!(
            b.store_attempt(k, tul(1, pass(), AttemptOutcome::Tie)),
            Err(BracketError::OutcomeContradictsVotes(k))
        );
        assert_eq!(
            b.store_attempt(k, tul(1, pass(), won(Side::Red, WinMethod::JudgesVotes))),
            Ok(Some(Side::Red))
        );
    }

    #[test]
    fn regular_tul_passes_are_voted_on_each_judges_sum() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        let first = tul_pass(
            TulPassKind::Regular,
            [(80, 78), (80, 78), (80, 78), (60, 80), (60, 80)],
        );
        let second = tul_pass(
            TulPassKind::Regular,
            [(80, 80), (80, 80), (80, 80), (60, 80), (60, 80)],
        );
        b.store_attempt(k, tul(1, first, AttemptOutcome::Continues))
            .unwrap();
        // The second pass alone goes to blue; the sums go to red.
        assert_eq!(
            b.store_attempt(k, tul(2, second, won(Side::Red, WinMethod::JudgesVotes))),
            Ok(Some(Side::Red))
        );
    }

    #[test]
    fn a_tie_break_tul_is_voted_on_its_own() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        let tied = tul_pass(TulPassKind::Regular, [(80, 80); 5]);
        let tie_break = tul_pass(
            TulPassKind::TieBreak,
            [(70, 80), (70, 80), (70, 80), (60, 50), (60, 50)],
        );
        b.store_attempt(k, tul(1, tied, AttemptOutcome::Tie))
            .unwrap();
        assert_eq!(
            b.store_attempt(
                k,
                tul(2, tie_break, won(Side::Blue, WinMethod::JudgesVotes))
            ),
            Ok(Some(Side::Blue))
        );
    }

    // --- Advancement ---

    #[test]
    fn bout_entrants_follow_the_tree() {
        let mut b = filled(2, 4);
        assert_eq!(b.bout_entrants(pair(2, 1)), Ok((Some(e(3)), Some(e(4)))));
        assert_eq!(b.bout_entrants(pair(1, 0)), Ok((None, None)));
        b.decide(pair(2, 1), Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(b.bout_entrants(pair(1, 0)), Ok((None, Some(e(4)))));
    }

    #[test]
    fn a_winner_walks_over_when_nothing_can_reach_the_parents_sibling() {
        let mut b = filled(2, 2);
        red_wins(&mut b, pair(2, 0));
        assert_eq!(holder(&b, s(1, 0)), Some(e(1)));
        assert_eq!(outcome(&b, s(1, 0)), Outcome::None);
        assert_eq!(holder(&b, s(0, 0)), Some(e(1)));
        assert_eq!(outcome(&b, s(0, 0)), Outcome::Walkover);
        assert_eq!(b.state(), DivisionState::Finished);

        b.undo_last_attempt(pair(2, 0)).unwrap();
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(b, filled(2, 2));
    }

    #[test]
    fn no_walkover_while_a_feeder_is_pending() {
        let mut b = filled(2, 4);
        red_wins(&mut b, pair(2, 0));
        assert_eq!(holder(&b, s(1, 0)), Some(e(1)));
        assert_eq!(holder(&b, s(0, 0)), None);
    }

    // --- Undo ---

    #[test]
    fn undo_needs_an_attempt_and_a_bout() {
        let mut b = filled(2, 4);
        assert_eq!(
            b.undo_last_attempt(pair(2, 0)),
            Err(BracketError::BoutNotDecided(pair(2, 0)))
        );
        assert_eq!(
            b.undo_last_attempt(pair(1, 0)),
            Err(BracketError::NoSuchBout(pair(1, 0)))
        );
        assert_eq!(
            b.undo_last_attempt(pair(5, 0)),
            Err(BracketError::NoSuchBout(pair(5, 0)))
        );
    }

    #[test]
    fn undo_of_a_tie_only_drops_the_attempt() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        let fresh = b.clone();
        b.record_attempt(k, manual(1, AttemptOutcome::Tie)).unwrap();
        b.undo_last_attempt(k).unwrap();
        assert_eq!(b, fresh);
    }

    #[test]
    fn undo_of_a_tie_renumbers_once_nothing_is_played() {
        let mut b = Bracket::empty(3);
        for (position, i) in [(0, 1), (1, 2), (2, 3), (4, 4), (5, 5)] {
            b.place_entrant(s(3, position), e(i)).unwrap();
        }
        let (a, middle, c) = (pair(3, 0), pair(3, 1), pair(3, 2));
        let number = |b: &Bracket, key| b.bout(key).unwrap().number;
        assert_eq!((number(&b, a), number(&b, c)), (1, 2));

        b.record_attempt(c, manual(1, AttemptOutcome::Tie)).unwrap();
        assert_eq!(b.add_entrant(e(6)), Ok(s(3, 3)));
        assert_eq!(
            number(&b, middle),
            3,
            "canonical 2 is taken by the tied bout"
        );
        assert_eq!(number(&b, c), 2, "numbers hold while a bout is played");

        b.undo_last_attempt(c).unwrap();
        assert!(!b.has_played_bouts());
        assert_eq!(
            (number(&b, a), number(&b, middle), number(&b, c)),
            (1, 2, 3)
        );
    }

    #[test]
    fn undo_goes_back_to_the_tie_before_the_winner() {
        let mut b = two_entrants();
        let k = pair(1, 0);
        b.record_attempt(k, manual(1, AttemptOutcome::Tie)).unwrap();
        let tied = b.clone();
        b.record_attempt(k, manual(2, won(Side::Blue, WinMethod::ExtraRound)))
            .unwrap();
        b.undo_last_attempt(k).unwrap();
        assert_eq!(b, tied);
        assert_eq!(b.pending_bouts(), vec![k]);
    }

    #[test]
    fn undo_of_the_only_result_lets_another_winner_in() {
        let mut b = filled(2, 4);
        let k = pair(2, 0);
        red_wins(&mut b, k);
        b.undo_last_attempt(k).unwrap();
        b.decide(k, Side::Blue, WinMethod::ManualEntry).unwrap();
        assert_eq!(holder(&b, s(1, 0)), Some(e(2)));
    }

    #[test]
    fn undo_restores_a_walkover_copy_and_a_later_edit_derives_correctly() {
        let mut b = Bracket::empty(3);
        for (position, i) in [(0, 1), (2, 2), (3, 3)] {
            b.place_entrant(s(3, position), e(i)).unwrap();
        }
        assert_eq!(outcome(&b, s(2, 0)), Outcome::Walkover);
        red_wins(&mut b, pair(3, 1));
        red_wins(&mut b, pair(2, 0));
        assert_eq!(outcome(&b, s(2, 0)), Outcome::Win);

        b.undo_last_attempt(pair(2, 0)).unwrap();
        assert_eq!(holder(&b, s(2, 0)), Some(e(1)));
        assert_eq!(outcome(&b, s(2, 0)), Outcome::Walkover);
        assert_eq!(outcome(&b, s(2, 1)), Outcome::None);
        assert_eq!(holder(&b, s(2, 1)), Some(e(2)), "a winner copy stays");
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(holder(&b, s(0, 0)), None);

        // A stale copy would survive here and leave e1 in a pair with no way to get there.
        b.place_entrant(s(3, 1), e(4)).unwrap();
        assert_eq!(holder(&b, s(2, 0)), None);
        assert_eq!(outcome(&b, s(2, 0)), Outcome::None);
        assert_eq!(b.pending_bouts(), vec![pair(3, 0)]);
        assert!(!b.bouts.contains_key(&pair(2, 0)));
    }

    #[test]
    fn undo_sees_a_later_bout_through_a_walkover_chain() {
        let mut b = Bracket::empty(3);
        for (position, i) in [(0, 1), (1, 2), (4, 3), (5, 4)] {
            b.place_entrant(s(3, position), e(i)).unwrap();
        }
        red_wins(&mut b, pair(3, 0));
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        red_wins(&mut b, pair(3, 2));
        red_wins(&mut b, pair(1, 0));
        let before = b.clone();
        assert_eq!(
            b.undo_last_attempt(pair(3, 0)),
            Err(BracketError::LaterBoutPlayed)
        );
        assert_eq!(b, before);

        b.undo_last_attempt(pair(1, 0)).unwrap();
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        assert_eq!(outcome(&b, s(1, 1)), Outcome::Walkover);
        b.undo_last_attempt(pair(3, 0)).unwrap();
        assert_eq!(holder(&b, s(2, 0)), None);
        assert_eq!(holder(&b, s(1, 0)), None);
    }

    #[test]
    fn a_tie_in_the_next_bout_also_blocks_undo() {
        let mut b = filled(2, 4);
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        b.record_attempt(pair(1, 0), manual(1, AttemptOutcome::Tie))
            .unwrap();
        assert_eq!(
            b.undo_last_attempt(pair(2, 0)),
            Err(BracketError::LaterBoutPlayed)
        );
    }

    #[test]
    fn undo_keeps_bout_numbers_unique_and_stable() {
        let mut b = filled(3, 8);
        for p in 0..4 {
            red_wins(&mut b, pair(3, p));
        }
        let numbers = |b: &Bracket| -> Vec<(BoutKey, u32)> {
            b.bouts.values().map(|x| (x.key, x.number)).collect()
        };
        let before = numbers(&b);
        b.undo_last_attempt(pair(3, 1)).unwrap();
        red_wins(&mut b, pair(3, 1));
        assert_eq!(numbers(&b), before);
    }

    // --- Third place ---

    fn semifinals_with_third_place() -> Bracket {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        b
    }

    #[test]
    fn third_place_fills_when_both_losers_are_known() {
        let mut b = semifinals_with_third_place();
        b.decide(pair(2, 0), Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(
            b.bout_entrants(BoutKey::ThirdPlace),
            Ok((Some(e(1)), None)),
            "red slot from pair 0"
        );
        assert_eq!(
            b.decide(BoutKey::ThirdPlace, Side::Red, WinMethod::ManualEntry),
            Err(BracketError::BoutNotReady(BoutKey::ThirdPlace))
        );
        assert!(!b.bouts.contains_key(&BoutKey::ThirdPlace));

        red_wins(&mut b, pair(2, 1));
        assert_eq!(
            b.bout_entrants(BoutKey::ThirdPlace),
            Ok((Some(e(1)), Some(e(4)))),
            "blue slot from pair 1"
        );
        assert_eq!(b.pending_bouts(), vec![pair(1, 0), BoutKey::ThirdPlace]);
    }

    #[test]
    fn the_second_semifinal_finishing_first_fills_the_blue_slot() {
        let mut b = semifinals_with_third_place();
        red_wins(&mut b, pair(2, 1));
        assert_eq!(b.bout_entrants(BoutKey::ThirdPlace), Ok((None, Some(e(4)))));
    }

    #[test]
    fn third_place_bout_has_no_parent() {
        let mut b = semifinals_with_third_place();
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        b.decide(BoutKey::ThirdPlace, Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(holder(&b, s(0, 0)), None);
        let third = b.third_place.as_ref().unwrap();
        assert_eq!(third[0].outcome, Outcome::Loss);
        assert_eq!(third[1].outcome, Outcome::Win);
        assert_eq!(b.pending_bouts(), vec![pair(1, 0)]);

        b.undo_last_attempt(BoutKey::ThirdPlace).unwrap();
        let third = b.third_place.as_ref().unwrap();
        assert_eq!(third[0].outcome, Outcome::None);
        assert_eq!(third[1].outcome, Outcome::None);
        assert_eq!(b.pending_bouts(), vec![pair(1, 0), BoutKey::ThirdPlace]);
    }

    #[test]
    fn undo_of_a_semifinal_retracts_its_loser_from_third_place() {
        let mut b = semifinals_with_third_place();
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        b.undo_last_attempt(pair(2, 1)).unwrap();
        assert_eq!(b.bout_entrants(BoutKey::ThirdPlace), Ok((Some(e(2)), None)));
        assert!(!b.bouts.contains_key(&BoutKey::ThirdPlace));
        assert_eq!(b.pending_bouts(), vec![pair(2, 1)]);
    }

    #[test]
    fn a_played_third_place_bout_blocks_undo_of_a_semifinal() {
        let mut b = semifinals_with_third_place();
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        red_wins(&mut b, BoutKey::ThirdPlace);
        assert_eq!(
            b.undo_last_attempt(pair(2, 0)),
            Err(BracketError::LaterBoutPlayed)
        );
    }

    #[test]
    fn no_third_place_bout_with_a_single_semifinal_loser() {
        let mut b = drawn(3, DrawMode::Spread);
        b.set_third_place_match(true).unwrap();
        while let Some(&key) = b.pending_bouts().first() {
            red_wins(&mut b, key);
        }
        assert!(!b.bouts.contains_key(&BoutKey::ThirdPlace));
        assert_eq!(b.state(), DivisionState::Finished);
    }

    // --- Bout position (N1) ---

    fn position(stage: RoundStage, index: u32, count: u32) -> BoutPosition {
        BoutPosition {
            stage,
            index,
            count,
        }
    }

    #[test]
    fn full_bracket_of_eight_has_structural_positions() {
        let mut b = filled(3, 8);
        let check = |b: &Bracket| {
            assert_eq!(
                b.bout_position(pair(3, 2)),
                Ok(position(RoundStage::Quarterfinal, 3, 4))
            );
            assert_eq!(
                b.bout_position(pair(2, 1)),
                Ok(position(RoundStage::Semifinal, 2, 2))
            );
            assert_eq!(
                b.bout_position(pair(1, 0)),
                Ok(position(RoundStage::Final, 1, 1))
            );
        };
        check(&b);
        while let Some(&key) = b.pending_bouts().first() {
            red_wins(&mut b, key);
        }
        assert_eq!(b.state(), DivisionState::Finished);
        check(&b);
    }

    #[test]
    fn deep_rounds_are_fractions() {
        let b = filled(4, 16);
        for p in 0..8 {
            assert_eq!(
                b.bout_position(pair(4, p)),
                Ok(position(RoundStage::Fraction { denominator: 8 }, p + 1, 8))
            );
        }

        let b = drawn(33, DrawMode::Spread);
        let real_pair = (0..32)
            .find(|&p| holder(&b, s(6, p * 2)).is_some() && holder(&b, s(6, p * 2 + 1)).is_some())
            .unwrap();
        assert_eq!(
            b.bout_position(pair(6, real_pair)),
            Ok(position(RoundStage::Fraction { denominator: 32 }, 1, 1))
        );
        for p in 0..16 {
            let found = b.bout_position(pair(5, p)).unwrap();
            assert_eq!(found.stage, RoundStage::Fraction { denominator: 16 });
            assert_eq!(found.index, p + 1);
            assert_eq!(found.count, 16);
        }
    }

    #[test]
    fn byes_are_not_bouts_in_the_count() {
        let b = drawn(5, DrawMode::Spread);
        let mut real = 0;
        for p in 0..4 {
            let k = pair(3, p);
            let both = holder(&b, s(3, p * 2)).is_some() && holder(&b, s(3, p * 2 + 1)).is_some();
            if both {
                real += 1;
                assert_eq!(
                    b.bout_position(k),
                    Ok(position(RoundStage::Quarterfinal, 1, 1))
                );
            } else {
                assert_eq!(b.bout_position(k), Err(BracketError::NoSuchBout(k)));
            }
        }
        assert_eq!(real, 1);
        assert_eq!(b.bout_position(pair(2, 1)).unwrap().count, 2);

        let b = drawn(5, DrawMode::Legacy);
        assert_eq!(
            b.bout_position(pair(3, 0)),
            Ok(position(RoundStage::Quarterfinal, 1, 1))
        );
        assert_eq!(
            b.bout_position(pair(3, 1)),
            Err(BracketError::NoSuchBout(pair(3, 1)))
        );
    }

    #[test]
    fn a_pair_keeps_its_position_while_its_entrants_are_unknown() {
        let mut b = filled(3, 8);
        assert_eq!(holder(&b, s(2, 0)), None);
        let before = b.bout_position(pair(2, 0));
        assert_eq!(before, Ok(position(RoundStage::Semifinal, 1, 2)));
        red_wins(&mut b, pair(3, 0));
        red_wins(&mut b, pair(3, 1));
        assert_eq!(b.bout_position(pair(2, 0)), before);
    }

    #[test]
    fn third_place_position_needs_both_losers_possible() {
        let mut b = filled(3, 8);
        assert_eq!(
            b.bout_position(BoutKey::ThirdPlace),
            Err(BracketError::NoSuchBout(BoutKey::ThirdPlace))
        );
        b.set_third_place_match(true).unwrap();
        assert_eq!(
            b.bout_position(BoutKey::ThirdPlace),
            Ok(position(RoundStage::ThirdPlace, 1, 1))
        );

        let mut b = drawn(3, DrawMode::Spread);
        b.set_third_place_match(true).unwrap();
        assert_eq!(
            b.bout_position(BoutKey::ThirdPlace),
            Err(BracketError::NoSuchBout(BoutKey::ThirdPlace))
        );
    }

    #[test]
    fn out_of_range_keys_have_no_position() {
        let b = filled(3, 8);
        for k in [pair(4, 0), pair(3, 4), pair(0, 0), pair(1, 1)] {
            assert_eq!(b.bout_position(k), Err(BracketError::NoSuchBout(k)));
        }
    }

    /// Entrants 1 and 2 in a pair, entrant 8 alone at the bottom with walkovers up to round 1, and
    /// withdrawn there before anyone can meet it.
    fn withdrawn_bye_holder() -> Bracket {
        let mut b = filled(3, 2);
        b.place_entrant(s(3, 7), e(8)).unwrap();
        assert_eq!(holder(&b, s(1, 1)), Some(e(8)));
        b.withdraw_entrant(e(8), WinMethod::OpponentRemovedAtWeighIn)
            .unwrap();
        assert_eq!(outcome(&b, s(1, 1)), Outcome::Withdrawn);
        assert_eq!(outcome(&b, s(3, 7)), Outcome::None);
        b
    }

    fn assert_won_by_kept_method(b: &Bracket, key: BoutKey, winner: Side) {
        let bout = b.bout(key).unwrap();
        assert_eq!(bout.winner, Some(winner));
        assert_eq!(
            bout.attempts.last().unwrap().outcome,
            AttemptOutcome::Winner {
                side: winner,
                method: WinMethod::OpponentRemovedAtWeighIn
            }
        );
        assert!(b.withdraw_methods.is_empty());
        assert_eq!(places(b).get(&e(8)), Some(&Place::Withdrawn));
        assert!(!b.pending_bouts().contains(&key));
    }

    #[test]
    fn a_late_sibling_beats_a_withdrawn_bye_holder_with_the_kept_method() {
        let mut b = withdrawn_bye_holder();
        assert_eq!(b.add_entrant(e(3)), Ok(s(3, 2)));
        assert!(b.withdraw_methods.contains_key(&e(8)));
        b.place_entrant(s(3, 6), e(7)).unwrap();
        assert_eq!(outcome(&b, s(3, 7)), Outcome::Withdrawn);
        assert_eq!(outcome(&b, s(3, 6)), Outcome::Win);
        assert_eq!(holder(&b, s(2, 3)), Some(e(7)));
        assert_eq!(holder(&b, s(1, 1)), Some(e(7)));
        assert_won_by_kept_method(&b, pair(3, 3), Side::Red);
    }

    #[test]
    fn an_opponent_arriving_higher_up_the_bye_path_takes_the_withdrawal_there() {
        let mut b = withdrawn_bye_holder();
        b.place_entrant(s(3, 4), e(5)).unwrap();
        assert_eq!(holder(&b, s(2, 2)), Some(e(5)));
        assert_eq!(outcome(&b, s(2, 3)), Outcome::Withdrawn);
        assert_eq!(outcome(&b, s(3, 7)), Outcome::None);
        assert_eq!(holder(&b, s(1, 1)), Some(e(5)));
        assert_won_by_kept_method(&b, pair(2, 1), Side::Red);
    }

    #[test]
    fn an_edit_elsewhere_leaves_a_withdrawn_bye_holder_where_it_is() {
        let mut b = withdrawn_bye_holder();
        b.place_entrant(s(3, 2), e(3)).unwrap();
        assert_eq!(outcome(&b, s(1, 1)), Outcome::Withdrawn);
        assert_eq!(outcome(&b, s(3, 7)), Outcome::None);
        assert!(b.withdraw_methods.contains_key(&e(8)));
    }

    #[test]
    fn swap_refuses_an_entrant_with_a_withdrawn_copy() {
        let b = withdrawn_bye_holder();
        for force in [false, true] {
            for (x, y) in [
                (s(3, 7), s(3, 2)),
                (s(3, 2), s(3, 7)),
                (s(3, 7), s(3, 6)),
                (s(3, 7), s(3, 0)),
            ] {
                let mut swapped = b.clone();
                assert_eq!(swapped.swap(x, y, force), Err(BracketError::BoutsPlayed));
                assert_eq!(swapped, b);
            }
        }
    }

    #[test]
    fn swap_refuses_a_loser_withdrawn_from_the_third_place_bout() {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        b.decide(pair(2, 0), Side::Red, WinMethod::FirstTechnique)
            .unwrap();
        b.withdraw_entrant(e(2), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(
            b.third_place.as_ref().unwrap()[0].outcome,
            Outcome::Withdrawn
        );
        let before = b.clone();
        assert_eq!(
            b.swap(s(2, 1), s(2, 2), true),
            Err(BracketError::BoutsPlayed)
        );
        assert_eq!(b, before);
    }

    #[test]
    fn swap_still_moves_entrants_with_no_withdrawn_copy() {
        let mut b = withdrawn_bye_holder();
        b.swap(s(3, 0), s(3, 2), false).unwrap();
        assert_eq!(holder(&b, s(3, 2)), Some(e(1)));
        assert_eq!(outcome(&b, s(1, 1)), Outcome::Withdrawn);
    }

    #[test]
    fn a_withdrawn_slot_overwritten_by_a_winner_leaves_no_stale_method() {
        let mut b = filled(2, 2);
        b.place_entrant(s(2, 3), e(4)).unwrap();
        b.withdraw_entrant(e(4), WinMethod::OpponentRemovedAtWeighIn)
            .unwrap();
        assert_eq!(outcome(&b, s(1, 1)), Outcome::Withdrawn);
        // A live pair under the withdrawn copy, which no edit leaves since ruling P38.
        b.set_slot(
            s(2, 2),
            Slot {
                entrant: Some(e(3)),
                outcome: Outcome::None,
            },
        );
        b.sync_bouts();
        b.decide(pair(2, 1), Side::Red, WinMethod::JudgesVotes)
            .unwrap();
        assert_eq!(holder(&b, s(1, 1)), Some(e(3)));
        assert!(b.withdraw_methods.is_empty());
    }
}
