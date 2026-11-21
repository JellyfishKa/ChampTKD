//! Scored events: breaking, power meter, child power and special technique. Entrants perform
//! strikes, the main total ranks them, and ties for a prize go to re-rounds.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use rand::seq::{IndexedRandom, SliceRandom};
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::{DivisionEntryId, Medal, Place, ScoredFormat, TiedThird};

/// `Refused` and `Void` score 0 but stay visible in the protocol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StrikeResult {
    Points(u32),
    Refused,
    Void,
}

impl StrikeResult {
    fn points(&self) -> u32 {
        match self {
            StrikeResult::Points(points) => *points,
            StrikeResult::Refused | StrikeResult::Void => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Limb {
    Hand,
    Foot,
}

/// A strike drawn by the chair, or «hand or foot» with the athlete choosing the strike.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReroundBasis {
    DrawnStrike(u8),
    ChairChoice(Limb),
}

/// Round 1 is the main round, with `contested_place` `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoredRound {
    pub round_no: u16,
    pub contested_place: Option<u16>,
    pub basis: Option<ReroundBasis>,
    pub target_boards: Option<u8>,
    pub participants: Vec<DivisionEntryId>,
}

/// One protocol line. `strike_no` runs `1..=format.strikes` in the main round and is 1 in a
/// re-round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoredRow {
    pub entrant: DivisionEntryId,
    pub round_no: u16,
    pub place_before: Option<u16>,
    pub strikes: BTreeMap<u8, StrikeResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoredEntrant {
    pub id: DivisionEntryId,
    pub order: u16,
    pub withdrawn: bool,
}

/// `entrants` is kept in performance order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoredList {
    pub format: ScoredFormat,
    pub tied_third: TiedThird,
    pub entrants: Vec<ScoredEntrant>,
    pub rounds: Vec<ScoredRound>,
    pub rows: Vec<ScoredRow>,
    #[serde(default)]
    pub closed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredReround {
    pub contested_place: u16,
    pub entrants: Vec<DivisionEntryId>,
}

/// `total` is the total of the main round; `place` is `None` while a re-round is outstanding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoredPlacing {
    pub id: DivisionEntryId,
    pub total: u32,
    pub place: Option<Place>,
    pub medal: Option<Medal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaderboardRow {
    pub id: DivisionEntryId,
    pub rank: Option<u16>,
    pub total: u32,
    pub strikes_done: u8,
    pub strikes_total: u8,
    pub finished: bool,
    pub eliminated: bool,
    pub withdrawn: bool,
    pub in_reround: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum ScoredError {
    #[error("unknown entrant")]
    UnknownEntrant(DivisionEntryId),
    #[error("no such round")]
    NoSuchRound(u16),
    #[error("strike number out of range")]
    BadStrike(u8),
    #[error("entrant is not in this round")]
    NotInRound { id: DivisionEntryId, round_no: u16 },
    #[error("entrant is withdrawn")]
    Withdrawn(DivisionEntryId),
    #[error("reopen the category before changing results")]
    Closed,
    #[error("all attempts and medal tie-breaks must be recorded before closing the category")]
    NotReadyToClose,
    #[error("no tie to resolve for this place")]
    ReroundNotDue(u16),
}

const MAIN_ROUND: u16 = 1;

/// What the ranking settles so far: empty until the main round is complete.
#[derive(Default)]
struct Resolution {
    places: BTreeMap<DivisionEntryId, Place>,
    required: Vec<RequiredReround>,
    /// Withdrawn members of a tie held open by a required re-round, with the contested place.
    withdrawn_awaiting: BTreeMap<DivisionEntryId, u16>,
}

impl ScoredList {
    /// Random performance order `1..=n`, round 1 opened.
    pub fn new(
        format: ScoredFormat,
        tied_third: TiedThird,
        ids: &[DivisionEntryId],
        seed: u64,
    ) -> ScoredList {
        let mut shuffled = ids.to_vec();
        shuffled.shuffle(&mut ChaCha8Rng::seed_from_u64(seed));
        ScoredList::from_order(format, tied_third, &shuffled)
    }

    /// Order set by the caller: by birth year or alphabet.
    pub fn from_order(
        format: ScoredFormat,
        tied_third: TiedThird,
        ordered: &[DivisionEntryId],
    ) -> ScoredList {
        ScoredList {
            format,
            tied_third,
            closed: false,
            entrants: (1u16..)
                .zip(ordered)
                .map(|(order, id)| ScoredEntrant {
                    id: *id,
                    order,
                    withdrawn: false,
                })
                .collect(),
            rounds: vec![ScoredRound {
                round_no: MAIN_ROUND,
                contested_place: None,
                basis: None,
                target_boards: None,
                participants: ordered.to_vec(),
            }],
            rows: ordered
                .iter()
                .map(|id| ScoredRow {
                    entrant: *id,
                    round_no: MAIN_ROUND,
                    place_before: None,
                    strikes: BTreeMap::new(),
                })
                .collect(),
        }
    }

    pub fn can_close(&self) -> bool {
        !self.closed
            && !self.entrants.is_empty()
            && self.main_complete()
            && self.required_rerounds().is_empty()
    }

    pub fn set_closed(&mut self, closed: bool) -> Result<(), ScoredError> {
        if closed && !self.closed && !self.can_close() {
            return Err(ScoredError::NotReadyToClose);
        }
        self.closed = closed;
        Ok(())
    }

    /// Replaces the same strike: corrections are normal.
    pub fn set_strike(
        &mut self,
        id: DivisionEntryId,
        round_no: u16,
        strike_no: u8,
        result: StrikeResult,
    ) -> Result<(), ScoredError> {
        if self.closed {
            return Err(ScoredError::Closed);
        }
        let entrant = self.entrant(id)?;
        if entrant.withdrawn {
            return Err(ScoredError::Withdrawn(id));
        }
        if !self.rounds.iter().any(|r| r.round_no == round_no) {
            return Err(ScoredError::NoSuchRound(round_no));
        }
        let last_strike = if round_no == MAIN_ROUND {
            self.format.strikes
        } else {
            1
        };
        let row = self
            .rows
            .iter_mut()
            .find(|r| r.entrant == id && r.round_no == round_no)
            .ok_or(ScoredError::NotInRound { id, round_no })?;
        if !(1..=last_strike).contains(&strike_no) {
            return Err(ScoredError::BadStrike(strike_no));
        }
        row.strikes.insert(strike_no, result);
        Ok(())
    }

    /// `None` if no strikes yet.
    pub fn main_total(&self, id: DivisionEntryId) -> Option<u32> {
        self.round_total(id, MAIN_ROUND)
    }

    /// Empty until the main round is complete; lowest place first.
    pub fn required_rerounds(&self) -> Vec<RequiredReround> {
        self.resolution().required
    }

    /// Required re-rounds the chair can open now. An open round still needs to be scored.
    pub fn available_rerounds(&self) -> Vec<RequiredReround> {
        self.required_rerounds()
            .into_iter()
            .filter(|r| !self.reround_is_open(r))
            .collect()
    }

    fn reround_is_open(&self, required: &RequiredReround) -> bool {
        self.rounds.iter().any(|r| {
            r.contested_place == Some(required.contested_place)
                && !self.round_complete(r)
                && required.entrants == self.active_members(&r.participants)
        })
    }

    /// Returns the round number and fills `place_before` on each participant's new row. A tie whose
    /// re-round is already open is not due again: that round has to be finished first.
    pub fn open_reround(
        &mut self,
        contested_place: u16,
        basis: ReroundBasis,
        target_boards: Option<u8>,
    ) -> Result<u16, ScoredError> {
        if self.closed {
            return Err(ScoredError::Closed);
        }
        let not_due = ScoredError::ReroundNotDue(contested_place);
        let required = self
            .required_rerounds()
            .into_iter()
            .find(|r| r.contested_place == contested_place)
            .ok_or(not_due.clone())?;
        if self.reround_is_open(&required) {
            return Err(not_due);
        }
        if let ReroundBasis::DrawnStrike(strike_no) = basis {
            if !(1..=self.format.strikes).contains(&strike_no) {
                return Err(ScoredError::BadStrike(strike_no));
            }
        }
        let round_no = self.rounds.iter().map(|r| r.round_no).max().unwrap_or(0) + 1;
        self.rows
            .extend(required.entrants.iter().map(|id| ScoredRow {
                entrant: *id,
                round_no,
                place_before: Some(contested_place),
                strikes: BTreeMap::new(),
            }));
        self.rounds.push(ScoredRound {
            round_no,
            contested_place: Some(contested_place),
            basis: Some(basis),
            target_boards,
            participants: required.entrants,
        });
        Ok(round_no)
    }

    /// Uniform over `1..=format.strikes`.
    pub fn draw_reround_strike(&self, seed: u64) -> u8 {
        let strikes: Vec<u8> = (1..=self.format.strikes).collect();
        strikes
            .choose(&mut ChaCha8Rng::seed_from_u64(seed))
            .copied()
            .unwrap_or(1)
    }

    pub fn withdraw(&mut self, id: DivisionEntryId) -> Result<(), ScoredError> {
        if self.closed {
            return Err(ScoredError::Closed);
        }
        let entrant = self
            .entrants
            .iter_mut()
            .find(|x| x.id == id)
            .ok_or(ScoredError::UnknownEntrant(id))?;
        entrant.withdrawn = true;
        Ok(())
    }

    /// In performance order.
    pub fn placings(&self) -> Vec<ScoredPlacing> {
        let resolution = self.resolution();
        self.entrants
            .iter()
            .map(|entrant| {
                let place = resolution.places.get(&entrant.id).copied();
                ScoredPlacing {
                    id: entrant.id,
                    total: self.main_total(entrant.id).unwrap_or(0),
                    place,
                    medal: place.and_then(Place::medal),
                }
            })
            .collect()
    }

    /// Always available, best first; drives the scoreboard. A withdrawn entrant who finished the
    /// main round keeps a rank, matching the result kept in `placings`; one left with
    /// `Place::Withdrawn` by a tie nobody settled has none and sits below the ranked.
    pub fn leaderboard(&self) -> Vec<LeaderboardRow> {
        let mut rows: Vec<LeaderboardRow> = self
            .entrants
            .iter()
            .map(|entrant| {
                let total = self.main_total(entrant.id).unwrap_or(0);
                let finished = self.finished_main(entrant.id);
                LeaderboardRow {
                    id: entrant.id,
                    rank: None,
                    total,
                    strikes_done: self.main_strikes_done(entrant.id),
                    strikes_total: self.format.strikes,
                    finished,
                    eliminated: finished && total == 0,
                    withdrawn: entrant.withdrawn,
                    in_reround: false,
                }
            })
            .collect();

        if self.main_complete() {
            let resolution = self.resolution();
            for row in &mut rows {
                let contested = resolution
                    .required
                    .iter()
                    .find(|r| r.entrants.contains(&row.id));
                row.in_reround = contested.is_some();
                row.rank = contested
                    .map(|r| r.contested_place)
                    .or_else(|| resolution.withdrawn_awaiting.get(&row.id).copied())
                    .or_else(|| match resolution.places.get(&row.id).copied() {
                        Some(Place::Eliminated | Place::Withdrawn) | None => None,
                        Some(place) => Some(place.sort_key()),
                    });
            }
        } else {
            let holds_rank = |row: &LeaderboardRow| {
                row.strikes_done > 0 && !row.eliminated && (!row.withdrawn || row.finished)
            };
            let totals: Vec<u32> = rows
                .iter()
                .filter(|row| holds_rank(row))
                .map(|row| row.total)
                .collect();
            for row in rows.iter_mut().filter(|row| holds_rank(row)) {
                let ahead = totals.iter().filter(|total| **total > row.total).count();
                row.rank = Some(ahead as u16 + 1);
            }
        }

        // Stable, so equal entrants stay in performance order.
        rows.sort_by_key(|row| {
            let tier = match (row.rank, row.strikes_done) {
                (Some(_), _) => 0u8,
                (None, 0) => 2,
                (None, _) => 1,
            };
            (tier, row.rank)
        });
        rows
    }

    fn entrant(&self, id: DivisionEntryId) -> Result<&ScoredEntrant, ScoredError> {
        self.entrants
            .iter()
            .find(|x| x.id == id)
            .ok_or(ScoredError::UnknownEntrant(id))
    }

    fn is_withdrawn(&self, id: DivisionEntryId) -> bool {
        self.entrants.iter().any(|x| x.id == id && x.withdrawn)
    }

    fn active_members(&self, members: &[DivisionEntryId]) -> Vec<DivisionEntryId> {
        members
            .iter()
            .copied()
            .filter(|id| !self.is_withdrawn(*id))
            .collect()
    }

    fn row(&self, id: DivisionEntryId, round_no: u16) -> Option<&ScoredRow> {
        self.rows
            .iter()
            .find(|r| r.entrant == id && r.round_no == round_no)
    }

    /// `None` if the entrant has no strike in that round.
    fn round_total(&self, id: DivisionEntryId, round_no: u16) -> Option<u32> {
        let row = self.row(id, round_no).filter(|r| !r.strikes.is_empty())?;
        Some(
            row.strikes
                .values()
                .fold(0u32, |total, strike| total.saturating_add(strike.points())),
        )
    }

    fn main_strikes_done(&self, id: DivisionEntryId) -> u8 {
        self.row(id, MAIN_ROUND)
            .map_or(0, |r| r.strikes.len() as u8)
    }

    fn finished_main(&self, id: DivisionEntryId) -> bool {
        self.main_strikes_done(id) >= self.format.strikes
    }

    /// Withdrawn entrants do not hold the main round up.
    fn main_complete(&self) -> bool {
        self.entrants
            .iter()
            .all(|x| x.withdrawn || self.finished_main(x.id))
    }

    /// Withdrawn participants do not hold a round up.
    fn round_complete(&self, round: &ScoredRound) -> bool {
        round
            .participants
            .iter()
            .all(|id| self.is_withdrawn(*id) || self.round_total(*id, round.round_no).is_some())
    }

    fn resolution(&self) -> Resolution {
        let mut out = Resolution::default();
        if !self.main_complete() {
            return out;
        }
        let mut ranked = Vec::new();
        for entrant in &self.entrants {
            if entrant.withdrawn && !self.finished_main(entrant.id) {
                out.places.insert(entrant.id, Place::Withdrawn);
            } else if self.main_total(entrant.id).unwrap_or(0) == 0 {
                out.places.insert(entrant.id, Place::Eliminated);
            } else {
                ranked.push(entrant.id);
            }
        }
        let by_total = best_first(&ranked, |id| self.main_total(id));
        self.resolve_groups(&by_total, 1, MAIN_ROUND, &mut out);
        out
    }

    fn resolve_groups(
        &self,
        groups: &[Vec<DivisionEntryId>],
        first_place: u16,
        after_round: u16,
        out: &mut Resolution,
    ) {
        let mut start = first_place;
        for group in groups {
            self.resolve(group, start, after_round, out);
            start += group.len() as u16;
        }
    }

    /// Places one group of equal entrants from `start`, using only rounds after `after_round`, so a
    /// tied re-round moves on to the next one. A result struck in a re-round counts even if the
    /// striker then withdraws, so such a round leaves the whole group unplaced until the active
    /// members have struck. Otherwise a member who withdrew with no re-round result can no longer
    /// strike, ranks below the others in the group and never holds a re-round up. A contested group
    /// with every member withdrawn and no re-round holding them gets `Place::Withdrawn`, no medal.
    fn resolve(
        &self,
        group: &[DivisionEntryId],
        start: u16,
        after_round: u16,
        out: &mut Resolution,
    ) {
        if let [only] = group {
            out.places.insert(*only, Place::Exact(start));
            return;
        }
        // Exactly two tied for third under `ShareTwoBronzes` are not contested: both hold bronze
        // whether they withdraw or not, as a result earned.
        let contested = start <= 2
            || (start == 3 && (self.tied_third == TiedThird::Reround || group.len() > 2));
        if !contested {
            let shared = if start == 3 {
                Place::SharedThird
            } else {
                Place::Exact(start)
            };
            share(group, shared, out);
            return;
        }

        let active = self.active_members(group);
        let round = self.rounds.iter().find(|r| {
            r.round_no > after_round
                && r.contested_place == Some(start)
                && r.participants.iter().all(|id| group.contains(id))
                && active.iter().all(|id| r.participants.contains(id))
        });
        let holds_withdrawn_result = round.is_some_and(|r| {
            r.participants
                .iter()
                .any(|id| self.is_withdrawn(*id) && self.round_total(*id, r.round_no).is_some())
        });
        if let Some(decided_by) = round.filter(|r| self.round_complete(r)) {
            let by_result = best_first(group, |id| self.round_total(id, decided_by.round_no));
            self.resolve_groups(&by_result, start, decided_by.round_no, out);
        } else if active.is_empty() {
            // Nobody is left to settle the tie: the prize stays unawarded and the group's places
            // stay used, so the next entrant keeps the place they earned.
            share(group, Place::Withdrawn, out);
        } else if holds_withdrawn_result {
            out.withdrawn_awaiting.extend(
                group
                    .iter()
                    .filter(|id| !active.contains(id))
                    .map(|id| (*id, start)),
            );
            out.required.push(RequiredReround {
                contested_place: start,
                entrants: active,
            });
        } else if active.len() < group.len() {
            let gone: Vec<DivisionEntryId> = group
                .iter()
                .copied()
                .filter(|id| self.is_withdrawn(*id))
                .collect();
            self.resolve_groups(&[active, gone], start, after_round, out);
        } else {
            out.required.push(RequiredReround {
                contested_place: start,
                entrants: active,
            });
        }
    }
}

fn share(group: &[DivisionEntryId], place: Place, out: &mut Resolution) {
    out.places.extend(group.iter().map(|id| (*id, place)));
}

/// Splits into groups of equal key, highest key first; each group keeps the given order.
fn best_first<K: Ord>(
    group: &[DivisionEntryId],
    key: impl Fn(DivisionEntryId) -> K,
) -> Vec<Vec<DivisionEntryId>> {
    let mut by_key: BTreeMap<Reverse<K>, Vec<DivisionEntryId>> = BTreeMap::new();
    for id in group {
        by_key.entry(Reverse(key(*id))).or_default().push(*id);
    }
    by_key.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(i: i64) -> DivisionEntryId {
        DivisionEntryId(i)
    }

    fn ids(n: i64) -> Vec<DivisionEntryId> {
        (1..=n).map(e).collect()
    }

    fn list(n: i64) -> ScoredList {
        ScoredList::from_order(
            ScoredFormat::five_strikes(),
            TiedThird::ShareTwoBronzes,
            &ids(n),
        )
    }

    fn five(l: &mut ScoredList, id: DivisionEntryId, points: [u32; 5]) {
        for (strike_no, pts) in (1u8..).zip(points) {
            l.set_strike(id, 1, strike_no, StrikeResult::Points(pts))
                .unwrap();
        }
    }

    fn one(l: &mut ScoredList, id: DivisionEntryId, round: u16, pts: u32) {
        l.set_strike(id, round, 1, StrikeResult::Points(pts))
            .unwrap();
    }

    fn fill(l: &mut ScoredList, totals: &[u32]) {
        for (i, total) in (1i64..).zip(totals) {
            five(l, e(i), [*total, 0, 0, 0, 0]);
        }
    }

    fn totals_list(totals: &[u32]) -> ScoredList {
        let mut l = list(totals.len() as i64);
        fill(&mut l, totals);
        l
    }

    fn reround_setting_list(totals: &[u32]) -> ScoredList {
        let mut l = ScoredList::from_order(
            ScoredFormat::five_strikes(),
            TiedThird::Reround,
            &ids(totals.len() as i64),
        );
        fill(&mut l, totals);
        l
    }

    fn placing_of(l: &ScoredList, id: DivisionEntryId) -> ScoredPlacing {
        l.placings().into_iter().find(|p| p.id == id).unwrap()
    }

    fn place_of(l: &ScoredList, id: DivisionEntryId) -> Place {
        placing_of(l, id).place.unwrap()
    }

    fn board_ids(l: &ScoredList) -> Vec<DivisionEntryId> {
        l.leaderboard().iter().map(|r| r.id).collect()
    }

    #[test]
    fn total_matches_legacy_example() {
        let mut l = list(1);
        five(&mut l, e(1), [6, 9, 12, 9, 3]);
        assert_eq!(l.main_total(e(1)), Some(39));
    }

    #[test]
    fn main_total_is_none_without_strikes() {
        let l = list(1);
        assert_eq!(l.main_total(e(1)), None);
        assert_eq!(l.main_total(e(9)), None);
    }

    #[test]
    fn strike_count_comes_from_the_format() {
        let mut l = ScoredList::new(
            ScoredFormat {
                strikes: 2,
                strike_names: vec![],
            },
            TiedThird::ShareTwoBronzes,
            &[e(1)],
            1,
        );
        assert_eq!(
            l.set_strike(e(1), 1, 3, StrikeResult::Points(3)),
            Err(ScoredError::BadStrike(3))
        );
        assert_eq!(
            l.set_strike(e(1), 1, 0, StrikeResult::Points(3)),
            Err(ScoredError::BadStrike(0))
        );
        assert_eq!(l.set_strike(e(1), 1, 2, StrikeResult::Points(3)), Ok(()));
        assert_eq!(l.leaderboard()[0].strikes_total, 2);
    }

    #[test]
    fn set_strike_refuses_unknown_entrant_and_round() {
        let mut l = list(1);
        assert_eq!(
            l.set_strike(e(9), 1, 1, StrikeResult::Points(3)),
            Err(ScoredError::UnknownEntrant(e(9)))
        );
        assert_eq!(
            l.set_strike(e(1), 2, 1, StrikeResult::Points(3)),
            Err(ScoredError::NoSuchRound(2))
        );
    }

    #[test]
    fn refusal_and_void_score_zero_and_are_kept() {
        let mut l = list(1);
        l.set_strike(e(1), 1, 1, StrikeResult::Points(3)).unwrap();
        l.set_strike(e(1), 1, 2, StrikeResult::Refused).unwrap();
        l.set_strike(e(1), 1, 3, StrikeResult::Void).unwrap();
        l.set_strike(e(1), 1, 4, StrikeResult::Points(3)).unwrap();
        l.set_strike(e(1), 1, 5, StrikeResult::Points(3)).unwrap();
        assert_eq!(l.main_total(e(1)), Some(9));
        let row = l.rows.iter().find(|r| r.entrant == e(1)).unwrap();
        assert_eq!(row.strikes.get(&2), Some(&StrikeResult::Refused));
        assert_eq!(row.strikes.get(&3), Some(&StrikeResult::Void));
    }

    #[test]
    fn zero_in_the_main_round_eliminates() {
        let l = totals_list(&[9, 0]);
        let first = placing_of(&l, e(1));
        assert_eq!(first.place, Some(Place::Exact(1)));
        assert_eq!(first.medal, Some(Medal::Gold));
        let second = placing_of(&l, e(2));
        assert_eq!(second.place, Some(Place::Eliminated));
        assert_eq!(second.medal, None);
        assert!(l.required_rerounds().is_empty());
    }

    #[test]
    fn two_zeros_are_eliminated_without_a_reround() {
        let l = totals_list(&[9, 0, 0]);
        assert_eq!(place_of(&l, e(2)), Place::Eliminated);
        assert_eq!(place_of(&l, e(3)), Place::Eliminated);
        assert!(l.required_rerounds().is_empty());
    }

    #[test]
    fn zero_is_judged_on_the_total_not_the_first_strike() {
        let mut l = list(1);
        five(&mut l, e(1), [0, 3, 0, 0, 0]);
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
    }

    #[test]
    fn nothing_is_placed_until_the_main_round_is_complete() {
        let mut l = list(2);
        five(&mut l, e(1), [40, 0, 0, 0, 0]);
        assert_eq!(placing_of(&l, e(1)).place, None);
        assert_eq!(placing_of(&l, e(1)).total, 40);
        assert_eq!(placing_of(&l, e(2)).total, 0);
        assert!(l.required_rerounds().is_empty());
    }

    #[test]
    fn ties_below_prizes_share_and_skip() {
        let l = totals_list(&[40, 30, 20, 10, 10, 5]);
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(place_of(&l, e(2)), Place::Exact(2));
        assert_eq!(place_of(&l, e(3)), Place::Exact(3));
        assert_eq!(placing_of(&l, e(3)).medal, Some(Medal::Bronze));
        assert_eq!(place_of(&l, e(4)), Place::Exact(4));
        assert_eq!(place_of(&l, e(5)), Place::Exact(4));
        assert_eq!(placing_of(&l, e(4)).medal, None);
        assert_eq!(place_of(&l, e(6)), Place::Exact(6));
        assert!(l.required_rerounds().is_empty());
    }

    #[test]
    fn tie_for_first_stays_open_until_a_reround_resolves_it() {
        let mut l = totals_list(&[40, 40, 20]);
        assert_eq!(
            l.required_rerounds(),
            vec![RequiredReround {
                contested_place: 1,
                entrants: vec![e(1), e(2)]
            }]
        );
        assert_eq!(l.placings()[0].place, None);
        assert_eq!(l.placings()[2].place, Some(Place::Exact(3)));
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(2), None)
            .unwrap();
        assert_eq!(
            l.rows
                .iter()
                .filter(|x| x.round_no == r)
                .map(|x| x.place_before)
                .collect::<Vec<_>>(),
            vec![Some(1), Some(1)]
        );
        one(&mut l, e(1), r, 3);
        one(&mut l, e(2), r, 1);
        assert!(l.required_rerounds().is_empty());
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(place_of(&l, e(2)), Place::Exact(2));
    }

    #[test]
    fn an_unfinished_reround_is_still_required() {
        let mut l = totals_list(&[40, 40]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 3);
        assert_eq!(l.required_rerounds().len(), 1);
        assert_eq!(placing_of(&l, e(1)).place, None);
    }

    #[test]
    fn a_reround_cannot_be_opened_twice_for_one_tie() {
        let mut l = totals_list(&[40, 40]);
        l.open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        assert_eq!(
            l.open_reround(1, ReroundBasis::DrawnStrike(1), None),
            Err(ScoredError::ReroundNotDue(1))
        );
        assert_eq!(l.rounds.len(), 2);
    }

    #[test]
    fn rerounds_repeat_without_limit() {
        let mut l = totals_list(&[40, 40]);
        let required = vec![RequiredReround {
            contested_place: 1,
            entrants: vec![e(1), e(2)],
        }];
        for round in 2..=5u16 {
            assert_eq!(l.required_rerounds(), required);
            let r = l
                .open_reround(1, ReroundBasis::DrawnStrike(1), None)
                .unwrap();
            assert_eq!(r, round);
            one(&mut l, e(1), r, 2);
            one(&mut l, e(2), r, 2);
            assert_eq!(l.required_rerounds(), required);
        }
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        assert_eq!(r, 6);
        one(&mut l, e(1), r, 0);
        one(&mut l, e(2), r, 3);
        assert!(l.required_rerounds().is_empty());
        assert_eq!(place_of(&l, e(2)), Place::Exact(1));
        // Zero in a re-round does not eliminate.
        assert_eq!(place_of(&l, e(1)), Place::Exact(2));
    }

    #[test]
    fn three_way_tie_resolves_in_stages() {
        let mut l = totals_list(&[40, 40, 40]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 6);
        one(&mut l, e(2), r, 3);
        one(&mut l, e(3), r, 3);
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(
            l.required_rerounds(),
            vec![RequiredReround {
                contested_place: 2,
                entrants: vec![e(2), e(3)]
            }]
        );
        let r = l
            .open_reround(2, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(2), r, 3);
        one(&mut l, e(3), r, 1);
        assert_eq!(place_of(&l, e(2)), Place::Exact(2));
        assert_eq!(place_of(&l, e(3)), Place::Exact(3));
        assert!(l.required_rerounds().is_empty());
    }

    #[test]
    fn rerounds_are_listed_lowest_place_first() {
        let l = totals_list(&[40, 40, 30, 30, 30]);
        assert_eq!(
            l.required_rerounds()
                .iter()
                .map(|r| r.contested_place)
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
    }

    #[test]
    fn two_tied_for_third_share_bronze_by_default() {
        let l = totals_list(&[40, 30, 20, 20, 10]);
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(place_of(&l, e(2)), Place::Exact(2));
        assert_eq!(place_of(&l, e(3)), Place::SharedThird);
        assert_eq!(place_of(&l, e(4)), Place::SharedThird);
        assert_eq!(placing_of(&l, e(3)).medal, Some(Medal::Bronze));
        assert_eq!(placing_of(&l, e(4)).medal, Some(Medal::Bronze));
        assert_eq!(place_of(&l, e(5)), Place::Exact(5));
        assert!(l.required_rerounds().is_empty());
    }

    #[test]
    fn tied_third_setting_can_force_a_reround() {
        let mut l = reround_setting_list(&[40, 30, 20, 20, 10]);
        assert_eq!(
            l.required_rerounds(),
            vec![RequiredReround {
                contested_place: 3,
                entrants: vec![e(3), e(4)]
            }]
        );
        assert_eq!(place_of(&l, e(5)), Place::Exact(5));
        let r = l
            .open_reround(3, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(3), r, 1);
        one(&mut l, e(4), r, 2);
        assert_eq!(place_of(&l, e(4)), Place::Exact(3));
        assert_eq!(placing_of(&l, e(4)).medal, Some(Medal::Bronze));
        assert_eq!(place_of(&l, e(3)), Place::Exact(4));
        assert_eq!(placing_of(&l, e(3)).medal, None);
    }

    #[test]
    fn three_tied_for_third_must_reround() {
        let mut l = totals_list(&[40, 30, 20, 20, 20]);
        assert_eq!(
            l.required_rerounds(),
            vec![RequiredReround {
                contested_place: 3,
                entrants: vec![e(3), e(4), e(5)]
            }]
        );
        let r = l
            .open_reround(3, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(3), r, 5);
        one(&mut l, e(4), r, 5);
        one(&mut l, e(5), r, 3);
        assert_eq!(place_of(&l, e(3)), Place::SharedThird);
        assert_eq!(place_of(&l, e(4)), Place::SharedThird);
        assert_eq!(place_of(&l, e(5)), Place::Exact(5));
        assert!(l.required_rerounds().is_empty());
    }

    #[test]
    fn reround_only_when_due() {
        let mut l = totals_list(&[40, 30, 20, 10, 10]);
        assert_eq!(
            l.open_reround(4, ReroundBasis::DrawnStrike(1), None),
            Err(ScoredError::ReroundNotDue(4))
        );
        // Not due while the main round is incomplete either.
        let mut open = list(2);
        five(&mut open, e(1), [3, 0, 0, 0, 0]);
        assert_eq!(
            open.open_reround(1, ReroundBasis::DrawnStrike(1), None),
            Err(ScoredError::ReroundNotDue(1))
        );
    }

    #[test]
    fn drawn_strike_must_exist_in_the_format() {
        let mut l = totals_list(&[40, 40]);
        assert_eq!(
            l.open_reround(1, ReroundBasis::DrawnStrike(6), None),
            Err(ScoredError::BadStrike(6))
        );
        assert_eq!(l.rounds.len(), 1);
    }

    #[test]
    fn chair_choice_of_limb_is_recorded() {
        let mut l = totals_list(&[40, 40]);
        let r = l
            .open_reround(1, ReroundBasis::ChairChoice(Limb::Hand), Some(3))
            .unwrap();
        let round = l.rounds.iter().find(|x| x.round_no == r).unwrap();
        assert_eq!(round.basis, Some(ReroundBasis::ChairChoice(Limb::Hand)));
        assert_eq!(round.target_boards, Some(3));
        assert_eq!(round.contested_place, Some(1));
        assert_eq!(round.participants, vec![e(1), e(2)]);
    }

    #[test]
    fn non_participant_cannot_score_in_a_reround() {
        let mut l = totals_list(&[40, 40, 20]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        assert_eq!(
            l.set_strike(e(3), r, 1, StrikeResult::Points(3)),
            Err(ScoredError::NotInRound {
                id: e(3),
                round_no: r
            })
        );
        // A re-round has one strike.
        assert_eq!(
            l.set_strike(e(1), r, 2, StrikeResult::Points(3)),
            Err(ScoredError::BadStrike(2))
        );
    }

    #[test]
    fn leaderboard_is_live_after_every_strike() {
        let mut l = list(3);
        l.set_strike(e(1), 1, 1, StrikeResult::Points(3)).unwrap();
        let b = l.leaderboard();
        assert_eq!(
            (b[0].id, b[0].rank, b[0].total, b[0].strikes_done),
            (e(1), Some(1), 3, 1)
        );
        assert_eq!(b[1].rank, None);
        l.set_strike(e(2), 1, 1, StrikeResult::Points(6)).unwrap();
        assert_eq!(l.leaderboard()[0].id, e(2));
        l.set_strike(e(3), 1, 1, StrikeResult::Points(6)).unwrap();
        let b = l.leaderboard();
        assert_eq!(
            (b[0].rank, b[1].rank, b[2].rank),
            (Some(1), Some(1), Some(3))
        );
    }

    #[test]
    fn leaderboard_keeps_waiting_entrants_last_in_performance_order() {
        let mut l = list(4);
        five(&mut l, e(3), [3, 0, 0, 0, 0]);
        l.set_strike(e(4), 1, 1, StrikeResult::Points(1)).unwrap();
        l.withdraw(e(4)).unwrap();
        assert_eq!(board_ids(&l), vec![e(3), e(4), e(1), e(2)]);
        let b = l.leaderboard();
        assert_eq!(b[0].rank, Some(1));
        assert!(b[0].finished);
        assert_eq!(b[1].rank, None);
        assert!(b[1].withdrawn);
        assert_eq!(b[2].rank, None);
        assert!(!b[2].finished);
    }

    #[test]
    fn leaderboard_marks_rerounds_and_finals() {
        let mut l = totals_list(&[40, 40, 20, 0]);
        let b = l.leaderboard();
        assert_eq!(
            b.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![e(1), e(2), e(3), e(4)]
        );
        assert_eq!(
            b.iter().map(|r| r.rank).collect::<Vec<_>>(),
            vec![Some(1), Some(1), Some(3), None]
        );
        assert_eq!(
            b.iter().map(|r| r.in_reround).collect::<Vec<_>>(),
            vec![true, true, false, false]
        );
        assert!(b[3].eliminated);
        assert!(b.iter().all(|r| r.finished && r.strikes_done == 5));
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 1);
        one(&mut l, e(2), r, 3);
        let b = l.leaderboard();
        assert_eq!(
            b.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![e(2), e(1), e(3), e(4)]
        );
        assert_eq!(
            b.iter().map(|r| r.rank).collect::<Vec<_>>(),
            vec![Some(1), Some(2), Some(3), None]
        );
        assert!(b.iter().all(|r| !r.in_reround));
    }

    #[test]
    fn correction_replaces_a_strike() {
        let mut l = totals_list(&[40, 30]);
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        l.set_strike(e(1), 1, 1, StrikeResult::Points(10)).unwrap();
        l.set_strike(e(1), 1, 1, StrikeResult::Points(20)).unwrap();
        let row = l.rows.iter().find(|r| r.entrant == e(1)).unwrap();
        assert_eq!(row.strikes.get(&1), Some(&StrikeResult::Points(20)));
        assert_eq!(l.main_total(e(1)), Some(20));
        assert_eq!(place_of(&l, e(2)), Place::Exact(1));
        assert_eq!(place_of(&l, e(1)), Place::Exact(2));
    }

    #[test]
    fn withdrawn_mid_round_gets_no_medal_and_blocks_nothing() {
        let mut l = list(3);
        l.set_strike(e(1), 1, 1, StrikeResult::Points(30)).unwrap();
        l.set_strike(e(1), 1, 2, StrikeResult::Points(30)).unwrap();
        l.withdraw(e(1)).unwrap();
        assert_eq!(
            l.set_strike(e(1), 1, 3, StrikeResult::Points(3)),
            Err(ScoredError::Withdrawn(e(1)))
        );
        five(&mut l, e(2), [9, 0, 0, 0, 0]);
        five(&mut l, e(3), [6, 0, 0, 0, 0]);
        let out = placing_of(&l, e(1));
        assert_eq!(out.place, Some(Place::Withdrawn));
        assert_eq!(out.medal, None);
        assert_eq!(out.total, 60);
        assert_eq!(place_of(&l, e(2)), Place::Exact(1));
        assert_eq!(place_of(&l, e(3)), Place::Exact(2));
        assert_eq!(board_ids(&l), vec![e(2), e(3), e(1)]);
        assert_eq!(l.withdraw(e(9)), Err(ScoredError::UnknownEntrant(e(9))));
    }

    #[test]
    fn withdrawn_finisher_keeps_the_result_earned() {
        let mut l = totals_list(&[40, 30, 0]);
        l.withdraw(e(1)).unwrap();
        l.withdraw(e(3)).unwrap();
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(placing_of(&l, e(1)).medal, Some(Medal::Gold));
        assert_eq!(place_of(&l, e(2)), Place::Exact(2));
        assert_eq!(place_of(&l, e(3)), Place::Eliminated);
        assert_eq!(l.leaderboard()[0].id, e(1));
        assert!(l.leaderboard()[0].withdrawn);
    }

    #[test]
    fn withdrawal_from_a_tie_leaves_no_reround_to_wait_for() {
        let mut l = totals_list(&[40, 40, 20]);
        l.withdraw(e(1)).unwrap();
        assert!(l.required_rerounds().is_empty());
        assert_eq!(place_of(&l, e(2)), Place::Exact(1));
        assert_eq!(place_of(&l, e(1)), Place::Exact(2));
        assert_eq!(place_of(&l, e(3)), Place::Exact(3));
    }

    #[test]
    fn withdrawal_from_a_three_way_tie_narrows_the_reround() {
        let mut l = totals_list(&[40, 40, 40]);
        l.withdraw(e(2)).unwrap();
        assert_eq!(
            l.required_rerounds(),
            vec![RequiredReround {
                contested_place: 1,
                entrants: vec![e(1), e(3)]
            }]
        );
        assert_eq!(place_of(&l, e(2)), Place::Exact(3));
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 1);
        one(&mut l, e(3), r, 2);
        assert_eq!(place_of(&l, e(3)), Place::Exact(1));
        assert_eq!(place_of(&l, e(1)), Place::Exact(2));
    }

    #[test]
    fn withdrawal_during_an_open_reround_lets_it_finish() {
        let mut l = totals_list(&[40, 40, 40]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 1);
        l.withdraw(e(2)).unwrap();
        assert_eq!(l.required_rerounds().len(), 1);
        one(&mut l, e(3), r, 2);
        assert!(l.required_rerounds().is_empty());
        assert_eq!(place_of(&l, e(3)), Place::Exact(1));
        assert_eq!(place_of(&l, e(1)), Place::Exact(2));
        assert_eq!(place_of(&l, e(2)), Place::Exact(3));
    }

    #[test]
    fn a_struck_result_holds_the_tie_open_after_withdrawal() {
        let mut l = totals_list(&[40, 40, 20]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 5);
        l.withdraw(e(1)).unwrap();

        let awaited = vec![RequiredReround {
            contested_place: 1,
            entrants: vec![e(2)],
        }];
        assert_eq!(l.required_rerounds(), awaited);
        assert_eq!(placing_of(&l, e(1)).place, None);
        assert_eq!(placing_of(&l, e(2)).place, None);
        assert_eq!(place_of(&l, e(3)), Place::Exact(3));
        assert_eq!(
            l.open_reround(1, ReroundBasis::DrawnStrike(1), None),
            Err(ScoredError::ReroundNotDue(1))
        );
        let b = l.leaderboard();
        assert_eq!(
            b.iter().map(|x| (x.id, x.rank)).collect::<Vec<_>>(),
            vec![(e(1), Some(1)), (e(2), Some(1)), (e(3), Some(3))]
        );
        assert_eq!(
            b.iter().map(|x| x.in_reround).collect::<Vec<_>>(),
            vec![false, true, false]
        );

        one(&mut l, e(2), r, 1);
        assert!(l.required_rerounds().is_empty());
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(placing_of(&l, e(1)).medal, Some(Medal::Gold));
        assert_eq!(place_of(&l, e(2)), Place::Exact(2));

        // A correction by the remaining striker follows the strikes, not an earlier narrowing.
        one(&mut l, e(2), r, 7);
        assert_eq!(place_of(&l, e(2)), Place::Exact(1));
        assert_eq!(place_of(&l, e(1)), Place::Exact(2));
    }

    #[test]
    fn a_struck_result_holds_a_three_way_tie_open_after_withdrawal() {
        let mut l = totals_list(&[40, 40, 40]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 3);
        one(&mut l, e(2), r, 9);
        l.withdraw(e(2)).unwrap();

        let awaited = vec![RequiredReround {
            contested_place: 1,
            entrants: vec![e(1), e(3)],
        }];
        assert_eq!(l.required_rerounds(), awaited);
        for placing in l.placings() {
            assert_eq!((placing.place, placing.medal), (None, None));
        }

        one(&mut l, e(3), r, 1);
        assert!(l.required_rerounds().is_empty());
        assert_eq!(place_of(&l, e(2)), Place::Exact(1));
        assert_eq!(place_of(&l, e(1)), Place::Exact(2));
        assert_eq!(place_of(&l, e(3)), Place::Exact(3));
        assert_eq!(board_ids(&l), vec![e(2), e(1), e(3)]);
    }

    #[test]
    fn a_struck_result_holds_the_tie_while_a_silent_withdrawal_stays_below() {
        let mut l = totals_list(&[40, 40, 40]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 2);
        l.withdraw(e(1)).unwrap();
        l.withdraw(e(2)).unwrap();
        assert_eq!(
            l.required_rerounds(),
            vec![RequiredReround {
                contested_place: 1,
                entrants: vec![e(3)]
            }]
        );
        assert_eq!(placing_of(&l, e(2)).place, None);

        one(&mut l, e(3), r, 5);
        assert_eq!(place_of(&l, e(3)), Place::Exact(1));
        assert_eq!(place_of(&l, e(1)), Place::Exact(2));
        assert_eq!(place_of(&l, e(2)), Place::Exact(3));
    }

    #[test]
    fn a_struck_result_stands_when_the_last_striker_withdraws_too() {
        let mut l = totals_list(&[40, 40]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(2), r, 5);
        l.withdraw(e(2)).unwrap();
        l.withdraw(e(1)).unwrap();
        assert!(l.required_rerounds().is_empty());
        assert_eq!(place_of(&l, e(2)), Place::Exact(1));
        assert_eq!(place_of(&l, e(1)), Place::Exact(2));
    }

    #[test]
    fn withdrawal_after_winning_a_reround_keeps_the_place() {
        let mut l = totals_list(&[40, 40]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 3);
        one(&mut l, e(2), r, 1);
        l.withdraw(e(1)).unwrap();
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(place_of(&l, e(2)), Place::Exact(2));
    }

    fn medal_of(l: &ScoredList, id: DivisionEntryId) -> Option<Medal> {
        placing_of(l, id).medal
    }

    fn withdrawn_from(mut l: ScoredList, who: &[i64]) -> ScoredList {
        for id in who {
            l.withdraw(e(*id)).unwrap();
        }
        l
    }

    #[test]
    fn two_withdrawn_tied_for_first_get_no_gold_and_third_keeps_bronze() {
        let l = withdrawn_from(totals_list(&[40, 40, 30]), &[1, 2]);
        assert!(l.required_rerounds().is_empty());
        for id in [e(1), e(2)] {
            assert_eq!(place_of(&l, id), Place::Withdrawn);
            assert_eq!(medal_of(&l, id), None);
        }
        assert_eq!(place_of(&l, e(3)), Place::Exact(3));
        assert_eq!(medal_of(&l, e(3)), Some(Medal::Bronze));

        let board = l.leaderboard();
        assert_eq!(board[0].id, e(3));
        assert_eq!(board[0].rank, Some(3));
        for row in &board[1..] {
            assert_eq!(row.rank, None);
            assert!(row.withdrawn);
            assert!(!row.in_reround);
            assert_eq!(row.total, 40);
        }
    }

    #[test]
    fn three_withdrawn_tied_for_first_leave_the_next_at_fourth() {
        let l = withdrawn_from(totals_list(&[40, 40, 40, 30]), &[1, 2, 3]);
        assert!(l.required_rerounds().is_empty());
        for id in [e(1), e(2), e(3)] {
            assert_eq!(place_of(&l, id), Place::Withdrawn);
        }
        assert_eq!(place_of(&l, e(4)), Place::Exact(4));
        assert_eq!(medal_of(&l, e(4)), None);
    }

    #[test]
    fn two_withdrawn_tied_for_second_get_no_silver() {
        let l = withdrawn_from(totals_list(&[50, 40, 40, 30]), &[2, 3]);
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(medal_of(&l, e(1)), Some(Medal::Gold));
        assert_eq!(place_of(&l, e(2)), Place::Withdrawn);
        assert_eq!(place_of(&l, e(3)), Place::Withdrawn);
        assert_eq!(place_of(&l, e(4)), Place::Exact(4));
    }

    #[test]
    fn three_withdrawn_tied_for_third_get_no_bronze() {
        let l = withdrawn_from(totals_list(&[50, 45, 40, 40, 40, 30]), &[3, 4, 5]);
        for id in [e(3), e(4), e(5)] {
            assert_eq!(place_of(&l, id), Place::Withdrawn);
            assert_eq!(medal_of(&l, id), None);
        }
        assert_eq!(place_of(&l, e(6)), Place::Exact(6));
    }

    #[test]
    fn two_withdrawn_tied_for_third_are_decided_by_the_setting() {
        let shared = withdrawn_from(totals_list(&[50, 45, 40, 40, 30]), &[3, 4]);
        for id in [e(3), e(4)] {
            assert_eq!(place_of(&shared, id), Place::SharedThird);
            assert_eq!(medal_of(&shared, id), Some(Medal::Bronze));
        }
        assert_eq!(place_of(&shared, e(5)), Place::Exact(5));

        let contested = withdrawn_from(reround_setting_list(&[50, 45, 40, 40, 30]), &[3, 4]);
        assert!(contested.required_rerounds().is_empty());
        for id in [e(3), e(4)] {
            assert_eq!(place_of(&contested, id), Place::Withdrawn);
            assert_eq!(medal_of(&contested, id), None);
        }
        assert_eq!(place_of(&contested, e(5)), Place::Exact(5));
    }

    #[test]
    fn a_lone_active_entrant_leaves_the_withdrawn_of_a_tie_without_the_next_prize() {
        let l = withdrawn_from(totals_list(&[40, 40, 40, 30]), &[2, 3]);
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(place_of(&l, e(2)), Place::Withdrawn);
        assert_eq!(place_of(&l, e(3)), Place::Withdrawn);
        assert_eq!(place_of(&l, e(4)), Place::Exact(4));
    }

    #[test]
    fn a_lone_withdrawn_finisher_keeps_the_gold() {
        let l = withdrawn_from(totals_list(&[50, 40]), &[1]);
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(medal_of(&l, e(1)), Some(Medal::Gold));
        assert_eq!(l.leaderboard()[0].rank, Some(1));
    }

    #[test]
    fn everyone_withdrawn_from_a_reround_without_striking_gets_no_medal() {
        let mut l = totals_list(&[40, 40, 30]);
        l.open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        let l = withdrawn_from(l, &[1, 2]);
        assert!(l.required_rerounds().is_empty());
        assert_eq!(place_of(&l, e(1)), Place::Withdrawn);
        assert_eq!(place_of(&l, e(2)), Place::Withdrawn);
        assert_eq!(place_of(&l, e(3)), Place::Exact(3));
    }

    #[test]
    fn a_completed_reround_still_decides_a_group_that_withdraws_after_it() {
        let mut l = totals_list(&[40, 40]);
        let r = l
            .open_reround(1, ReroundBasis::DrawnStrike(1), None)
            .unwrap();
        one(&mut l, e(1), r, 3);
        one(&mut l, e(2), r, 1);
        let l = withdrawn_from(l, &[1, 2]);
        assert_eq!(place_of(&l, e(1)), Place::Exact(1));
        assert_eq!(place_of(&l, e(2)), Place::Exact(2));
    }

    #[test]
    fn order_is_a_seeded_permutation() {
        let format = ScoredFormat::five_strikes();
        let build =
            |seed| ScoredList::new(format.clone(), TiedThird::ShareTwoBronzes, &ids(20), seed);
        assert_eq!(build(7).entrants, build(7).entrants);
        assert_ne!(build(7).entrants, build(8).entrants);
        let mut orders: Vec<u16> = build(7).entrants.iter().map(|x| x.order).collect();
        orders.sort_unstable();
        assert_eq!(orders, (1..=20).collect::<Vec<u16>>());
        let mut seen: Vec<DivisionEntryId> = build(7).entrants.iter().map(|x| x.id).collect();
        seen.sort_unstable();
        assert_eq!(seen, ids(20));

        let given = [e(3), e(1), e(2)];
        let kept = ScoredList::from_order(format.clone(), TiedThird::Reround, &given);
        assert_eq!(
            kept.entrants
                .iter()
                .map(|x| (x.id, x.order))
                .collect::<Vec<_>>(),
            vec![(e(3), 1), (e(1), 2), (e(2), 3)]
        );
        assert_eq!(kept.rounds.len(), 1);
        assert_eq!(kept.rounds[0].round_no, 1);
        assert_eq!(kept.rounds[0].contested_place, None);
        assert_eq!(kept.rounds[0].participants, given.to_vec());
    }

    #[test]
    fn reround_strike_draw_is_seeded_and_covers_the_format() {
        let l = list(2);
        assert_eq!(l.draw_reround_strike(5), l.draw_reround_strike(5));
        let mut drawn: Vec<u8> = (0..200).map(|seed| l.draw_reround_strike(seed)).collect();
        drawn.sort_unstable();
        drawn.dedup();
        assert_eq!(drawn, vec![1, 2, 3, 4, 5]);
    }
}
