//! Single-elimination bracket: the tree, derived walkovers and structural edits.
//!
//! `slots[round][position]`: round 0 is the champion slot, round `r` has `2^r` slots and `depth`
//! is the last round: the entry round, unless a late entrant made a preliminary bout in it. Walkover
//! copies are derived from the tree (ruling P8), never edited.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{DivisionEntryId, DivisionState, Side};

pub mod draw;
pub mod festival;
pub(crate) mod hierarchy;
pub mod places;
pub mod result;
pub mod separation;
pub mod team_match;
pub mod tul_meeting;

pub use draw::{
    draw, legacy_layout, pair_order, seed_order, DrawEntrant, DrawReport, DrawRuleNote,
};
pub use festival::{
    draw_festival, festival_part_sizes, FestivalLayout, FestivalMedal, FestivalPart,
};
pub use places::{places, Medal, Place};
pub use result::{
    Attempt, AttemptOutcome, AttemptScores, Bout, RevertCause, RevertedResult, SparringScores,
    WinMethod,
};
pub use separation::{min_possible_conflicts, round_one_conflicts, separation_key};
pub use team_match::{
    ForfeitReason, TeamBout, TeamBoutResult, TeamExtraBout, TeamExtraResult, TeamMatch,
    TeamMatchStatus, TeamScore, TEAM_FORFEIT_VOTES, TEAM_REGULAR_BOUTS,
};
pub use tul_meeting::{
    traditional_time_ok, tul_votes, JudgeTulScore, PlannedTul, TulCountChange, TulCountScope,
    TulMeetingStatus, TulPass, TulPassKind, TRADITIONAL_MAX_SECONDS, TRADITIONAL_MIN_SECONDS,
};

/// Past this depth a bracket holds millions of slots; `add_entrant` does not grow beyond it and the
/// store refuses it.
pub const MAX_BRACKET_DEPTH: u8 = 20;

/// Round 0 = champion slot; round `r` has `2^r` slots; the parent of `(r, p)` is `(r-1, p/2)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SlotRef {
    pub round: u8,
    pub position: u32,
}

impl SlotRef {
    /// Even position = red, the top of the pair; odd = blue.
    pub fn side(self) -> Side {
        if self.position.is_multiple_of(2) {
            Side::Red
        } else {
            Side::Blue
        }
    }

    fn parent(self) -> Option<SlotRef> {
        let round = self.round.checked_sub(1)?;
        Some(SlotRef {
            round,
            position: self.position / 2,
        })
    }

    fn sibling(self) -> SlotRef {
        SlotRef {
            round: self.round,
            position: self.position ^ 1,
        }
    }

    fn children(self) -> [SlotRef; 2] {
        let position = self.position * 2;
        let round = self.round + 1;
        [
            SlotRef { round, position },
            SlotRef {
                round,
                position: position + 1,
            },
        ]
    }
}

/// Main: red = `(round, 2·pair)`, blue = `(round, 2·pair+1)`, winner → `(round-1, pair)`. Red is
/// the top entrant of the pair. `ThirdPlace`: red = the loser of semifinal pair 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BoutKey {
    Main { round: u8, pair: u32 },
    ThirdPlace,
}

impl BoutKey {
    /// Red and blue slots of a main-bracket pair; `None` for `ThirdPlace`, which has its own slots,
    /// and for a pair too large to have slots: so `None` does not by itself mean `ThirdPlace`.
    fn sides(self) -> Option<[SlotRef; 2]> {
        match self {
            BoutKey::Main { round, pair } => {
                let red = pair.checked_mul(2)?;
                let blue = red.checked_add(1)?;
                Some([
                    SlotRef {
                        round,
                        position: red,
                    },
                    SlotRef {
                        round,
                        position: blue,
                    },
                ])
            }
            BoutKey::ThirdPlace => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Outcome {
    None,
    Win,
    Loss,
    /// Advanced without a bout.
    Walkover,
    /// Removed from this bracket (Task 17): the opponent wins when known.
    Withdrawn,
    /// Nobody will occupy this slot: no feeder can send anyone (Tasks 17, 18).
    Vacant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub entrant: Option<DivisionEntryId>,
    pub outcome: Outcome,
}

impl Slot {
    const EMPTY: Slot = Slot {
        entrant: None,
        outcome: Outcome::None,
    };
}

/// The round of a bout for the scoreboard; the UI renders the label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoundStage {
    Final,
    Semifinal,
    Quarterfinal,
    /// Round `r >= 4`: `2^(r-1)`, so round 4 is 1/8 of the final.
    Fraction {
        denominator: u32,
    },
    ThirdPlace,
}

/// A bout's place among the real bouts of its round. Structural: results do not change it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoutPosition {
    pub stage: RoundStage,
    /// 1-based.
    pub index: u32,
    pub count: u32,
}

/// Medallist of the last such event, set by the secretary (T24); used by `draw()` in Task 9.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ManualSeed {
    Top,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bracket {
    /// Last round index; size = `2^depth`; depth 0 = one slot. A late entrant can add a round.
    pub depth: u8,
    pub slots: Vec<Vec<Slot>>,
    /// `Some` when the third-place bout is enabled.
    pub third_place: Option<[Slot; 2]>,
    /// Pairs that are or were complete (ruling P9).
    #[serde(with = "bouts_as_pairs")]
    pub bouts: BTreeMap<BoutKey, Bout>,
    /// The journal of tul count changes.
    pub tul_changes: Vec<TulCountChange>,
    /// `None` for a standard bracket.
    pub festival: Option<FestivalLayout>,
    /// How the opponent of a `Withdrawn` slot wins once it is known (ruling P13); used up when the
    /// bout decides itself.
    pub withdraw_methods: BTreeMap<DivisionEntryId, WinMethod>,
}

/// A `BTreeMap` with enum keys fails in serde_json, so `bouts` is a sequence of pairs (ruling P10).
mod bouts_as_pairs {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serializer};

    use super::{Bout, BoutKey};

    pub fn serialize<S: Serializer>(
        bouts: &BTreeMap<BoutKey, Bout>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(bouts.iter())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<BoutKey, Bout>, D::Error> {
        let pairs = Vec::<(BoutKey, Bout)>::deserialize(deserializer)?;
        Ok(pairs.into_iter().collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum BracketError {
    #[error("slot out of range")]
    NoSuchSlot(SlotRef),
    #[error("slot already occupied")]
    Occupied(SlotRef),
    #[error("no entrant is free to meet a late entrant without changing played bouts")]
    NoLateEntryPoint,
    #[error("entrant not in bracket")]
    UnknownEntrant(DivisionEntryId),
    #[error("bouts have been played; pass force to override")]
    BoutsPlayed,
    #[error("the next bout of this slot is already played")]
    LaterBoutPlayed,
    #[error("bout is already decided with a different result")]
    AlreadyDecided(BoutKey),
    #[error("both entrants are not yet known")]
    BoutNotReady(BoutKey),
    #[error("no such bout")]
    NoSuchBout(BoutKey),
    #[error("select two different pairs in the same round")]
    IncompatiblePairs,
    #[error("bout is not decided")]
    BoutNotDecided(BoutKey),
    #[error("bracket has no semifinals")]
    NoSemifinals,
    #[error("bracket is empty")]
    Empty,
    #[error("two entrants carry the same manual seed")]
    DuplicateManualSeed(ManualSeed),
    #[error("the declared result contradicts the judges' votes")]
    OutcomeContradictsVotes(BoutKey),
    #[error("expected {expected} judges, got {got}")]
    WrongJudgeCount { expected: u8, got: u8 },
    #[error("all regular tuls are performed; a tie-break tul is required")]
    TieBreakRequired(BoutKey),
    #[error("a tie-break tul is only for a tied meeting")]
    TieBreakNotDue(BoutKey),
    #[error("team match has not been started")]
    TeamMatchNotStarted(BoutKey),
    #[error("{absent} absent members: a team fields at least three")]
    TooManyAbsent { absent: u8 },
    #[error("extra bout only after a tied match score")]
    ExtraBoutNotDue(BoutKey),
    #[error("a repeated extra bout keeps the same fighters")]
    ExtraFightersChanged(BoutKey),
    #[error("this disqualification scope needs the bout it came from")]
    MissingOrigin,
    #[error("no such round")]
    NoSuchRound(u8),
    #[error("bout has already started")]
    BoutAlreadyStarted(BoutKey),
    #[error("a tul pass goes through the tul meeting")]
    TulPassNeedsMeeting(BoutKey),
}

/// A current result, whole or in part; what a revert moves into `Bout::reverted`.
fn has_result(bout: &Bout) -> bool {
    !bout.attempts.is_empty() || bout.team.is_some() || bout.winner.is_some()
}

/// A bout with anything recorded on it; such a bout pins its subtree and keeps its entry.
fn is_played(bout: &Bout) -> bool {
    has_result(bout) || !bout.reverted.is_empty()
}

impl Bracket {
    pub fn empty(depth: u8) -> Bracket {
        Bracket {
            depth,
            slots: (0..=depth)
                .map(|round| vec![Slot::EMPTY; 1usize << round])
                .collect(),
            third_place: None,
            bouts: BTreeMap::new(),
            tul_changes: Vec::new(),
            festival: None,
            withdraw_methods: BTreeMap::new(),
        }
    }

    /// Smallest depth with `2^depth >= n`; `n = 0` gives 0.
    pub fn size_for(n: usize) -> u8 {
        n.max(1).next_power_of_two().trailing_zeros() as u8
    }

    pub fn slot(&self, r: SlotRef) -> Result<&Slot, BracketError> {
        self.slots
            .get(usize::from(r.round))
            .and_then(|round| round.get(r.position as usize))
            .ok_or(BracketError::NoSuchSlot(r))
    }

    pub fn entrants(&self) -> BTreeSet<DivisionEntryId> {
        self.slots
            .iter()
            .flatten()
            .filter_map(|slot| slot.entrant)
            .collect()
    }

    /// Entry round only. Re-derives walkovers (ruling P8).
    pub fn place_entrant(&mut self, r: SlotRef, e: DivisionEntryId) -> Result<(), BracketError> {
        let slot = self.slot(r)?;
        if r.round != self.depth {
            return Err(BracketError::NoSuchSlot(r));
        }
        if slot.entrant.is_some() {
            return Err(BracketError::Occupied(r));
        }
        self.place_in_empty_slot(r, e)
    }

    /// `r` holds nobody; refused if `e` is in the bracket already or nothing can pass above `r`.
    fn place_in_empty_slot(&mut self, r: SlotRef, e: DivisionEntryId) -> Result<(), BracketError> {
        if let Some(held) = self.start_slot_of(e) {
            return Err(BracketError::Occupied(held));
        }
        if let Some(above) = self.closed_above(r) {
            return Err(BracketError::Occupied(above));
        }
        self.commit_edit(|next| {
            next.set_slot(
                r,
                Slot {
                    entrant: Some(e),
                    outcome: Outcome::None,
                },
            );
        })
    }

    /// Any round, for building the legacy layout: never creates walkovers (ruling P8). The slot must
    /// be empty with no entrant placed above or below it. `BoutsPlayed` on a bracket with a played
    /// bout or a `Withdrawn` slot, which only `commit_edit` keeps right, and on any festival
    /// bracket, whose parts it would skip (ruling P51).
    pub fn place_entrant_at(&mut self, r: SlotRef, e: DivisionEntryId) -> Result<(), BracketError> {
        let withdrawn = self
            .slots
            .iter()
            .flatten()
            .chain(self.third_place.iter().flatten())
            .any(|slot| slot.outcome == Outcome::Withdrawn);
        if withdrawn || self.festival.is_some() || self.has_played_bouts() {
            return Err(BracketError::BoutsPlayed);
        }
        if self.slot(r)?.entrant.is_some() {
            return Err(BracketError::Occupied(r));
        }
        if let Some(held) = self.start_slot_of(e) {
            return Err(BracketError::Occupied(held));
        }
        if let Some(blocking) = self
            .closed_above(r)
            .or_else(|| self.entrant_placed_below(r))
        {
            return Err(BracketError::Occupied(blocking));
        }
        self.set_slot(
            r,
            Slot {
                entrant: Some(e),
                outcome: Outcome::None,
            },
        );
        self.sync_bouts();
        Ok(())
    }

    /// Adds an entrant at any moment and returns the new entrant's slot. No existing `BoutKey`, slot
    /// or result changes. It takes the first site that works, in this order:
    ///
    /// 1. A free entry slot, lowest position, retracting a sibling's walkover. A slot under a
    ///    `Vacant` or under an entrant placed higher is not free, and one a played bout refuses is
    ///    passed over.
    /// 2. Pushing down an entrant who has played nothing, smallest round first, so whoever has the
    ///    most byes plays first, then lowest position. That entrant moves to `(r+1, 2p)` and the new
    ///    one to `(r+1, 2p+1)`: a new preliminary bout whose winner goes to `(r, p)`. Past the last
    ///    round the bracket grows by one, up to `MAX_BRACKET_DEPTH`.
    /// 3. `NoLateEntryPoint`, the bracket unchanged: nobody is free to meet the new entrant.
    ///
    /// A festival bracket has its own order of seats: see `add_festival_entrant`.
    pub fn add_entrant(&mut self, e: DivisionEntryId) -> Result<SlotRef, BracketError> {
        if let Some(held) = self.start_slot_of(e) {
            return Err(BracketError::Occupied(held));
        }
        if self.festival.is_some() {
            return self.add_festival_entrant(e);
        }
        match self.take_first_seat(self.free_slots_in_round(self.depth), e)? {
            Some(seat) => Ok(seat),
            None => self.push_down_at_first_of(self.push_down_sites(), e),
        }
    }

    /// The first of `seats` that takes the entrant; a seat a played bout refuses is passed over.
    fn take_first_seat(
        &mut self,
        seats: Vec<SlotRef>,
        e: DivisionEntryId,
    ) -> Result<Option<SlotRef>, BracketError> {
        for seat in seats {
            match self.place_in_empty_slot(seat, e) {
                Ok(()) => return Ok(Some(seat)),
                Err(BracketError::LaterBoutPlayed) => {}
                Err(refused) => return Err(refused),
            }
        }
        Ok(None)
    }

    /// Top to bottom: empty slots of the round with nothing live below them and nothing closed
    /// above them.
    fn free_slots_in_round(&self, round: u8) -> Vec<SlotRef> {
        let count = self.slots.get(usize::from(round)).map_or(0, Vec::len);
        (0..count as u32)
            .map(|position| SlotRef { round, position })
            .filter(|&r| {
                self.slot(r)
                    .is_ok_and(|s| s.entrant.is_none() && s.outcome != Outcome::Vacant)
                    && !self.subtree_live(r)
                    && self.closed_above(r).is_none()
            })
            .collect()
    }

    /// Everyone who can be pushed down, smallest round first, then lowest position.
    pub(super) fn push_down_sites(&self) -> Vec<SlotRef> {
        self.all_slots()
            .filter(|&r| self.can_be_pushed_down(r))
            .collect()
    }

    /// Step 2 of `add_entrant`. A site a played bout refuses is passed over.
    pub(super) fn push_down_at_first_of(
        &mut self,
        sites: Vec<SlotRef>,
        e: DivisionEntryId,
    ) -> Result<SlotRef, BracketError> {
        for site in sites {
            let held = self.slot(site)?.clone();
            let [stays, joins] = site.children();
            let edit = self.commit_edit(|next| {
                if stays.round > next.depth {
                    next.add_round();
                }
                next.set_slot(site, Slot::EMPTY);
                next.set_slot(stays, held);
                next.set_slot(
                    joins,
                    Slot {
                        entrant: Some(e),
                        outcome: Outcome::None,
                    },
                );
            });
            match edit {
                Ok(()) => return Ok(joins),
                Err(BracketError::LaterBoutPlayed) => {}
                Err(refused) => return Err(refused),
            }
        }
        Err(BracketError::NoLateEntryPoint)
    }

    /// `r` is the starting slot of an entrant who has played nothing, with room below, and neither
    /// it nor any walkover copy of it waits on a `Withdrawn` neighbour, whose settlement is pending.
    /// A `Vacant` neighbour holds nothing up: nobody is coming from there (ruling P57). A result on
    /// its current bout is left to `commit_edit`, which refuses to touch the subtree of a played
    /// bout.
    fn can_be_pushed_down(&self, r: SlotRef) -> bool {
        let Ok(&Slot {
            entrant: Some(e),
            outcome: Outcome::None,
        }) = self.slot(r)
        else {
            return false;
        };
        let room_below = r.children().iter().all(|&c| {
            self.slot(c)
                .map_or(r.round < MAX_BRACKET_DEPTH, |s| *s == Slot::EMPTY)
        });
        let neighbour_gone = |at: SlotRef| {
            self.slot(at.sibling())
                .is_ok_and(|s| s.outcome == Outcome::Withdrawn)
        };
        let waits_on_a_neighbour = std::iter::successors(Some(r), |at| at.parent())
            .take_while(|&at| self.holds(at, e))
            .any(neighbour_gone);
        !self.is_copy(r) && room_below && !waits_on_a_neighbour && !self.has_withdrawn_copy(e)
    }

    /// One more round of empty slots below the last.
    fn add_round(&mut self) {
        self.depth += 1;
        self.slots.push(vec![Slot::EMPTY; 1usize << self.depth]);
    }

    /// `BoutsPlayed` unless `force`; with `force` only if the entrant has no `Win`/`Loss`.
    pub fn remove_entrant(&mut self, e: DivisionEntryId, force: bool) -> Result<(), BracketError> {
        let held: Vec<SlotRef> = self.all_slots().filter(|&r| self.holds(r, e)).collect();
        if held.is_empty() {
            return Err(BracketError::UnknownEntrant(e));
        }
        if !force && self.has_played_bouts() {
            return Err(BracketError::BoutsPlayed);
        }
        let decided = held.iter().any(|&r| {
            self.slot(r)
                .is_ok_and(|s| matches!(s.outcome, Outcome::Win | Outcome::Loss))
        });
        if decided {
            return Err(BracketError::BoutsPlayed);
        }
        self.commit_edit(|next| {
            for r in held {
                next.set_slot(r, Slot::EMPTY);
            }
            next.withdraw_methods.remove(&e);
        })
    }

    /// `BoutsPlayed` unless `force`; with `force` both slots must have `Outcome::None` and not be
    /// in a decided bout. An entrant with a `Withdrawn` copy gives `BoutsPlayed` either way (ruling
    /// P40). Only starting positions move: an entrant's own slot, or an empty entry slot. Copies
    /// and empty higher slots are derived, so they give `NoSuchSlot`.
    pub fn swap(&mut self, a: SlotRef, b: SlotRef, force: bool) -> Result<(), BracketError> {
        self.swap_slots(&[(a, b)], force)
    }

    /// Whether both corners of a main bout can still move without rewriting either feeder.
    pub fn can_swap_pair(&self, key: BoutKey) -> bool {
        self.swappable_pair_slots(key).is_ok()
    }

    /// Reverses the corners of an untouched full pair. Walkovers can be rebuilt from the start
    /// slots. A feeder with any recorded fight remains fixed.
    pub fn swap_colors(&mut self, key: BoutKey, force: bool) -> Result<(), BracketError> {
        let [red, blue] = self.swappable_pair_slots(key)?;
        self.swap(red, blue, force)
    }

    /// Exchanges the red and blue entrants with their matching corners in another pair.
    pub fn swap_pairs(
        &mut self,
        first: BoutKey,
        second: BoutKey,
        force: bool,
    ) -> Result<(), BracketError> {
        if first == second
            || !matches!((first, second), (BoutKey::Main { round: a, .. }, BoutKey::Main { round: b, .. }) if a == b)
        {
            return Err(BracketError::IncompatiblePairs);
        }
        let [first_red, first_blue] = self.swappable_pair_slots(first)?;
        let [second_red, second_blue] = self.swappable_pair_slots(second)?;
        self.swap_slots(&[(first_red, second_red), (first_blue, second_blue)], force)
    }

    fn swappable_pair_slots(&self, key: BoutKey) -> Result<[SlotRef; 2], BracketError> {
        let [red, blue] = key.sides().ok_or(BracketError::NoSuchBout(key))?;
        if is_played(self.bout_to_play(key)?) {
            return Err(BracketError::BoutsPlayed);
        }
        let start = |side| {
            let entrant = self
                .slot(side)?
                .entrant
                .ok_or(BracketError::BoutNotReady(key))?;
            let slot = self
                .start_slot_of(entrant)
                .ok_or(BracketError::UnknownEntrant(entrant))?;
            self.check_swappable(slot, true)?;
            Ok(slot)
        };
        Ok([start(red)?, start(blue)?])
    }

    fn swap_slots(
        &mut self,
        pairs: &[(SlotRef, SlotRef)],
        force: bool,
    ) -> Result<(), BracketError> {
        let moves = pairs
            .iter()
            .map(|&(a, b)| Ok((a, b, self.slot(a)?.clone(), self.slot(b)?.clone())))
            .collect::<Result<Vec<_>, BracketError>>()?;
        if !force && self.has_played_bouts() {
            return Err(BracketError::BoutsPlayed);
        }
        for &(a, b, _, _) in &moves {
            self.check_swappable(a, force)?;
            self.check_swappable(b, force)?;
        }
        self.commit_edit(|next| {
            for (a, b, slot_a, slot_b) in moves {
                next.set_slot(a, slot_b);
                next.set_slot(b, slot_a);
            }
        })
    }

    pub fn has_played_bouts(&self) -> bool {
        self.bouts.values().any(is_played)
    }

    pub fn state(&self) -> DivisionState {
        if self.entrants().is_empty() {
            return DivisionState::Draft;
        }
        let champion_settled = self
            .slots
            .first()
            .and_then(|round| round.first())
            .is_some_and(|s| s.entrant.is_some() || s.outcome == Outcome::Vacant);
        if champion_settled && self.pending_bouts().is_empty() {
            DivisionState::Finished
        } else if self.has_played_bouts() {
            DivisionState::Running
        } else {
            DivisionState::Drawn
        }
    }

    /// Both slots filled, no decided winner, no `Withdrawn` slot; deepest round first, pair
    /// ascending, `ThirdPlace` last.
    pub fn pending_bouts(&self) -> Vec<BoutKey> {
        self.main_pairs()
            .chain(std::iter::once(BoutKey::ThirdPlace))
            .filter(|&key| {
                let undecided = self.bouts.get(&key).is_none_or(|b| b.winner.is_none());
                let ready = self.pair_slots(key).is_some_and(|sides| {
                    sides
                        .iter()
                        .all(|s| s.entrant.is_some() && s.outcome != Outcome::Withdrawn)
                });
                undecided && ready
            })
            .collect()
    }

    /// The meetings scheduled by the draw, including pairs whose entrants are yet to be decided
    /// and excluding walkovers into an empty subtree.
    pub fn scheduled_bouts(&self) -> Vec<BoutKey> {
        let mut real = self.real_pairs();
        if self.has_third_place_bout(&real) {
            real.push(BoutKey::ThirdPlace);
        }
        real
    }

    fn has_third_place_bout(&self, real: &[BoutKey]) -> bool {
        self.third_place.is_some()
            && real
                .iter()
                .filter(|key| matches!(key, BoutKey::Main { round: 2, .. }))
                .count()
                == 2
            && !self.semifinal_side_withdrawn()
    }

    /// Manual toggle per division, off by default [З]. A played third-place bout cannot be turned
    /// off, decided or not: its record would be lost; nor one with a withdrawn side, whose
    /// withdrawal would be. A festival bracket whose round 2 are part finals has no semifinals to
    /// take the bout from, and neither has one with no real bout in round 2: a single part of two.
    pub fn set_third_place_match(&mut self, on: bool) -> Result<(), BracketError> {
        let part_finals_in_round_two = self.festival.as_ref().is_some_and(|f| f.main_round == 1);
        if self.depth < 2 || part_finals_in_round_two {
            return Err(BracketError::NoSemifinals);
        }
        let round_two_is_real = || {
            self.real_pairs()
                .iter()
                .any(|key| matches!(key, BoutKey::Main { round: 2, .. }))
        };
        if on && self.festival.is_some() && !round_two_is_real() {
            return Err(BracketError::NoSemifinals);
        }
        if on {
            if self.third_place.is_none() {
                self.third_place = Some([self.semifinal_loser(0), self.semifinal_loser(1)]);
            }
        } else {
            if self.bouts.get(&BoutKey::ThirdPlace).is_some_and(is_played)
                || self.third_place_has_withdrawn_side()
            {
                return Err(BracketError::AlreadyDecided(BoutKey::ThirdPlace));
            }
            self.third_place = None;
        }
        self.sync_bouts();
        Ok(())
    }

    /// Numbers every bout from the canonical order (ruling P9). A no-op once any bout is played:
    /// from then on numbers never change (ruling P22).
    pub fn renumber_bouts(&mut self) {
        if self.has_played_bouts() {
            return;
        }
        for (key, number) in self.canonical_numbers() {
            if let Some(bout) = self.bouts.get_mut(&key) {
                bout.number = number;
            }
        }
    }

    /// Counts with the predicate of the canonical numbering (ruling P9). `NoSuchBout` out of range,
    /// for a walkover pair, and for `ThirdPlace` unless it is enabled over two real semifinals with
    /// no `Withdrawn` side: such a semifinal gives no loser (ruling P15). A bout of a festival part
    /// is positioned inside its part: its stage counts from the part's top.
    pub fn bout_position(&self, key: BoutKey) -> Result<BoutPosition, BracketError> {
        let real = self.real_pairs();
        let in_round = |wanted: u8| {
            real.iter()
                .filter(move |k| matches!(k, BoutKey::Main { round, .. } if *round == wanted))
        };
        let part = self.bout_part(key);
        let in_its_group =
            |wanted: u8| in_round(wanted).filter(move |&&k| self.bout_part(k) == part);
        let round = match key {
            BoutKey::Main { round, .. } => round,
            BoutKey::ThirdPlace if self.has_third_place_bout(&real) => {
                return Ok(BoutPosition {
                    stage: RoundStage::ThirdPlace,
                    index: 1,
                    count: 1,
                });
            }
            BoutKey::ThirdPlace => return Err(BracketError::NoSuchBout(key)),
        };
        let index = in_its_group(round)
            .position(|&k| k == key)
            .ok_or(BracketError::NoSuchBout(key))?;
        let main_round = self.festival.as_ref().map_or(0, |f| f.main_round);
        let rounds_from_top = if part.is_some() {
            round - main_round
        } else {
            round
        };
        let stage = match rounds_from_top {
            1 => RoundStage::Final,
            2 => RoundStage::Semifinal,
            3 => RoundStage::Quarterfinal,
            r => RoundStage::Fraction {
                denominator: 1 << (r - 1),
            },
        };
        Ok(BoutPosition {
            stage,
            index: index as u32 + 1,
            count: in_its_group(round).count() as u32,
        })
    }

    /// Runs one structural edit atomically: walkovers are re-derived and bouts synced on a copy,
    /// which replaces `self` only if every played bout still has the subtree it was played on.
    fn commit_edit(&mut self, edit: impl FnOnce(&mut Bracket)) -> Result<(), BracketError> {
        let mut next = self.clone();
        edit(&mut next);
        next.claim_festival_roots();
        next.move_withdrawals_down();
        next.derive_walkovers();
        if !self.played_subtrees_unchanged(&next) {
            return Err(BracketError::LaterBoutPlayed);
        }
        next.sync_bouts();
        next.settle_withdrawals();
        *self = next;
        Ok(())
    }

    /// A withdrawn entrant whose walkover path now has an opponent beside it stops being a copy
    /// higher up: the withdrawal goes down to the slot that meets the opponent, so the bout decides
    /// itself with the kept method (ruling P38).
    fn move_withdrawals_down(&mut self) {
        let withdrawn: Vec<SlotRef> = self
            .all_slots()
            .filter(|&r| self.slot(r).is_ok_and(|s| s.outcome == Outcome::Withdrawn))
            .collect();
        for top in withdrawn {
            let Some(target) = self.withdrawal_meeting_an_opponent(top) else {
                continue;
            };
            let above = std::iter::successors(target.parent(), |r| r.parent());
            for r in above
                .take_while(|r| r.round >= top.round)
                .collect::<Vec<_>>()
            {
                self.set_slot(r, Slot::EMPTY);
            }
            if let Ok(&Slot { entrant, .. }) = self.slot(target) {
                let outcome = Outcome::Withdrawn;
                self.set_slot(target, Slot { entrant, outcome });
            }
        }
    }

    /// Walks down the walkover path below a `Withdrawn` copy to the first slot with a live sibling.
    /// A slot its holder won a bout from stops the walk: that result stands.
    fn withdrawal_meeting_an_opponent(&self, top: SlotRef) -> Option<SlotRef> {
        let e = self.slot(top).ok()?.entrant?;
        let below = |r: SlotRef| {
            r.children().into_iter().find(|&c| {
                self.holds(c, e)
                    && self
                        .slot(c)
                        .is_ok_and(|s| matches!(s.outcome, Outcome::None | Outcome::Walkover))
            })
        };
        std::iter::successors(below(top), |&r| below(r)).find(|&r| self.subtree_live(r.sibling()))
    }

    fn played_subtrees_unchanged(&self, next: &Bracket) -> bool {
        self.bouts
            .iter()
            .filter(|(_, bout)| is_played(bout))
            .all(|(key, _)| match key {
                BoutKey::ThirdPlace => self.third_place == next.third_place,
                BoutKey::Main { .. } => key
                    .sides()
                    .iter()
                    .flatten()
                    .all(|&r| self.subtree_equal(next, r)),
            })
    }

    fn subtree_equal(&self, other: &Bracket, r: SlotRef) -> bool {
        match (self.slot(r), other.slot(r)) {
            (Ok(mine), Ok(theirs)) => {
                mine == theirs && r.children().iter().all(|&c| self.subtree_equal(other, c))
            }
            _ => true,
        }
    }

    /// Discards every walkover copy and derives them anew, bottom-up (ruling P8). Copies that have
    /// since played keep their `Win`/`Loss`; `commit_edit` refuses edits that would undermine them.
    fn derive_walkovers(&mut self) {
        for slot in self.slots.iter_mut().flatten() {
            if slot.outcome == Outcome::Walkover {
                *slot = Slot::EMPTY;
            }
        }
        for round in (1..=self.depth).rev() {
            let count = self.slots.get(usize::from(round)).map_or(0, Vec::len);
            for position in 0..count as u32 {
                let r = SlotRef { round, position };
                if let (Some(entrant), Some(parent)) = (self.walkover_from(r), r.parent()) {
                    self.set_slot(
                        parent,
                        Slot {
                            entrant: Some(entrant),
                            outcome: Outcome::Walkover,
                        },
                    );
                }
            }
        }
    }

    /// The entrant that advances from `r` without a bout, if any.
    fn walkover_from(&self, r: SlotRef) -> Option<DivisionEntryId> {
        let slot = self.slot(r).ok()?;
        let parent = self.slot(r.parent()?).ok()?;
        let parent_free = parent.entrant.is_none() && parent.outcome != Outcome::Vacant;
        let can_advance = matches!(slot.outcome, Outcome::None | Outcome::Walkover);
        if parent_free && can_advance && !self.subtree_live(r.sibling()) {
            slot.entrant
        } else {
            None
        }
    }

    /// Holds an entrant or a pending feeder. A `Vacant` slot closes its whole subtree.
    fn subtree_live(&self, r: SlotRef) -> bool {
        self.slot(r).is_ok_and(|slot| {
            slot.outcome != Outcome::Vacant
                && (slot.entrant.is_some() || r.children().iter().any(|&c| self.subtree_live(c)))
        })
    }

    /// Drops unplayed bouts whose pair came apart, which frees their numbers, then creates a `Bout`
    /// for each newly complete pair, and renumbers while nothing is played.
    fn sync_bouts(&mut self) {
        let stale: Vec<BoutKey> = self
            .bouts
            .iter()
            .filter(|(key, bout)| !is_played(bout) && !self.pair_complete(**key))
            .map(|(key, _)| *key)
            .collect();
        for key in stale {
            self.bouts.remove(&key);
        }
        for (key, canonical) in self.canonical_numbers() {
            if self.pair_complete(key) && !self.bouts.contains_key(&key) {
                let number = self.free_number(canonical);
                self.bouts.insert(
                    key,
                    Bout {
                        key,
                        number,
                        attempts: Vec::new(),
                        team: None,
                        winner: None,
                        reverted: Vec::new(),
                        tuls_required: None,
                        planned_tuls: Vec::new(),
                    },
                );
            }
        }
        self.renumber_bouts();
    }

    /// The canonical number if no bout has it, otherwise one past the highest (ruling P22).
    fn free_number(&self, canonical: u32) -> u32 {
        let numbers = || self.bouts.values().map(|bout| bout.number);
        if numbers().any(|number| number == canonical) {
            numbers().max().map_or(canonical, |highest| highest + 1)
        } else {
            canonical
        }
    }

    /// Every real pair with its canonical number (ruling P9), then `ThirdPlace` last.
    fn canonical_numbers(&self) -> Vec<(BoutKey, u32)> {
        let real = self.real_pairs();
        let third_place = real.len() as u32 + 1;
        real.into_iter()
            .zip(1..)
            .chain(std::iter::once((BoutKey::ThirdPlace, third_place)))
            .collect()
    }

    /// Count levels with real meetings across the entire draw, including festival parts.
    /// Byes and empty legacy entry levels do not consume a round.
    pub(crate) fn has_earlier_rounds(&self, round: u8, count: u8) -> bool {
        (1..=self.depth)
            .rev()
            .take_while(|&r| r > round)
            .filter(|&r| self.round_pairs(r).any(|key| self.is_real_pair(key)))
            .take(usize::from(count))
            .count()
            == usize::from(count)
    }

    fn is_real_pair(&self, key: BoutKey) -> bool {
        key.sides()
            .is_some_and(|sides| sides.iter().all(|&r| self.subtree_live(r)))
    }

    /// Canonical order of ruling P9: pairs both of whose subtrees hold an entrant.
    fn real_pairs(&self) -> Vec<BoutKey> {
        self.main_pairs()
            .filter(|&key| self.is_real_pair(key))
            .collect()
    }

    /// Every main pair, deepest round first, pair ascending.
    fn main_pairs(&self) -> impl Iterator<Item = BoutKey> + '_ {
        (1..=self.depth)
            .rev()
            .flat_map(move |round| self.round_pairs(round))
    }

    fn round_pairs(&self, round: u8) -> impl Iterator<Item = BoutKey> {
        let slots = self.slots.get(usize::from(round)).map_or(0, Vec::len);
        (0..slots as u32 / 2).map(move |pair| BoutKey::Main { round, pair })
    }

    fn pair_slots(&self, key: BoutKey) -> Option<[&Slot; 2]> {
        match key {
            BoutKey::ThirdPlace => self.third_place.as_ref().map(|[red, blue]| [red, blue]),
            BoutKey::Main { .. } => {
                let [red, blue] = key.sides()?;
                Some([self.slot(red).ok()?, self.slot(blue).ok()?])
            }
        }
    }

    fn pair_complete(&self, key: BoutKey) -> bool {
        self.pair_slots(key)
            .is_some_and(|sides| sides.iter().all(|s| s.entrant.is_some()))
    }

    fn all_slots(&self) -> impl Iterator<Item = SlotRef> + '_ {
        self.slots.iter().enumerate().flat_map(|(round, slots)| {
            (0..slots.len()).map(move |position| SlotRef {
                round: round as u8,
                position: position as u32,
            })
        })
    }

    fn holds(&self, r: SlotRef, e: DivisionEntryId) -> bool {
        self.slot(r).is_ok_and(|s| s.entrant == Some(e))
    }

    /// The deepest slot holding `e` is its starting slot; the ones above are copies.
    fn start_slot_of(&self, e: DivisionEntryId) -> Option<SlotRef> {
        self.all_slots().filter(|&r| self.holds(r, e)).last()
    }

    /// Holds a copy of a feeder's entrant: by walkover or as a bout's winner.
    fn is_copy(&self, r: SlotRef) -> bool {
        self.slot(r).is_ok_and(|slot| {
            slot.entrant
                .is_some_and(|e| r.children().iter().any(|&c| self.holds(c, e)))
        })
    }

    /// Nearest slot above `r` that nothing can pass through: it holds an entrant placed there
    /// directly (legacy layout) or it is `Vacant`.
    fn closed_above(&self, r: SlotRef) -> Option<SlotRef> {
        std::iter::successors(r.parent(), |above| above.parent()).find(|&above| {
            self.slot(above).is_ok_and(|s| {
                s.outcome == Outcome::Vacant || (s.entrant.is_some() && !self.is_copy(above))
            })
        })
    }

    /// First slot below `r` holding an entrant.
    fn entrant_placed_below(&self, r: SlotRef) -> Option<SlotRef> {
        r.children().into_iter().find_map(|child| {
            let slot = self.slot(child).ok()?;
            if slot.entrant.is_some() {
                Some(child)
            } else {
                self.entrant_placed_below(child)
            }
        })
    }

    /// A withdrawn entrant stays where it withdrew: a swap would split it across branches (ruling
    /// P40).
    fn has_withdrawn_copy(&self, e: DivisionEntryId) -> bool {
        self.slots
            .iter()
            .flatten()
            .chain(self.third_place.iter().flatten())
            .any(|slot| slot.entrant == Some(e) && slot.outcome == Outcome::Withdrawn)
    }

    fn check_swappable(&self, r: SlotRef, force: bool) -> Result<(), BracketError> {
        let slot = self.slot(r)?;
        if slot.entrant.is_some_and(|e| self.has_withdrawn_copy(e)) {
            return Err(BracketError::BoutsPlayed);
        }
        let own_bout = BoutKey::Main {
            round: r.round,
            pair: r.position / 2,
        };
        let decided = self
            .bouts
            .get(&own_bout)
            .is_some_and(|b| b.winner.is_some());
        if force && (slot.outcome != Outcome::None || decided || self.is_copy(r)) {
            return Err(BracketError::BoutsPlayed);
        }
        let starting_position = match slot.entrant {
            Some(_) => !self.is_copy(r),
            None => {
                r.round == self.depth
                    && slot.outcome == Outcome::None
                    && self.closed_above(r).is_none()
            }
        };
        if starting_position {
            Ok(())
        } else {
            Err(BracketError::NoSuchSlot(r))
        }
    }

    /// Red slot of the third-place bout for pair 0, blue for pair 1; empty until that loser exists.
    fn semifinal_loser(&self, pair: u32) -> Slot {
        let entrant = self
            .semifinal_loser_slot(pair)
            .and_then(|r| self.slot(r).ok())
            .and_then(|s| s.entrant);
        Slot {
            entrant,
            outcome: Outcome::None,
        }
    }

    fn semifinal_loser_slot(&self, pair: u32) -> Option<SlotRef> {
        BoutKey::Main { round: 2, pair }
            .sides()
            .into_iter()
            .flatten()
            .find(|&r| self.slot(r).is_ok_and(|s| s.outcome == Outcome::Loss))
    }

    fn semifinal_side_withdrawn(&self) -> bool {
        self.slots
            .get(2)
            .is_some_and(|round| round.iter().any(|s| s.outcome == Outcome::Withdrawn))
    }

    fn third_place_has_withdrawn_side(&self) -> bool {
        self.third_place
            .iter()
            .flatten()
            .any(|s| s.outcome == Outcome::Withdrawn)
    }

    fn set_slot(&mut self, r: SlotRef, slot: Slot) {
        let target = self
            .slots
            .get_mut(usize::from(r.round))
            .and_then(|round| round.get_mut(r.position as usize));
        if let Some(target) = target {
            *target = slot;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::result::{Attempt, AttemptOutcome, AttemptScores, RevertCause, RevertedResult};
    use super::*;
    use crate::{DrawMode, ProtestId, VoteTally};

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

    fn winner_attempt(side: Side) -> Attempt {
        Attempt {
            seq: 1,
            scores: AttemptScores::None,
            outcome: AttemptOutcome::Winner {
                side,
                method: WinMethod::ManualEntry,
            },
            duration_seconds: None,
        }
    }

    /// Hand-made result, so structural rules are covered apart from `decide`.
    fn mark_decided(b: &mut Bracket, key: BoutKey, side: Side) {
        let [red, blue] = key.sides().unwrap();
        let (won, lost) = match side {
            Side::Red => (red, blue),
            Side::Blue => (blue, red),
        };
        let winner = holder(b, won);
        b.slots[won.round as usize][won.position as usize].outcome = Outcome::Win;
        b.slots[lost.round as usize][lost.position as usize].outcome = Outcome::Loss;
        let parent = won.parent().unwrap();
        b.slots[parent.round as usize][parent.position as usize] = Slot {
            entrant: winner,
            outcome: Outcome::None,
        };
        let bout = b.bouts.get_mut(&key).unwrap();
        bout.winner = Some(side);
        bout.attempts.push(winner_attempt(side));
        b.derive_walkovers();
        b.sync_bouts();
    }

    // --- Brief tests ---

    #[test]
    fn sizes() {
        assert_eq!(Bracket::size_for(0), 0);
        assert_eq!(Bracket::size_for(1), 0);
        assert_eq!(Bracket::size_for(2), 1);
        assert_eq!(Bracket::size_for(3), 2);
        assert_eq!(Bracket::size_for(4), 2);
        assert_eq!(Bracket::size_for(5), 3);
        assert_eq!(Bracket::size_for(17), 5);
        assert_eq!(Bracket::size_for(33), 6);
    }

    #[test]
    fn place_with_empty_sibling_is_a_walkover() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        assert_eq!(holder(&b, s(1, 0)), Some(e(1)));
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        assert_eq!(holder(&b, s(2, 0)), Some(e(1)));
        assert_eq!(outcome(&b, s(2, 0)), Outcome::None);
        assert!(b.pending_bouts().is_empty());
    }

    #[test]
    fn add_entrant_retracts_walkover() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        assert_eq!(b.add_entrant(e(2)), Ok(s(2, 1)));
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(outcome(&b, s(1, 0)), Outcome::None);
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(b.pending_bouts(), vec![pair(2, 0)]);
    }

    #[test]
    fn add_entrant_refused_when_next_bout_played() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        b.place_entrant(s(2, 2), e(3)).unwrap();
        b.place_entrant(s(2, 3), e(4)).unwrap();
        assert_eq!(holder(&b, s(1, 0)), Some(e(1)));
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        b.decide(pair(2, 1), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        b.decide(pair(1, 0), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(b.add_entrant(e(2)), Err(BracketError::NoLateEntryPoint));
    }

    #[test]
    fn add_entrant_to_a_full_bracket_pushes_down_the_first_entrant() {
        let mut b = filled(1, 2);
        assert_eq!(b.add_entrant(e(3)), Ok(s(2, 1)));
        assert_eq!(b.depth, 2);
        assert_eq!(holder(&b, s(2, 0)), Some(e(1)));
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(holder(&b, s(1, 1)), Some(e(2)));
        assert_eq!(b.pending_bouts(), vec![pair(2, 0)]);
    }

    #[test]
    fn remove_gives_sibling_walkover() {
        let mut b = filled(2, 2);
        b.remove_entrant(e(2), false).unwrap();
        assert_eq!(holder(&b, s(1, 0)), Some(e(1)));
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        assert_eq!(holder(&b, s(2, 1)), None);
    }

    #[test]
    fn pair_and_color_swaps_keep_match_numbers_and_unrelated_result() {
        let mut bracket = Bracket::empty(3);
        for position in 0..8 {
            bracket
                .place_entrant_at(s(3, position), e(i64::from(position) + 1))
                .unwrap();
        }
        let key = |pair| BoutKey::Main { round: 3, pair };
        let numbers = bracket
            .bouts
            .iter()
            .map(|(&key, bout)| (key, bout.number))
            .collect::<BTreeMap<_, _>>();
        bracket
            .decide(key(0), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        let before = bracket.clone();
        assert_eq!(
            bracket.swap_pairs(key(0), key(1), true),
            Err(BracketError::BoutsPlayed)
        );
        assert_eq!(
            bracket.swap_pairs(key(1), key(2), false),
            Err(BracketError::BoutsPlayed)
        );
        assert_eq!(bracket, before);
        bracket.swap_pairs(key(1), key(2), true).unwrap();
        assert_eq!(
            bracket.bout_entrants(key(1)).unwrap(),
            (Some(e(5)), Some(e(6)))
        );
        assert_eq!(
            bracket.bout_entrants(key(2)).unwrap(),
            (Some(e(3)), Some(e(4)))
        );
        bracket.swap_colors(key(2), true).unwrap();
        assert_eq!(
            bracket.bout_entrants(key(2)).unwrap(),
            (Some(e(4)), Some(e(3)))
        );
        assert_eq!(bracket.bout(key(0)).unwrap(), before.bout(key(0)).unwrap());
        assert_eq!(
            bracket
                .bouts
                .iter()
                .map(|(&key, bout)| (key, bout.number))
                .collect::<BTreeMap<_, _>>(),
            numbers
        );
    }

    #[test]
    fn color_swap_can_rebuild_byes_without_playing_either_feeder() {
        let mut bracket = Bracket::empty(2);
        bracket.place_entrant(s(2, 0), e(1)).unwrap();
        bracket.place_entrant(s(2, 2), e(2)).unwrap();
        let final_match = BoutKey::Main { round: 1, pair: 0 };
        assert!(bracket.can_swap_pair(final_match));
        let number = bracket.bout(final_match).unwrap().number;
        bracket.swap_colors(final_match, false).unwrap();
        assert_eq!(
            bracket.bout_entrants(final_match).unwrap(),
            (Some(e(2)), Some(e(1)))
        );
        assert_eq!(bracket.bout(final_match).unwrap().number, number);
        assert!(!bracket.has_played_bouts());
    }

    #[test]
    fn swap_rules() {
        let mut b = filled(2, 4);
        b.swap(s(2, 0), s(2, 2), false).unwrap();
        assert_eq!(holder(&b, s(2, 0)), Some(e(3)));
        assert_eq!(holder(&b, s(2, 2)), Some(e(1)));
        b.swap(s(2, 1), s(2, 3), false).unwrap();
        assert_eq!(holder(&b, s(2, 1)), Some(e(4)));
        assert_eq!(holder(&b, s(2, 3)), Some(e(2)));

        b.decide(pair(2, 0), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(
            b.swap(s(2, 2), s(2, 3), false),
            Err(BracketError::BoutsPlayed)
        );
        b.swap(s(2, 2), s(2, 3), true).unwrap();
        assert_eq!(holder(&b, s(2, 2)), Some(e(2)));
        assert_eq!(holder(&b, s(2, 3)), Some(e(1)));
        assert_eq!(
            b.swap(s(2, 0), s(2, 2), true),
            Err(BracketError::BoutsPlayed)
        );
    }

    #[test]
    fn third_place_requires_semifinals() {
        assert_eq!(Bracket::empty(2).third_place, None);
        assert_eq!(
            Bracket::empty(1).set_third_place_match(true),
            Err(BracketError::NoSemifinals)
        );
        let mut b = Bracket::empty(2);
        assert_eq!(b.set_third_place_match(true), Ok(()));
        assert!(b.third_place.is_some());
    }

    #[test]
    fn state_progression() {
        let mut b = Bracket::empty(2);
        assert_eq!(b.state(), DivisionState::Draft);
        b = filled(2, 4);
        assert_eq!(b.state(), DivisionState::Drawn);
        b.decide(pair(2, 0), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(b.state(), DivisionState::Running);
        b.decide(pair(2, 1), Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(b.state(), DivisionState::Running);
        b.decide(pair(1, 0), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(b.state(), DivisionState::Finished);
    }

    // --- Tree shape ---

    #[test]
    fn empty_tree_has_two_to_the_round_slots() {
        let b = Bracket::empty(3);
        assert_eq!(b.depth, 3);
        let sizes: Vec<usize> = b.slots.iter().map(Vec::len).collect();
        assert_eq!(sizes, vec![1, 2, 4, 8]);
        assert!(b.bouts.is_empty());
        assert!(b.entrants().is_empty());
    }

    #[test]
    fn depth_zero_has_one_slot_and_no_bouts() {
        let mut b = Bracket::empty(0);
        assert_eq!(b.slots.len(), 1);
        assert_eq!(b.add_entrant(e(1)), Ok(s(0, 0)));
        assert_eq!(outcome(&b, s(0, 0)), Outcome::None);
        assert!(b.bouts.is_empty());
        assert!(b.pending_bouts().is_empty());
        assert_eq!(b.state(), DivisionState::Finished);
        assert_eq!(
            b.slot(s(1, 0)),
            Err(BracketError::NoSuchSlot(s(1, 0))),
            "depth 0 has no round 1"
        );
        assert_eq!(b.add_entrant(e(2)), Ok(s(1, 1)));
        assert_eq!(b.depth, 1);
        assert_eq!(holder(&b, s(1, 0)), Some(e(1)));
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(b.pending_bouts(), vec![pair(1, 0)]);
    }

    #[test]
    fn slot_range_is_checked() {
        let b = Bracket::empty(2);
        assert!(b.slot(s(2, 3)).is_ok());
        assert_eq!(b.slot(s(2, 4)), Err(BracketError::NoSuchSlot(s(2, 4))));
        assert_eq!(b.slot(s(3, 0)), Err(BracketError::NoSuchSlot(s(3, 0))));
    }

    #[test]
    fn entrants_counts_each_once_despite_copies() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        b.place_entrant(s(2, 2), e(3)).unwrap();
        assert_eq!(b.entrants(), [e(1), e(3)].into_iter().collect());
    }

    // --- Placement ---

    #[test]
    fn place_is_entry_round_only_and_never_overwrites() {
        let mut b = Bracket::empty(2);
        assert_eq!(
            b.place_entrant(s(1, 0), e(1)),
            Err(BracketError::NoSuchSlot(s(1, 0)))
        );
        assert_eq!(
            b.place_entrant(s(2, 4), e(1)),
            Err(BracketError::NoSuchSlot(s(2, 4)))
        );
        b.place_entrant(s(2, 0), e(1)).unwrap();
        assert_eq!(
            b.place_entrant(s(2, 0), e(2)),
            Err(BracketError::Occupied(s(2, 0)))
        );
    }

    #[test]
    fn an_entrant_cannot_be_placed_twice() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        assert_eq!(
            b.place_entrant(s(2, 3), e(1)),
            Err(BracketError::Occupied(s(2, 0)))
        );
        assert_eq!(b.add_entrant(e(1)), Err(BracketError::Occupied(s(2, 0))));
    }

    #[test]
    fn add_entrant_takes_the_lowest_free_position() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        b.place_entrant(s(2, 2), e(3)).unwrap();
        assert_eq!(b.add_entrant(e(2)), Ok(s(2, 1)));
        assert_eq!(b.add_entrant(e(4)), Ok(s(2, 3)));
    }

    // --- Walkovers derived from the subtree (P8) ---

    #[test]
    fn walkover_runs_up_through_empty_subtrees() {
        let mut b = Bracket::empty(3);
        b.place_entrant(s(3, 0), e(1)).unwrap();
        for r in [s(2, 0), s(1, 0), s(0, 0)] {
            assert_eq!(holder(&b, r), Some(e(1)));
            assert_eq!(outcome(&b, r), Outcome::Walkover);
        }
        assert_eq!(outcome(&b, s(3, 0)), Outcome::None);

        // A second entrant in the other half retracts the top of the chain only.
        b.place_entrant(s(3, 4), e(2)).unwrap();
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(holder(&b, s(1, 0)), Some(e(1)));
        assert_eq!(holder(&b, s(1, 1)), Some(e(2)));
        assert_eq!(b.pending_bouts(), vec![pair(1, 0)]);
    }

    #[test]
    fn a_pending_feeder_blocks_the_walkover() {
        let mut b = Bracket::empty(3);
        b.place_entrant(s(3, 0), e(1)).unwrap();
        b.place_entrant(s(3, 1), e(2)).unwrap();
        b.place_entrant(s(3, 4), e(3)).unwrap();
        // (2,2) and (1,1) hold e3 by walkover; (1,0) is empty but fed by a pending bout.
        assert_eq!(holder(&b, s(1, 1)), Some(e(3)));
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(b.pending_bouts(), vec![pair(3, 0)]);
        assert_eq!(holder(&b, s(2, 0)), None);
    }

    #[test]
    fn vacant_sibling_counts_as_empty_even_with_entrants_below_it() {
        let mut b = Bracket::empty(2);
        b.slots[2][0] = Slot {
            entrant: Some(e(1)),
            outcome: Outcome::Loss,
        };
        b.slots[2][1] = Slot {
            entrant: Some(e(2)),
            outcome: Outcome::Loss,
        };
        b.slots[1][0] = Slot {
            entrant: None,
            outcome: Outcome::Vacant,
        };
        b.place_entrant(s(2, 2), e(3)).unwrap();
        assert_eq!(holder(&b, s(1, 1)), Some(e(3)));
        assert_eq!(holder(&b, s(0, 0)), Some(e(3)));
        assert_eq!(outcome(&b, s(0, 0)), Outcome::Walkover);
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Vacant);
    }

    #[test]
    fn a_withdrawn_entrant_does_not_walk_over() {
        let mut b = filled(2, 1);
        b.slots[1][0] = Slot {
            entrant: None,
            outcome: Outcome::None,
        };
        b.slots[2][0].outcome = Outcome::Withdrawn;
        b.derive_walkovers();
        assert_eq!(holder(&b, s(1, 0)), None);
    }

    #[test]
    fn manual_removal_can_make_a_double_walkover() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        b.place_entrant(s(2, 2), e(3)).unwrap();
        assert_eq!(b.pending_bouts(), vec![pair(1, 0)]);
        b.remove_entrant(e(3), false).unwrap();
        assert_eq!(holder(&b, s(1, 1)), None);
        assert_eq!(holder(&b, s(0, 0)), Some(e(1)));
        assert_eq!(outcome(&b, s(0, 0)), Outcome::Walkover);
        assert!(b.bouts.is_empty());
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn deriving_twice_changes_nothing() {
        let mut b = Bracket::empty(3);
        for (p, i) in [(0, 1), (1, 2), (2, 3), (4, 4), (6, 5)] {
            b.place_entrant(s(3, p), e(i)).unwrap();
        }
        let once = b.clone();
        b.derive_walkovers();
        b.sync_bouts();
        assert_eq!(b, once);
    }

    // --- Pending bouts ---

    #[test]
    fn pending_is_deepest_first_then_pair_ascending() {
        let mut b = Bracket::empty(3);
        for (p, i) in [(0, 1), (1, 2), (2, 3), (4, 4), (6, 5)] {
            b.place_entrant(s(3, p), e(i)).unwrap();
        }
        // Pair (3,0) is real; (2,1) holds e3, (2,2) e4, (2,3) e5 by walkover.
        assert_eq!(b.pending_bouts(), vec![pair(3, 0), pair(2, 1)]);
        assert_eq!(outcome(&b, s(2, 2)), Outcome::Walkover);
    }

    #[test]
    fn pending_skips_decided_and_withdrawn_pairs() {
        let mut b = filled(2, 4);
        assert_eq!(b.pending_bouts(), vec![pair(2, 0), pair(2, 1)]);
        mark_decided(&mut b, pair(2, 0), Side::Red);
        assert_eq!(b.pending_bouts(), vec![pair(2, 1)]);
        b.slots[2][3].outcome = Outcome::Withdrawn;
        assert!(b.pending_bouts().is_empty());
    }

    #[test]
    fn third_place_comes_last_and_only_when_both_losers_are_known() {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        assert_eq!(b.pending_bouts(), vec![pair(2, 0), pair(2, 1)]);
        mark_decided(&mut b, pair(2, 0), Side::Red);
        mark_decided(&mut b, pair(2, 1), Side::Red);
        // `decide` fills these slots on advancement; `mark_decided` does not.
        b.third_place = Some([
            Slot {
                entrant: Some(e(2)),
                outcome: Outcome::None,
            },
            Slot {
                entrant: Some(e(4)),
                outcome: Outcome::None,
            },
        ]);
        b.sync_bouts();
        assert_eq!(b.pending_bouts(), vec![pair(1, 0), BoutKey::ThirdPlace]);
        assert_eq!(b.bouts[&BoutKey::ThirdPlace].number, 4);
    }

    // --- Bout entries and numbers (P9) ---

    #[test]
    fn bouts_track_complete_pairs_with_empty_attempts() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        assert!(b.bouts.is_empty());
        b.add_entrant(e(2)).unwrap();
        let bout = &b.bouts[&pair(2, 0)];
        assert_eq!(bout.key, pair(2, 0));
        assert!(bout.attempts.is_empty());
        assert_eq!(bout.team, None);
        assert_eq!(bout.winner, None);
        assert!(bout.reverted.is_empty());

        // The pair goes when it stops being complete; the final comes when both sides walk over.
        b.place_entrant(s(2, 2), e(3)).unwrap();
        assert!(!b.bouts.contains_key(&pair(1, 0)));
        b.remove_entrant(e(2), false).unwrap();
        assert!(!b.bouts.contains_key(&pair(2, 0)));
        assert!(b.bouts.contains_key(&pair(1, 0)));

        // Retracting a walkover removes the Bout that rested on it.
        b.place_entrant(s(2, 3), e(4)).unwrap();
        assert!(!b.bouts.contains_key(&pair(1, 0)));
        assert!(b.bouts.contains_key(&pair(2, 1)));
    }

    #[test]
    fn numbers_are_canonical_and_count_pairs_whose_subtrees_hold_entrants() {
        let mut b = Bracket::empty(3);
        for (p, i) in [(0, 1), (1, 2), (2, 3), (4, 4), (6, 5)] {
            b.place_entrant(s(3, p), e(i)).unwrap();
        }
        // Real pairs in order: (3,0) (2,0) (2,1) (1,0): pair (2,1) is third.
        assert_eq!(b.bouts[&pair(3, 0)].number, 1);
        assert_eq!(b.bouts[&pair(2, 1)].number, 3);

        // A sixth entrant adds real pair (3,1), which shifts later numbers while nothing is played.
        b.place_entrant(s(3, 3), e(6)).unwrap();
        assert_eq!(b.bouts[&pair(3, 0)].number, 1);
        assert_eq!(b.bouts[&pair(3, 1)].number, 2);
        assert_eq!(b.bouts[&pair(2, 1)].number, 4);
    }

    #[test]
    fn full_bracket_numbers_each_round_in_turn() {
        let mut b = filled(3, 8);
        let numbers: Vec<u32> = (0..4).map(|p| b.bouts[&pair(3, p)].number).collect();
        assert_eq!(numbers, vec![1, 2, 3, 4]);
        for p in 0..4 {
            mark_decided(&mut b, pair(3, p), Side::Red);
        }
        assert_eq!(b.bouts[&pair(2, 0)].number, 5);
        assert_eq!(b.bouts[&pair(2, 1)].number, 6);
    }

    fn assert_numbers_unique(b: &Bracket) {
        let numbers: Vec<u32> = b.bouts.values().map(|bout| bout.number).collect();
        let distinct: BTreeSet<u32> = numbers.iter().copied().collect();
        assert_eq!(distinct.len(), numbers.len(), "duplicates in {numbers:?}");
    }

    #[test]
    fn a_bout_created_after_results_never_takes_a_used_number() {
        let mut b = Bracket::empty(3);
        for (p, i) in [(0, 1), (1, 2), (2, 3), (4, 4), (6, 5)] {
            b.place_entrant(s(3, p), e(i)).unwrap();
        }
        assert_eq!(b.bouts[&pair(3, 0)].number, 1);
        assert_eq!(b.bouts[&pair(2, 1)].number, 3);

        mark_decided(&mut b, pair(3, 0), Side::Red);
        assert_eq!(b.bouts[&pair(2, 0)].number, 2);

        // Retracts e3's walkover and drops pair (2,0), whose number the new pair (3,1) reuses.
        b.place_entrant(s(3, 3), e(6)).unwrap();
        assert!(!b.bouts.contains_key(&pair(2, 0)));
        assert_eq!(b.bouts[&pair(3, 1)].number, 2);

        // Pair (2,0) comes back: its canonical 3 is taken by (2,1), so max + 1.
        mark_decided(&mut b, pair(3, 1), Side::Red);
        assert_eq!(b.bouts[&pair(2, 1)].number, 3);
        assert_eq!(b.bouts[&pair(2, 0)].number, 4);
        assert_numbers_unique(&b);
    }

    #[test]
    fn third_place_number_stays_unique_too() {
        let mut b = filled(3, 8);
        mark_decided(&mut b, pair(3, 2), Side::Red);
        mark_decided(&mut b, pair(3, 3), Side::Red);
        assert_eq!(b.bouts[&pair(2, 1)].number, 6);

        // One real pair fewer: canonical numbers drop below the ones already handed out.
        b.remove_entrant(e(1), true).unwrap();
        mark_decided(&mut b, pair(3, 1), Side::Red);
        assert_eq!(b.bouts[&pair(2, 0)].number, 7, "canonical 4 is taken");
        mark_decided(&mut b, pair(2, 0), Side::Red);
        mark_decided(&mut b, pair(2, 1), Side::Red);
        assert_eq!(b.bouts[&pair(1, 0)].number, 8, "canonical 6 is taken");

        b.set_third_place_match(true).unwrap();
        assert_eq!(
            b.bouts[&BoutKey::ThirdPlace].number,
            9,
            "canonical 7 is taken"
        );
        assert_numbers_unique(&b);
    }

    #[test]
    fn out_of_order_play_keeps_the_printed_schedule() {
        let mut b = filled(3, 8);
        for p in [2, 3, 0, 1] {
            mark_decided(&mut b, pair(3, p), Side::Red);
        }
        let round_three: Vec<u32> = (0..4).map(|p| b.bouts[&pair(3, p)].number).collect();
        assert_eq!(round_three, vec![1, 2, 3, 4]);
        assert_eq!(b.bouts[&pair(2, 0)].number, 5);
        assert_eq!(b.bouts[&pair(2, 1)].number, 6);
        mark_decided(&mut b, pair(2, 1), Side::Red);
        mark_decided(&mut b, pair(2, 0), Side::Red);
        assert_eq!(b.bouts[&pair(1, 0)].number, 7);
        assert_numbers_unique(&b);
    }

    #[test]
    fn renumbering_is_a_no_op_once_a_bout_is_played() {
        let mut b = filled(2, 4);
        b.bouts.get_mut(&pair(2, 1)).unwrap().number = 40;
        b.renumber_bouts();
        assert_eq!(b.bouts[&pair(2, 1)].number, 2, "nothing played: canonical");

        mark_decided(&mut b, pair(2, 0), Side::Red);
        b.bouts.get_mut(&pair(2, 1)).unwrap().number = 40;
        b.renumber_bouts();
        assert_eq!(b.bouts[&pair(2, 1)].number, 40);
    }

    #[test]
    fn numbers_stop_shifting_once_a_bout_is_played() {
        let mut b = Bracket::empty(3);
        for (p, i) in [(0, 1), (1, 2), (2, 3), (4, 4), (6, 5)] {
            b.place_entrant(s(3, p), e(i)).unwrap();
        }
        mark_decided(&mut b, pair(3, 0), Side::Red);
        let before = b.bouts[&pair(2, 1)].number;
        b.place_entrant(s(3, 3), e(6)).unwrap();
        assert_eq!(b.bouts[&pair(2, 1)].number, before);
    }

    // --- Removal ---

    #[test]
    fn remove_rules() {
        let mut b = filled(2, 4);
        assert_eq!(
            b.remove_entrant(e(9), false),
            Err(BracketError::UnknownEntrant(e(9)))
        );
        mark_decided(&mut b, pair(2, 0), Side::Red);
        assert_eq!(
            b.remove_entrant(e(3), false),
            Err(BracketError::BoutsPlayed)
        );
        assert_eq!(b.remove_entrant(e(1), true), Err(BracketError::BoutsPlayed));
        assert_eq!(b.remove_entrant(e(2), true), Err(BracketError::BoutsPlayed));

        b.remove_entrant(e(4), true).unwrap();
        assert_eq!(holder(&b, s(1, 1)), Some(e(3)));
        assert_eq!(outcome(&b, s(1, 1)), Outcome::Walkover);
        assert!(!b.bouts.contains_key(&pair(2, 1)));
    }

    #[test]
    fn removing_a_walkover_holder_clears_every_copy() {
        let mut b = Bracket::empty(3);
        b.place_entrant(s(3, 0), e(1)).unwrap();
        b.remove_entrant(e(1), false).unwrap();
        assert_eq!(b, Bracket::empty(3));
    }

    #[test]
    fn a_tied_attempt_on_the_entrants_bout_blocks_removal() {
        let mut b = filled(1, 2);
        let tie = Attempt {
            outcome: AttemptOutcome::Tie,
            ..winner_attempt(Side::Red)
        };
        b.bouts.get_mut(&pair(1, 0)).unwrap().attempts.push(tie);
        assert_eq!(
            b.remove_entrant(e(2), true),
            Err(BracketError::LaterBoutPlayed)
        );
    }

    // --- Retraction blocked by later bouts ---

    /// e1 by walkover to (1,0), e3 beats e4, then the final is played.
    fn final_played_over_a_walkover() -> Bracket {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        b.place_entrant(s(2, 2), e(3)).unwrap();
        b.place_entrant(s(2, 3), e(4)).unwrap();
        mark_decided(&mut b, pair(2, 1), Side::Red);
        mark_decided(&mut b, pair(1, 0), Side::Red);
        b
    }

    #[test]
    fn a_decided_next_bout_freezes_the_walkover_and_the_bracket_stays_unchanged() {
        let mut b = final_played_over_a_walkover();
        let before = b.clone();
        assert_eq!(b.add_entrant(e(2)), Err(BracketError::NoLateEntryPoint));
        assert_eq!(
            b.place_entrant(s(2, 1), e(2)),
            Err(BracketError::LaterBoutPlayed)
        );
        assert_eq!(
            b.swap(s(2, 0), s(2, 1), true),
            Err(BracketError::LaterBoutPlayed)
        );
        assert_eq!(b, before);
    }

    #[test]
    fn a_tied_next_bout_also_freezes_the_walkover() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        b.place_entrant(s(2, 2), e(3)).unwrap();
        let tie = Attempt {
            outcome: AttemptOutcome::Tie,
            ..winner_attempt(Side::Red)
        };
        b.bouts.get_mut(&pair(1, 0)).unwrap().attempts.push(tie);
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        assert_eq!(b.add_entrant(e(2)), Err(BracketError::NoLateEntryPoint));
    }

    #[test]
    fn edits_outside_a_played_subtree_still_work() {
        let mut b = filled(3, 8);
        mark_decided(&mut b, pair(3, 0), Side::Red);
        b.remove_entrant(e(8), true).unwrap();
        assert_eq!(holder(&b, s(2, 3)), Some(e(7)));
        assert_eq!(holder(&b, s(2, 0)), Some(e(1)));
    }

    // --- Swap ---

    #[test]
    fn swap_range_and_played_checks_without_decide() {
        let mut b = filled(2, 4);
        assert_eq!(
            b.swap(s(2, 0), s(2, 9), false),
            Err(BracketError::NoSuchSlot(s(2, 9)))
        );
        mark_decided(&mut b, pair(2, 0), Side::Red);
        assert_eq!(
            b.swap(s(2, 2), s(2, 3), false),
            Err(BracketError::BoutsPlayed)
        );
        b.swap(s(2, 2), s(2, 3), true).unwrap();
        assert_eq!(holder(&b, s(2, 2)), Some(e(4)));
        assert_eq!(
            b.swap(s(2, 0), s(2, 2), true),
            Err(BracketError::BoutsPlayed)
        );
        // The winner's copy in (1,0) has Outcome::None yet is fed by a decided bout.
        assert_eq!(
            b.swap(s(1, 0), s(2, 2), true),
            Err(BracketError::BoutsPlayed)
        );
    }

    #[test]
    fn swapping_with_a_bye_moves_the_walkover() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        b.place_entrant(s(2, 2), e(3)).unwrap();
        b.swap(s(2, 0), s(2, 3), false).unwrap();
        assert_eq!(holder(&b, s(2, 0)), None);
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(b.pending_bouts(), vec![pair(2, 1)]);
        assert!(!b.bouts.contains_key(&pair(1, 0)));
    }

    #[test]
    fn walkover_copies_and_empty_upper_slots_cannot_be_swapped() {
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        b.place_entrant(s(2, 2), e(3)).unwrap();
        let before = b.clone();
        assert_eq!(
            b.swap(s(1, 0), s(2, 3), false),
            Err(BracketError::NoSuchSlot(s(1, 0)))
        );
        assert_eq!(
            b.swap(s(0, 0), s(2, 3), false),
            Err(BracketError::NoSuchSlot(s(0, 0)))
        );
        assert_eq!(
            b.swap(s(1, 0), s(2, 3), true),
            Err(BracketError::BoutsPlayed),
            "force needs Outcome::None on both slots"
        );
        assert_eq!(b, before);
    }

    // --- Legacy layout: entrants placed directly into round depth-1 ---

    fn legacy_three() -> Bracket {
        let mut b = Bracket::empty(2);
        for (r, i) in [(s(2, 0), 1), (s(2, 1), 2), (s(1, 1), 3)] {
            b.slots[r.round as usize][r.position as usize].entrant = Some(e(i));
        }
        b.derive_walkovers();
        b.sync_bouts();
        b
    }

    #[test]
    fn a_legacy_layout_derives_no_walkovers() {
        let b = legacy_three();
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(outcome(&b, s(1, 1)), Outcome::None);
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(b.pending_bouts(), vec![pair(2, 0)]);
    }

    #[test]
    fn entry_slots_under_a_legacy_entrant_are_not_free() {
        let mut b = legacy_three();
        assert_eq!(
            b.place_entrant(s(2, 2), e(4)),
            Err(BracketError::Occupied(s(1, 1)))
        );
        // No slot is free, so the entrant placed higher is pushed down to meet the new one.
        assert_eq!(b.add_entrant(e(4)), Ok(s(2, 3)));
        assert_eq!(holder(&b, s(2, 2)), Some(e(3)));
        assert_eq!(holder(&b, s(1, 1)), None);
    }

    #[test]
    fn legacy_entrants_can_swap_across_rounds() {
        let mut b = legacy_three();
        b.swap(s(2, 0), s(1, 1), false).unwrap();
        assert_eq!(holder(&b, s(2, 0)), Some(e(3)));
        assert_eq!(holder(&b, s(1, 1)), Some(e(1)));
        assert_eq!(b.pending_bouts(), vec![pair(2, 0)]);
    }

    // --- Third-place toggle ---

    #[test]
    fn third_place_off_rules() {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        b.set_third_place_match(false).unwrap();
        assert_eq!(b.third_place, None);

        b.set_third_place_match(true).unwrap();
        b.third_place = Some([
            Slot {
                entrant: Some(e(2)),
                outcome: Outcome::None,
            },
            Slot {
                entrant: Some(e(4)),
                outcome: Outcome::None,
            },
        ]);
        b.sync_bouts();
        assert!(b.bouts.contains_key(&BoutKey::ThirdPlace));
        b.bouts
            .get_mut(&BoutKey::ThirdPlace)
            .unwrap()
            .attempts
            .push(winner_attempt(Side::Red));
        assert_eq!(
            b.set_third_place_match(false),
            Err(BracketError::AlreadyDecided(BoutKey::ThirdPlace))
        );
        b.bouts
            .get_mut(&BoutKey::ThirdPlace)
            .unwrap()
            .attempts
            .clear();
        b.set_third_place_match(false).unwrap();
        assert!(!b.bouts.contains_key(&BoutKey::ThirdPlace));
    }

    #[test]
    fn enabling_after_the_semifinals_picks_up_the_losers() {
        let mut b = filled(2, 4);
        mark_decided(&mut b, pair(2, 0), Side::Red);
        mark_decided(&mut b, pair(2, 1), Side::Blue);
        b.set_third_place_match(true).unwrap();
        let third = b.third_place.as_ref().unwrap();
        assert_eq!(third[0].entrant, Some(e(2)));
        assert_eq!(third[1].entrant, Some(e(3)));
        assert_eq!(b.pending_bouts(), vec![pair(1, 0), BoutKey::ThirdPlace]);
    }

    // --- State without decide ---

    #[test]
    fn state_without_results() {
        assert_eq!(Bracket::empty(2).state(), DivisionState::Draft);
        assert_eq!(filled(2, 4).state(), DivisionState::Drawn);
        let mut b = filled(2, 4);
        mark_decided(&mut b, pair(2, 0), Side::Red);
        assert!(b.has_played_bouts());
        assert_eq!(b.state(), DivisionState::Running);
        mark_decided(&mut b, pair(2, 1), Side::Red);
        mark_decided(&mut b, pair(1, 0), Side::Red);
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn vacant_champion_slot_finishes_the_division() {
        let mut b = filled(1, 2);
        b.slots[1][0].outcome = Outcome::Withdrawn;
        b.slots[1][1].outcome = Outcome::Withdrawn;
        b.slots[0][0].outcome = Outcome::Vacant;
        assert_eq!(b.state(), DivisionState::Finished);
    }

    // --- Serde (P10) ---

    #[test]
    fn bracket_round_trips_through_json_with_bouts_as_pairs() {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        mark_decided(&mut b, pair(2, 0), Side::Blue);
        let reverted = RevertedResult {
            attempts: vec![winner_attempt(Side::Red)],
            team: None,
            winner: Some(Side::Red),
            cause: RevertCause::Protest(ProtestId(7)),
        };
        b.bouts
            .get_mut(&pair(2, 1))
            .unwrap()
            .reverted
            .push(reverted);

        let text = serde_json::to_string(&b).unwrap();
        let back: Bracket = serde_json::from_str(&text).unwrap();
        assert_eq!(back, b);

        let value = serde_json::to_value(&b).unwrap();
        assert_eq!(value["bouts"].as_array().unwrap().len(), b.bouts.len());
    }

    // --- Direct placement (ruling P51) ---

    #[test]
    fn place_entrant_at_is_refused_beside_a_withdrawn_bye_holder() {
        let mut b = filled(2, 3);
        b.withdraw_entrant(e(3), WinMethod::OpponentWithdrew)
            .unwrap();
        let before = b.clone();
        assert_eq!(
            b.place_entrant_at(s(2, 3), e(4)),
            Err(BracketError::BoutsPlayed)
        );
        assert_eq!(b, before);
    }

    #[test]
    fn place_entrant_at_is_refused_once_a_bout_is_played() {
        let mut b = filled(3, 2);
        b.decide(pair(3, 0), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(
            b.place_entrant_at(s(3, 7), e(9)),
            Err(BracketError::BoutsPlayed)
        );
    }

    // --- A key out of range is not the third-place bout ---

    #[test]
    fn an_overflowing_pair_is_no_bout_at_all() {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        let overflow = pair(1, u32::MAX);
        let refused = Err(BracketError::NoSuchBout(overflow));
        assert_eq!(
            b.bout_entrants(overflow),
            refused.clone().map(|()| (None, None))
        );
        assert_eq!(
            b.bout_sides(overflow),
            refused.clone().map(|()| (s(0, 0), s(0, 0)))
        );
        assert_eq!(
            b.tuls_for(overflow, crate::TulsPerMeeting::One),
            refused.clone().map(|()| crate::TulsPerMeeting::One)
        );
        let at = crate::Timestamp {
            date: crate::Date::new(2026, 11, 6).unwrap(),
            time: crate::TimeOfDay::new(10, 0).unwrap(),
        };
        assert_eq!(
            b.change_tul_count(
                TulCountScope::Bout(overflow),
                crate::TulsPerMeeting::Two,
                at,
                String::new(),
                String::new(),
            ),
            refused.map(|()| Vec::new())
        );
        assert!(b.tul_changes.is_empty());
    }

    // --- Numbers under disqualify_both (ruling P22) ---

    #[test]
    fn disqualify_both_keeps_the_number_of_an_unplayed_bout_it_recreates() {
        let mut b = filled(4, 16);
        for key in [
            pair(4, 4),
            pair(4, 5),
            pair(4, 6),
            pair(4, 7),
            pair(3, 2),
            pair(3, 3),
        ] {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
        let semifinal = pair(2, 1);
        assert_eq!(b.bouts[&semifinal].number, 14);

        b.disqualify_both(pair(4, 4), RevertCause::Protest(ProtestId(1)))
            .unwrap();
        assert!(b.pair_complete(semifinal), "the sibling walks over into it");
        assert_eq!(b.bouts[&semifinal].number, 14);
        assert_numbers_unique(&b);
    }

    #[test]
    fn even_positions_are_red() {
        assert_eq!(s(3, 0).side(), Side::Red);
        assert_eq!(s(3, 1).side(), Side::Blue);
        assert_eq!(s(3, 2).side(), Side::Red);
        assert_eq!(s(3, 3).side(), Side::Blue);
    }

    #[test]
    fn bout_sides_are_red_slot_then_blue_slot() {
        let mut b = filled(2, 4);
        assert_eq!(b.bout_sides(pair(2, 1)), Ok((s(2, 2), s(2, 3))));
        assert_eq!(
            b.bout_sides(pair(1, 0)),
            Ok((s(1, 0), s(1, 1))),
            "a pair in range need not be complete"
        );
        let (red, blue) = b.bout_sides(pair(2, 1)).unwrap();
        assert_eq!((red.side(), blue.side()), (Side::Red, Side::Blue));
        assert_eq!(
            b.bout_entrants(pair(2, 1)),
            Ok((holder(&b, red), holder(&b, blue)))
        );
        for unknown in [pair(3, 0), pair(2, 2), BoutKey::ThirdPlace] {
            assert_eq!(
                b.bout_sides(unknown),
                Err(BracketError::NoSuchBout(unknown))
            );
        }

        b.set_third_place_match(true).unwrap();
        assert_eq!(
            b.bout_sides(BoutKey::ThirdPlace),
            Err(BracketError::BoutNotReady(BoutKey::ThirdPlace))
        );
    }

    #[test]
    fn third_place_red_is_the_loser_of_semifinal_pair_0() {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        b.decide(pair(2, 1), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        b.decide(pair(2, 0), Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(b.bout_sides(BoutKey::ThirdPlace), Ok((s(2, 0), s(2, 3))));
        let (red, blue) = b.bout_sides(BoutKey::ThirdPlace).unwrap();
        assert_eq!(
            b.bout_entrants(BoutKey::ThirdPlace),
            Ok((holder(&b, red), holder(&b, blue)))
        );
        assert_eq!(holder(&b, red), Some(e(1)));
    }

    #[test]
    fn third_place_key_and_data_types_serialise() {
        let mut b = Bracket::empty(2);
        let bout = Bout {
            key: BoutKey::ThirdPlace,
            number: 9,
            attempts: vec![Attempt {
                seq: 1,
                scores: AttemptScores::Sparring(super::result::SparringScores {
                    judges: vec![],
                    red: Default::default(),
                    blue: Default::default(),
                    tally: VoteTally::default(),
                }),
                outcome: AttemptOutcome::Continues,
                duration_seconds: Some(120),
            }],
            team: Some(TeamMatch {
                coin_winner: Some(Side::Red),
                first_out: None,
                red_absent: 1,
                blue_absent: 0,
                absent_penalty: 5,
                bouts: vec![],
                extra: vec![],
            }),
            winner: None,
            reverted: vec![],
            tuls_required: None,
            planned_tuls: vec![],
        };
        b.bouts.insert(BoutKey::ThirdPlace, bout);
        let back: Bracket = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back, b);
    }

    // --- Late entrants ---

    fn field(n: i64) -> Vec<DrawEntrant> {
        (1..=n)
            .map(|i| DrawEntrant {
                id: e(i),
                key: None,
                seed: None,
            })
            .collect()
    }

    fn drawn_by(n: i64, mode: DrawMode) -> Bracket {
        draw(&field(n), mode, 11).unwrap().0
    }

    fn red_wins(b: &mut Bracket, key: BoutKey) {
        b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
    }

    fn played_bouts(b: &Bracket) -> Vec<Bout> {
        b.bouts.values().filter(|x| is_played(x)).cloned().collect()
    }

    /// The new entrant is placed and every played bout stays as it was, key, attempts and winner,
    /// and so do the slots it was played on.
    fn add_keeping_played(b: &mut Bracket, late: i64) -> SlotRef {
        let before = b.clone();
        let slot = b.add_entrant(e(late)).unwrap();
        assert_eq!(holder(b, slot), Some(e(late)));
        for bout in played_bouts(&before) {
            assert_eq!(b.bout(bout.key), Ok(&bout));
            for side in bout.key.sides().unwrap() {
                assert_eq!(b.slot(side), before.slot(side));
            }
        }
        slot
    }

    /// `n − 1` decisive bouts over the whole life of the bracket, unique numbers and a complete
    /// place table: every value `1..=n` covered once, a range counted from its start.
    fn assert_plays_out(b: &Bracket) {
        let mut b = b.clone();
        let n = b.entrants().len();
        while let Some(&key) = b.pending_bouts().first() {
            red_wins(&mut b, key);
        }
        let decisive = b
            .bouts
            .iter()
            .filter(|(key, bout)| **key != BoutKey::ThirdPlace && bout.winner.is_some())
            .count();
        assert_eq!(decisive, n - 1, "n = {n}");
        let numbers: BTreeSet<u32> = b.bouts.values().map(|bout| bout.number).collect();
        assert_eq!(numbers.len(), b.bouts.len(), "n = {n}");

        let table = places(&b);
        assert_eq!(table.len(), n, "n = {n}");
        let mut covered: BTreeMap<u32, u32> = BTreeMap::new();
        let mut ranges: BTreeMap<u16, u16> = BTreeMap::new();
        for place in table.values() {
            match *place {
                Place::Exact(k) => *covered.entry(u32::from(k)).or_default() += 1,
                Place::SharedThird => {}
                Place::Range { from, .. } => *ranges.entry(from).or_default() += 1,
                other => panic!("n = {n}: {other:?}"),
            }
        }
        for (from, count) in ranges {
            for k in 0..count {
                *covered.entry(u32::from(from + k)).or_default() += 1;
            }
        }
        if table.values().any(|p| *p == Place::SharedThird) {
            *covered.entry(3).or_default() += 1;
            *covered.entry(4).or_default() += 1;
        }
        covered.retain(|&k, _| k as usize <= n);
        let expected: BTreeMap<u32, u32> = (1..=n as u32).map(|k| (k, 1)).collect();
        assert_eq!(covered, expected, "n = {n}");
    }

    /// A pair with nobody on either side and no entrant placed above it.
    fn a_bye_meets_a_bye(b: &Bracket) -> bool {
        b.main_pairs().any(|key| {
            let [red, blue] = key.sides().unwrap();
            !b.subtree_live(red)
                && !b.subtree_live(blue)
                && std::iter::successors(red.parent(), |r| r.parent())
                    .all(|above| holder(b, above).is_none())
        })
    }

    #[test]
    fn legacy_three_and_five_take_one_more_before_any_bout() {
        let mut b = drawn_by(3, DrawMode::Legacy);
        assert_eq!(add_keeping_played(&mut b, 4), s(2, 3));
        assert_eq!(b.depth, 2);
        assert_eq!(b.pending_bouts(), vec![pair(2, 0), pair(2, 1)]);
        assert_plays_out(&b);

        let mut b = drawn_by(5, DrawMode::Legacy);
        assert_eq!(add_keeping_played(&mut b, 6), s(3, 3));
        assert_eq!(b.depth, 3);
        assert_eq!(holder(&b, s(2, 1)), None, "the one with the most byes");
        assert_eq!(b.pending_bouts(), vec![pair(3, 0), pair(3, 1), pair(2, 1)]);
        assert_plays_out(&b);
    }

    #[test]
    fn legacy_three_and_five_take_one_more_after_the_first_bout() {
        let mut b = drawn_by(3, DrawMode::Legacy);
        red_wins(&mut b, pair(2, 0));
        assert_eq!(add_keeping_played(&mut b, 4), s(2, 3));
        assert_eq!(b.pending_bouts(), vec![pair(2, 1)]);
        assert_plays_out(&b);

        let mut b = drawn_by(5, DrawMode::Legacy);
        red_wins(&mut b, pair(3, 0));
        assert_eq!(add_keeping_played(&mut b, 6), s(3, 3));
        assert_eq!(b.pending_bouts(), vec![pair(3, 1), pair(2, 1)]);
        assert_plays_out(&b);
    }

    #[test]
    fn every_size_takes_one_more_with_nothing_played() {
        for mode in [DrawMode::Spread, DrawMode::Legacy] {
            for n in 1..=17 {
                let mut b = drawn_by(n, mode);
                add_keeping_played(&mut b, n + 1);
                let held: Vec<DivisionEntryId> = b.entrants().into_iter().collect();
                assert_eq!(held, (1..=n + 1).map(e).collect::<Vec<_>>(), "n = {n}");
                assert!(!a_bye_meets_a_bye(&b), "{mode:?} n = {n}");
                for (key, number) in b.canonical_numbers() {
                    if let Some(bout) = b.bouts.get(&key) {
                        assert_eq!(bout.number, number, "{mode:?} n = {n}");
                    }
                }
                assert_plays_out(&b);
            }
        }
    }

    #[test]
    fn a_full_eight_with_a_quarterfinal_played_gets_a_preliminary_in_an_unplayed_pair() {
        let mut b = drawn_by(8, DrawMode::Spread);
        red_wins(&mut b, pair(3, 0));
        let moved = holder(&b, s(3, 2));
        let number = b.bout(pair(3, 0)).unwrap().number;
        assert_eq!(add_keeping_played(&mut b, 9), s(4, 5));
        assert_eq!(b.depth, 4);
        assert_eq!(b.slots[4].len(), 16);
        assert_eq!(holder(&b, s(4, 4)), moved);
        assert_eq!(holder(&b, s(3, 2)), None);
        assert_eq!(b.bout(pair(3, 0)).unwrap().number, number);

        // The new bout is a real 1/8; its canonical number is taken, so it gets the next one (ruling
        // P22). The pair it broke waits for it.
        assert_eq!(b.bout(pair(4, 2)).unwrap().number, 5);
        assert_eq!(
            b.bout_position(pair(4, 2)),
            Ok(BoutPosition {
                stage: RoundStage::Fraction { denominator: 8 },
                index: 1,
                count: 1,
            })
        );
        assert_eq!(b.pending_bouts(), vec![pair(4, 2), pair(3, 2), pair(3, 3)]);
        assert!(!b.bouts.contains_key(&pair(3, 1)));
        assert_plays_out(&b);

        // A loser in the new round is 9-16; the winner goes where the pushed entrant stood.
        let mut played = b.clone();
        played
            .decide(pair(4, 2), Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(holder(&played, s(3, 2)), Some(e(9)));
        assert!(played.bouts.contains_key(&pair(3, 1)));
        assert_eq!(
            places(&played).get(&moved.unwrap()),
            Some(&Place::Range { from: 9, to: 16 })
        );
    }

    #[test]
    fn four_with_both_semifinals_played_has_no_entry_point() {
        let mut b = drawn_by(4, DrawMode::Spread);
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        let before = b.clone();
        assert_eq!(b.add_entrant(e(5)), Err(BracketError::NoLateEntryPoint));
        assert_eq!(b, before);
    }

    #[test]
    fn eight_takes_a_new_entrant_until_the_last_quarterfinal_is_played() {
        let mut b = drawn_by(8, DrawMode::Spread);
        for p in 0..3 {
            red_wins(&mut b, pair(3, p));
        }
        let mut with_three = b.clone();
        assert_eq!(add_keeping_played(&mut with_three, 9), s(4, 13));
        assert_plays_out(&with_three);

        red_wins(&mut b, pair(3, 3));
        let before = b.clone();
        assert_eq!(b.add_entrant(e(9)), Err(BracketError::NoLateEntryPoint));
        assert_eq!(b, before);
    }

    #[test]
    fn several_in_a_row_from_two_to_nine() {
        let mut b = drawn_by(2, DrawMode::Spread);
        for late in 3..=9 {
            add_keeping_played(&mut b, late);
            assert_plays_out(&b);
            assert_eq!(b.entrants().len(), late as usize);
        }
        assert_eq!(b.depth, 4);
    }

    #[test]
    fn several_in_a_row_with_a_bout_played_between_them() {
        let mut b = drawn_by(2, DrawMode::Spread);
        for late in 3..=9 {
            add_keeping_played(&mut b, late);
            assert_plays_out(&b);
            if late == 5 {
                let first = b.pending_bouts()[0];
                red_wins(&mut b, first);
            }
        }
        assert_eq!(b.entrants().len(), 9);
    }

    #[test]
    fn a_finished_bracket_has_no_entry_point() {
        for n in [2, 3, 8, 11] {
            let mut b = drawn_by(n, DrawMode::Spread);
            while let Some(&key) = b.pending_bouts().first() {
                red_wins(&mut b, key);
            }
            let before = b.clone();
            assert_eq!(b.add_entrant(e(99)), Err(BracketError::NoLateEntryPoint));
            assert_eq!(b, before);
        }
    }

    #[test]
    fn a_late_entrant_who_is_present_is_refused_by_the_slot_they_hold() {
        let mut b = drawn_by(2, DrawMode::Spread);
        let held = b.start_slot_of(e(1)).unwrap();
        assert_eq!(b.add_entrant(e(1)), Err(BracketError::Occupied(held)));
    }

    #[test]
    fn a_withdrawn_entrant_or_one_waiting_on_a_withdrawn_neighbour_is_not_pushed_down() {
        // The right pair is settled by a withdrawal, so its winner has played: the left pair goes.
        let mut b = filled(2, 4);
        b.withdraw_entrant(e(3), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(outcome(&b, s(2, 2)), Outcome::Withdrawn);
        assert_eq!(outcome(&b, s(2, 3)), Outcome::Win);
        assert_eq!(add_keeping_played(&mut b, 5), s(3, 1));
        assert_eq!(holder(&b, s(3, 0)), Some(e(1)));
        assert_plays_out_without_the_withdrawn(&b);

        // The neighbour of a walkover copy is `Vacant`: nobody is coming, so nothing is held up
        // (ruling P57).
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        assert!(b.can_be_pushed_down(s(2, 0)));
        b.slots[1][1].outcome = Outcome::Vacant;
        b.derive_walkovers();
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        assert!(b.can_be_pushed_down(s(2, 0)));

        // A walkover copy beside a `Withdrawn` slot, and the withdrawn entrant itself.
        let mut b = Bracket::empty(2);
        b.place_entrant(s(2, 0), e(1)).unwrap();
        b.place_entrant(s(2, 2), e(3)).unwrap();
        assert!(b.can_be_pushed_down(s(2, 2)));
        b.slots[1][1].outcome = Outcome::Withdrawn;
        assert!(!b.can_be_pushed_down(s(2, 0)));
        assert!(!b.can_be_pushed_down(s(2, 2)));
    }

    #[test]
    fn a_vacant_neighbour_does_not_stop_a_late_entrant() {
        let mut b = drawn_by(3, DrawMode::Legacy);
        let waiting = holder(&b, s(1, 1)).unwrap();
        red_wins(&mut b, pair(2, 0));
        b.disqualify_both(pair(2, 0), RevertCause::Protest(ProtestId(1)))
            .unwrap();
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Vacant);

        assert_eq!(add_keeping_played(&mut b, 4), s(2, 3));
        assert_eq!(holder(&b, s(2, 2)), Some(waiting));
        assert_eq!(b.pending_bouts(), vec![pair(2, 1)]);
        red_wins(&mut b, pair(2, 1));
        assert_eq!(holder(&b, s(0, 0)), Some(waiting));
        assert_eq!(places(&b).get(&waiting), Some(&Place::Exact(1)));
    }

    #[test]
    fn the_refusal_says_nobody_is_free_to_meet_a_late_entrant() {
        assert_eq!(
            BracketError::NoLateEntryPoint.to_string(),
            "no entrant is free to meet a late entrant without changing played bouts"
        );
    }

    /// As `assert_plays_out`, for a bracket with a withdrawal: its entrant is placed as `Withdrawn`.
    fn assert_plays_out_without_the_withdrawn(b: &Bracket) {
        let mut b = b.clone();
        while let Some(&key) = b.pending_bouts().first() {
            red_wins(&mut b, key);
        }
        let n = b.entrants().len();
        let decisive = b.bouts.values().filter(|x| x.winner.is_some()).count();
        assert_eq!(decisive, n - 1);
        assert_eq!(places(&b).len(), n);
    }

    #[test]
    fn a_grown_bracket_survives_json() {
        let mut b = drawn_by(8, DrawMode::Spread);
        red_wins(&mut b, pair(3, 0));
        b.add_entrant(e(9)).unwrap();
        let back: Bracket = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back, b);
        assert_eq!(back.depth, 4);
    }

    #[test]
    fn a_bracket_at_the_depth_limit_does_not_grow() {
        let last = MAX_BRACKET_DEPTH;
        let mut b = Bracket::empty(last);
        for (position, i) in [(0, 1), (1, 2)] {
            b.slots[usize::from(last)][position as usize].entrant = Some(e(i));
        }
        // Every other branch closed: the only entrants left sit in the last round.
        for round in 1..last {
            b.slots[usize::from(round)][1].outcome = Outcome::Vacant;
        }
        let before = b.clone();
        assert_eq!(b.add_entrant(e(3)), Err(BracketError::NoLateEntryPoint));
        assert_eq!(b, before);
    }
}
