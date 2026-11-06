//! Festival tul format: one large group, one bracket, with parts of up to four inside it.
//!
//! With `k` parts and `m` the smallest round with `2^m >= k`, the bracket has depth `m + 2`. Rounds
//! up to `m` are the main bracket. A part fills the subtree under its root `(m, pos)`: four entry
//! slots, its semifinals in round `m + 2`, its final in round `m + 1`, its winner in the root. With
//! one part, `m = 0`: the part's final decides the category and there is no main bracket.
//!
//! A late entrant who finds every seat taken once bouts are played can make a part of five: the
//! bracket grows a round, and every other part's seats stay in round `m + 2` with empty slots below.

use rand::seq::IndexedRandom;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use super::draw::{
    check_entrants, grouped_order, move_seeded_pair, pair_order, place_spread_layout, DrawEntrant,
    Drawn,
};
use super::tul_meeting::{TulCountChange, TulCountScope};
use super::{BoutKey, Bracket, BracketError, ManualSeed, Outcome, Slot, SlotRef};
use crate::DivisionEntryId;

const PART_SLOTS: usize = 4;
/// A part's four seats sit this many rounds below its root.
const SEATS_BELOW_ROOT: u8 = 2;

/// Two semifinals of a part, red first, as they sit on its four entry slots.
type PartSeats<'a> = [[Option<&'a DrawEntrant>; 2]; 2];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FestivalLayout {
    pub main_round: u8,
    /// `roots[i]` is the slot `(main_round, pos)` holding the winner of part `i + 1`.
    pub roots: Vec<SlotRef>,
}

/// A part with nobody left in it keeps its number and is listed empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FestivalPart {
    pub no: u16,
    pub root: SlotRef,
    /// Derived from the slots under `root`, top to bottom, so bracket edits stay consistent.
    pub entrants: Vec<DivisionEntryId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FestivalMedal {
    pub part: u16,
    pub entrant: DivisionEntryId,
}

/// `ceil(n / 4)` parts as even as possible, the larger ones first: 18 gives 4, 4, 4, 3, 3.
pub fn festival_part_sizes(n: usize) -> Vec<usize> {
    let parts = n.div_ceil(PART_SLOTS);
    (0..parts)
        .map(|part| n / parts + usize::from(part < n % parts))
        .collect()
}

/// Same inputs and seed give an identical result. The second value holds the draw numbers `1..=n`
/// in bracket order.
pub fn draw_festival(entrants: &[DrawEntrant], seed: u64) -> Result<Drawn, BracketError> {
    check_entrants(entrants)?;
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let sizes = festival_part_sizes(entrants.len());
    let main_round = Bracket::size_for(sizes.len());
    let depth = main_round + SEATS_BELOW_ROOT;
    let roots = part_roots(sizes.len(), main_round);

    let mut parts = deal(grouped_order(entrants, &mut rng), &sizes);
    move_bottom_to_last_root(&mut parts, &roots);

    let mut layout = vec![None; 1usize << depth];
    for (members, root) in parts.iter().zip(&roots) {
        let seats = part_seats(members, &mut rng).into_iter().flatten();
        let first = root.position as usize * PART_SLOTS;
        if let Some(part_slots) = layout.get_mut(first..first + PART_SLOTS) {
            for (slot, seat) in part_slots.iter_mut().zip(seats) {
                *slot = seat;
            }
        }
    }

    let capacity = sizes.len() * PART_SLOTS;
    let mut drawn = place_spread_layout(entrants, depth, &layout, capacity, seed)?;
    drawn.0.festival = Some(FestivalLayout { main_round, roots });
    Ok(drawn)
}

/// The spread draw's pairing over the main slots, part `j` in the place of `S[j]`: pairs
/// `(j, j + 2^(m-1))` at `pair_order` positions, red first, so no bye meets a bye.
fn part_roots(parts: usize, main_round: u8) -> Vec<SlotRef> {
    let Some(above_pairs) = main_round.checked_sub(1) else {
        return vec![SlotRef {
            round: 0,
            position: 0,
        }];
    };
    let pairs = 1u32 << above_pairs;
    (0..parts as u32)
        .zip(pair_order(pairs).into_iter().cycle())
        .map(|(j, pair)| SlotRef {
            round: main_round,
            position: 2 * pair + j / pairs,
        })
        .collect()
}

/// Round-robin over the parts, each up to its size, so same-key entrants spread over parts.
fn deal<T: Clone>(order: Vec<T>, sizes: &[usize]) -> Vec<Vec<T>> {
    let mut parts: Vec<Vec<T>> = vec![Vec::with_capacity(PART_SLOTS); sizes.len()];
    let mut order = order.into_iter();
    for seat in 0..PART_SLOTS {
        for (part, size) in parts.iter_mut().zip(sizes) {
            if seat < *size {
                part.extend(order.next());
            }
        }
    }
    parts
}

/// `S` puts Top first, so it is dealt to part 1 at root 0 already. Bottom trades places with a
/// member dealt in the same turn, which is its nearest neighbour in `S` of the target part.
fn move_bottom_to_last_root(parts: &mut [Vec<&DrawEntrant>], roots: &[SlotRef]) {
    let bottom = parts.iter().enumerate().find_map(|(part, members)| {
        let seat = members
            .iter()
            .position(|e| e.seed == Some(ManualSeed::Bottom))?;
        Some((part, seat))
    });
    let target = (0..roots.len()).max_by_key(|&part| roots.get(part).map(|r| r.position));
    let (Some((part, seat)), Some(target)) = (bottom, target) else {
        return;
    };
    if part != target {
        let target_seat = seat.min(parts[target].len() - 1);
        let (seeded, moved) = (parts[part][seat], parts[target][target_seat]);
        parts[part][seat] = moved;
        parts[target][target_seat] = seeded;
    }
}

/// Members `[a, b, c, d]` in dealt order: semifinals `(a, c)` and `(b, d)`, so neighbours in `S` are
/// apart. A part of 3 has one member go straight to the final; a part of 2 has both. Top takes the
/// top slot and Bottom the bottom slot.
fn part_seats<'a>(members: &[&'a DrawEntrant], rng: &mut ChaCha8Rng) -> PartSeats<'a> {
    let at = |i: usize| members.get(i).copied();
    let mut seats = if members.len() == 3 {
        let straight = pick_straight(members, rng);
        let mut others = (0..3).filter(|&i| i != straight).map(at);
        [
            [others.next().flatten(), others.next().flatten()],
            [at(straight), None],
        ]
    } else if at(0).zip(at(2)).is_some_and(both_seeded) {
        // One part, Top's group of two: `c` is Bottom. Trading it with `d`, who is not in Top's
        // group, parts the seeds and pairs no two of that group.
        [[at(0), at(3)], [at(1), at(2)]]
    } else {
        [[at(0), at(2)], [at(1), at(3)]]
    };
    move_seeded_pair(&mut seats, ManualSeed::Top, 0, 0);
    move_seeded_pair(&mut seats, ManualSeed::Bottom, 1, 1);
    seats
}

/// `part_seats` for a re-laid part, with no rng: a part of 3 sends its last member to the final.
fn relaid_seats(members: &[DivisionEntryId]) -> [Option<DivisionEntryId>; PART_SLOTS] {
    let at = |i: usize| members.get(i).copied();
    if members.len() == 3 {
        [at(0), at(1), at(2), None]
    } else {
        [at(0), at(2), at(1), at(3)]
    }
}

fn both_seeded((a, b): (&DrawEntrant, &DrawEntrant)) -> bool {
    a.seed.is_some() && b.seed.is_some()
}

/// The rng's pick, kept away from outcomes the draw rules out: with both manual seeds in the part
/// one of them goes straight, so they stay in different semifinals; and the two who remain do not
/// share a key if another pick avoids it.
fn pick_straight(members: &[&DrawEntrant], rng: &mut ChaCha8Rng) -> usize {
    let is_seeded = |&i: &usize| members.get(i).is_some_and(|e| e.seed.is_some());
    let seeded: Vec<usize> = (0..members.len()).filter(is_seeded).collect();
    let candidates: Vec<usize> = if seeded.len() == 2 {
        seeded
    } else {
        (0..members.len()).collect()
    };
    let separates = |&&straight: &&usize| {
        let mut keys = (0..members.len())
            .filter(|&i| i != straight)
            .filter_map(|i| members.get(i).map(|e| e.key.as_ref()));
        let (first, second) = (keys.next().flatten(), keys.next().flatten());
        first.is_none() || first != second
    };
    let separated: Vec<usize> = candidates.iter().filter(separates).copied().collect();
    let pool = if separated.is_empty() {
        &candidates
    } else {
        &separated
    };
    pool.choose(rng).copied().unwrap_or(0)
}

impl Bracket {
    /// Empty for a standard bracket.
    pub fn festival_parts(&self) -> Vec<FestivalPart> {
        let Some(layout) = &self.festival else {
            return Vec::new();
        };
        layout
            .roots
            .iter()
            .zip(1u16..)
            .map(|(&root, no)| FestivalPart {
                no,
                root,
                entrants: self.part_entrants(root),
            })
            .collect()
    }

    /// Which part a bout belongs to, for the UI to highlight; `None` for a main-bracket bout,
    /// `ThirdPlace` or a standard bracket.
    pub fn bout_part(&self, key: BoutKey) -> Option<u16> {
        let layout = self.festival.as_ref()?;
        let BoutKey::Main { round, pair } = key else {
            return None;
        };
        if round <= layout.main_round || round > self.depth {
            return None;
        }
        let root = pair >> (round - layout.main_round - 1);
        let index = layout.roots.iter().position(|r| r.position == root)?;
        u16::try_from(index + 1).ok()
    }

    /// Members of finished parts, in part order: the part's final is decided, or a lone member has
    /// walked over to the root. A member with `Outcome::Withdrawn` inside the part gets none; a part
    /// winner who withdraws later in the main bracket keeps the medal earned (ruling P32).
    pub fn festival_medals(&self) -> Vec<FestivalMedal> {
        self.festival_parts()
            .into_iter()
            .filter(|part| {
                self.slot(part.root)
                    .is_ok_and(|top| top.entrant.is_some() || top.outcome == Outcome::Vacant)
            })
            .flat_map(|part| {
                let no = part.no;
                part.entrants
                    .into_iter()
                    .map(move |entrant| FestivalMedal { part: no, entrant })
            })
            .filter(|medal| !self.withdrew_in_part(medal.entrant))
            .collect()
    }

    /// The smallest part with a free seat, the earlier part on equal sizes; a new part opens only
    /// when every part is full. Inside a part a semifinal with nobody in it comes first, so a second
    /// member meets the first in the part's final, as `draw_festival` seats a part of two. A seat a
    /// played bout refuses gives way to the next choice. With
    /// every main slot taken: while nothing is played the whole bracket is laid anew for one more
    /// entrant; once bouts are played an unplayed entrant is pushed down inside the smallest part
    /// that has one, which then holds one more; if nobody is free, `NoLateEntryPoint`.
    pub(super) fn add_festival_entrant(
        &mut self,
        e: DivisionEntryId,
    ) -> Result<SlotRef, BracketError> {
        let parts = self.festival_parts();
        let main_round = self.festival.as_ref().map_or(0, |f| f.main_round);
        let mut seats = self.free_slots_in_round(main_round + SEATS_BELOW_ROOT);
        seats.sort_by_key(|seat| {
            let (size, no) = parts
                .iter()
                .find(|part| part.root.position == seat.position >> SEATS_BELOW_ROOT)
                .map_or((usize::MAX, 0), |part| (part.entrants.len(), part.no));
            (size, no, self.subtree_live(seat.sibling()))
        });
        if let Some(seat) = self.take_first_seat(seats, e)? {
            return Ok(seat);
        }
        let settled = self
            .slots
            .iter()
            .flatten()
            .any(|slot| matches!(slot.outcome, Outcome::Withdrawn | Outcome::Vacant));
        if self.has_played_bouts() || settled {
            let mut sites = self.push_down_sites();
            sites.sort_by_key(|site| {
                let root = site.position >> site.round.saturating_sub(main_round);
                let size = parts
                    .iter()
                    .find(|part| part.root.position == root)
                    .map_or(usize::MAX, |part| part.entrants.len());
                (size, site.round, site.position)
            });
            self.push_down_at_first_of(sites, e)
        } else {
            self.lay_festival_anew(e)
        }
    }

    /// The members in part order with `e` last, dealt as `draw_festival` deals over the part sizes
    /// and main round of one more entrant. No rng, and the numbers come out canonical. The manual
    /// seeds are not stored on a bracket, so they are not looked for here.
    fn lay_festival_anew(&mut self, e: DivisionEntryId) -> Result<SlotRef, BracketError> {
        let mut order: Vec<DivisionEntryId> = self
            .festival_parts()
            .into_iter()
            .flat_map(|part| part.entrants)
            .collect();
        order.push(e);
        let sizes = festival_part_sizes(order.len());
        let main_round = Bracket::size_for(sizes.len());
        let roots = part_roots(sizes.len(), main_round);
        let round = main_round + SEATS_BELOW_ROOT;

        let mut next = Bracket::empty(round);
        for (members, root) in deal(order, &sizes).iter().zip(&roots) {
            let first = root.position << SEATS_BELOW_ROOT;
            for (position, seat) in (first..).zip(relaid_seats(members)) {
                let slot = Slot {
                    entrant: seat,
                    outcome: Outcome::None,
                };
                next.set_slot(SlotRef { round, position }, slot);
            }
        }
        next.festival = Some(FestivalLayout { main_round, roots });
        next.tul_changes = self.tul_changes_after_laying_anew(main_round);
        next.derive_walkovers();
        next.sync_bouts();
        if self.third_place.is_some() {
            // Only `NoSemifinals` can come back: the division asks again on the next late entrant.
            let _ = next.set_third_place_match(true);
        }
        let seat = next
            .start_slot_of(e)
            .ok_or(BracketError::UnknownEntrant(e))?;
        *self = next;
        Ok(seat)
    }

    /// As in a redraw the pair a bout row names is gone. A main round keeps its meaning, counted from
    /// the final. A part's round moves with the part, so a row for the part semifinals still means
    /// them.
    fn tul_changes_after_laying_anew(&self, new_main_round: u8) -> Vec<TulCountChange> {
        let old_main_round = self.festival.as_ref().map_or(0, |f| f.main_round);
        self.tul_changes
            .iter()
            .filter(|change| !matches!(change.scope, TulCountScope::Bout(_)))
            .cloned()
            .map(|mut change| {
                if let TulCountScope::Round(round) = change.scope {
                    if round > old_main_round {
                        let moved = round + new_main_round - old_main_round;
                        change.scope = TulCountScope::Round(moved);
                    }
                }
                change
            })
            .collect()
    }

    /// An edit can bring an entrant under a main slot no part holds yet; it opens the next part, so
    /// every entrant stays in exactly one part and the existing numbers do not move.
    pub(super) fn claim_festival_roots(&mut self) {
        let Some(layout) = &self.festival else {
            return;
        };
        let round = layout.main_round;
        let opened: Vec<SlotRef> = (0..1u32 << round)
            .map(|position| SlotRef { round, position })
            .filter(|&r| !layout.roots.contains(&r) && self.subtree_live(r))
            .collect();
        if let Some(layout) = &mut self.festival {
            layout.roots.extend(opened);
        }
    }

    fn part_entrants(&self, root: SlotRef) -> Vec<DivisionEntryId> {
        let mut members = Vec::new();
        self.collect_starting_entrants(root, &mut members);
        members
    }

    /// Top to bottom, whatever round each one started in.
    fn collect_starting_entrants(&self, r: SlotRef, members: &mut Vec<DivisionEntryId>) {
        let Ok(slot) = self.slot(r) else {
            return;
        };
        match slot.entrant {
            Some(entrant) if !self.is_copy(r) => members.push(entrant),
            _ => {
                for child in r.children() {
                    self.collect_starting_entrants(child, members);
                }
            }
        }
    }

    /// A slot of the part itself, below its root (ruling P32): at the root and above the part is
    /// already won.
    fn withdrew_in_part(&self, entrant: DivisionEntryId) -> bool {
        let main_round = self.festival.as_ref().map_or(0, |f| f.main_round);
        self.all_slots().any(|r| {
            r.round > main_round
                && self.holds(r, entrant)
                && self
                    .slot(r)
                    .is_ok_and(|slot| slot.outcome == Outcome::Withdrawn)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::bracket::places::{places, Place};
    use crate::bracket::{draw, BoutPosition, DrawReport, RoundStage};
    use crate::{
        Date, DivisionEntryId, DrawMode, MatchKey, Side, TimeOfDay, Timestamp, TulsPerMeeting,
        WinMethod,
    };

    fn id(i: i64) -> DivisionEntryId {
        DivisionEntryId(i)
    }

    fn ent(i: i64, key: Option<&str>) -> DrawEntrant {
        DrawEntrant {
            id: id(i),
            key: key.map(MatchKey::of),
            seed: None,
        }
    }

    fn field(n: i64) -> Vec<DrawEntrant> {
        (1..=n).map(|i| ent(i, None)).collect()
    }

    fn clubs(first: i64, second: i64) -> Vec<DrawEntrant> {
        (1..=first)
            .map(|i| ent(i, Some("a")))
            .chain((1..=second).map(|i| ent(first + i, Some("b"))))
            .collect()
    }

    fn drawn(n: i64) -> Bracket {
        draw_festival(&field(n), 7).unwrap().0
    }

    fn s(round: u8, position: u32) -> SlotRef {
        SlotRef { round, position }
    }

    fn pair(round: u8, pair: u32) -> BoutKey {
        BoutKey::Main { round, pair }
    }

    fn pending_by_round(b: &Bracket) -> BTreeMap<u8, usize> {
        let mut by_round = BTreeMap::new();
        for key in b.pending_bouts() {
            if let BoutKey::Main { round, .. } = key {
                *by_round.entry(round).or_default() += 1;
            }
        }
        by_round
    }

    fn sizes(b: &Bracket) -> Vec<usize> {
        b.festival_parts()
            .iter()
            .map(|part| part.entrants.len())
            .collect()
    }

    fn count(table: &BTreeMap<DivisionEntryId, Place>, place: Place) -> usize {
        table.values().filter(|&&p| p == place).count()
    }

    /// What `festival_medals` must give, read from the part finals alone.
    fn medals_of_finished_parts(b: &Bracket) -> Vec<FestivalMedal> {
        let main_round = b.festival.as_ref().unwrap().main_round;
        b.festival_parts()
            .into_iter()
            .filter(|part| {
                let last = pair(main_round + 1, part.root.position);
                part.entrants.len() == 1 || b.bout(last).is_ok_and(|bout| bout.winner.is_some())
            })
            .flat_map(|part| {
                let no = part.no;
                part.entrants
                    .into_iter()
                    .map(move |entrant| FestivalMedal { part: no, entrant })
            })
            .collect()
    }

    /// Plays the whole bracket with `decide`, winners alternating, checking medals at each step.
    fn play_out(mut b: Bracket) -> Bracket {
        let n = b.entrants().len();
        assert_eq!(b.festival_medals(), medals_of_finished_parts(&b));
        let mut decisive = b
            .bouts
            .values()
            .filter(|bout| bout.winner.is_some())
            .count();
        while let Some(&key) = b.pending_bouts().first() {
            let side = if decisive % 2 == 0 {
                Side::Red
            } else {
                Side::Blue
            };
            b.decide(key, side, WinMethod::ManualEntry).unwrap();
            decisive += 1;
            assert_eq!(b.festival_medals(), medals_of_finished_parts(&b));
        }
        assert_eq!(decisive, n - 1, "n = {n}");
        assert_eq!(b.festival_medals().len(), n, "n = {n}");
        b
    }

    /// The checks every size shares; returns the bracket played out.
    fn check_size(
        n: i64,
        part_sizes: &[usize],
        depth: u8,
        pending: &[(u8, usize)],
    ) -> (Bracket, Bracket) {
        let fresh = drawn(n);
        assert_eq!(sizes(&fresh), part_sizes, "n = {n}");
        assert_eq!(fresh.depth, depth, "n = {n}");
        assert_eq!(
            pending_by_round(&fresh),
            pending.iter().copied().collect(),
            "n = {n}"
        );
        let mut members: Vec<DivisionEntryId> = fresh
            .festival_parts()
            .into_iter()
            .flat_map(|part| part.entrants)
            .collect();
        members.sort_unstable();
        assert_eq!(members, (1..=n).map(id).collect::<Vec<_>>(), "n = {n}");
        let played = play_out(fresh.clone());
        assert_eq!(places(&played).len(), n as usize, "n = {n}");
        (fresh, played)
    }

    // --- Sizes ---

    #[test]
    fn part_sizes() {
        let cases: [(usize, &[usize]); 11] = [
            (0, &[]),
            (1, &[1]),
            (2, &[2]),
            (3, &[3]),
            (4, &[4]),
            (5, &[3, 2]),
            (8, &[4, 4]),
            (16, &[4, 4, 4, 4]),
            (18, &[4, 4, 4, 3, 3]),
            (19, &[4, 4, 4, 4, 3]),
            (21, &[4, 4, 4, 3, 3, 3]),
        ];
        for (n, expected) in cases {
            assert_eq!(festival_part_sizes(n), expected, "n = {n}");
        }
    }

    // --- Whole brackets ---

    #[test]
    fn one_entrant_walks_over_to_the_top() {
        let (fresh, played) = check_size(1, &[1], 2, &[]);
        assert_eq!(fresh.slot(s(0, 0)).unwrap().entrant, Some(id(1)));
        assert_eq!(places(&played)[&id(1)], Place::Exact(1));
        assert_eq!(
            played.festival_medals(),
            vec![FestivalMedal {
                part: 1,
                entrant: id(1)
            }]
        );
    }

    #[test]
    fn two_entrants_go_straight_to_the_final() {
        let (fresh, played) = check_size(2, &[2], 2, &[(1, 1)]);
        assert_eq!(fresh.festival.as_ref().unwrap().main_round, 0);
        assert_eq!(fresh.festival.as_ref().unwrap().roots, vec![s(0, 0)]);
        assert!(fresh.slot(s(2, 0)).unwrap().entrant.is_some());
        assert!(fresh.slot(s(2, 2)).unwrap().entrant.is_some());
        assert_eq!(fresh.bout_part(pair(1, 0)), Some(1));
        let table = places(&played);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
    }

    #[test]
    fn three_entrants_one_semifinal_and_one_walkover() {
        let (fresh, played) = check_size(3, &[3], 2, &[(2, 1)]);
        let (_, _, report) = draw_festival(&field(3), 7).unwrap();
        assert_eq!(report.walkovers, 1);
        let semifinal = fresh.pending_bouts()[0];
        assert_eq!(fresh.bout_part(semifinal), Some(1));
        assert_eq!(fresh.bout_part(pair(1, 0)), Some(1));
        let table = places(&played);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
        assert_eq!(count(&table, Place::SharedThird), 1);
        assert_eq!(played.bout_part(semifinal), Some(1));
        assert_eq!(played.bout_part(pair(1, 0)), Some(1));
    }

    #[test]
    fn the_straight_member_of_a_part_of_three_depends_on_the_seed() {
        let straight = |seed| {
            let (b, _, _) = draw_festival(&field(3), seed).unwrap();
            [s(1, 0), s(1, 1)]
                .iter()
                .find(|&&r| b.slot(r).unwrap().outcome == Outcome::Walkover)
                .and_then(|&r| b.slot(r).unwrap().entrant)
        };
        let seen: BTreeSet<_> = (0..64).map(straight).collect();
        assert_eq!(seen.len(), 3);
    }

    #[test]
    fn four_entrants_two_semifinals_and_a_final() {
        let (_, played) = check_size(4, &[4], 2, &[(2, 2)]);
        let table = places(&played);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
        assert_eq!(count(&table, Place::SharedThird), 2);
    }

    #[test]
    fn five_entrants_two_parts_and_a_main_final() {
        let (mut fresh, played) = check_size(5, &[3, 2], 3, &[(3, 1), (2, 1)]);
        assert_eq!(fresh.festival.as_ref().unwrap().main_round, 1);
        assert_eq!(fresh.bout_part(pair(1, 0)), None);
        assert_eq!(
            played.bout_position(pair(1, 0)).unwrap().stage,
            RoundStage::Final
        );
        let table = places(&played);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
        assert_eq!(count(&table, Place::Eliminated), 3);
        assert_eq!(
            fresh.set_third_place_match(true),
            Err(BracketError::NoSemifinals)
        );
    }

    #[test]
    fn eight_entrants_six_part_bouts_and_a_main_final() {
        let (fresh, played) = check_size(8, &[4, 4], 3, &[(3, 4)]);
        let part_bouts = played
            .bouts
            .keys()
            .filter(|&&key| played.bout_part(key).is_some())
            .count();
        assert_eq!(part_bouts, 6);
        assert_eq!(played.bouts.len(), 7);
        assert_eq!(
            fresh.festival.as_ref().unwrap().roots,
            vec![s(1, 0), s(1, 1)]
        );
        let table = places(&played);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
        assert_eq!(count(&table, Place::Eliminated), 6);
    }

    #[test]
    fn sixteen_entrants_have_main_semifinals_and_a_final() {
        let (fresh, played) = check_size(16, &[4, 4, 4, 4], 4, &[(4, 8)]);
        assert_eq!(fresh.festival.as_ref().unwrap().main_round, 2);
        assert_eq!(
            played.bout_position(pair(2, 0)).unwrap().stage,
            RoundStage::Semifinal
        );
        let table = places(&played);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
        assert_eq!(count(&table, Place::SharedThird), 2);
        assert_eq!(count(&table, Place::Eliminated), 12);
    }

    #[test]
    fn eighteen_entrants_have_byes_in_the_main_bracket() {
        let (fresh, played) = check_size(18, &[4, 4, 4, 3, 3], 5, &[(5, 8)]);
        let layout = fresh.festival.as_ref().unwrap();
        assert_eq!(layout.main_round, 3);
        assert_eq!(
            layout.roots,
            vec![s(3, 0), s(3, 4), s(3, 2), s(3, 6), s(3, 1)]
        );
        for pair in 0..4 {
            assert!(
                layout.roots.iter().any(|r| r.position / 2 == pair),
                "bye meets bye in main pair {pair}"
            );
        }
        let table = places(&played);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
        assert_eq!(count(&table, Place::SharedThird), 2);
        assert_eq!(count(&table, Place::Range { from: 5, to: 8 }), 1);
        assert_eq!(count(&table, Place::Eliminated), 13);
    }

    // --- Positions ---

    #[test]
    fn bout_position_inside_parts_and_on_the_main_bracket() {
        let position = |stage, index, count| BoutPosition {
            stage,
            index,
            count,
        };
        for b in [drawn(18), play_out(drawn(18))] {
            // Part 1, four members, at the top.
            assert_eq!(
                b.bout_position(pair(5, 0)),
                Ok(position(RoundStage::Semifinal, 1, 2))
            );
            assert_eq!(
                b.bout_position(pair(5, 1)),
                Ok(position(RoundStage::Semifinal, 2, 2))
            );
            assert_eq!(
                b.bout_position(pair(4, 0)),
                Ok(position(RoundStage::Final, 1, 1))
            );
            // Part 5, three members, under root (3, 1): one semifinal, one walkover.
            let semifinals = [pair(5, 2), pair(5, 3)];
            let real: Vec<_> = semifinals
                .iter()
                .filter_map(|&key| b.bout_position(key).ok())
                .collect();
            assert_eq!(real, vec![position(RoundStage::Semifinal, 1, 1)]);
            assert_eq!(
                b.bout_position(pair(4, 1)),
                Ok(position(RoundStage::Final, 1, 1))
            );
            // Main bracket: one real quarterfinal, three byes.
            assert_eq!(
                b.bout_position(pair(3, 0)),
                Ok(position(RoundStage::Quarterfinal, 1, 1))
            );
            assert_eq!(
                b.bout_position(pair(3, 1)),
                Err(BracketError::NoSuchBout(pair(3, 1)))
            );
            assert_eq!(
                b.bout_position(pair(2, 1)),
                Ok(position(RoundStage::Semifinal, 2, 2))
            );
            assert_eq!(
                b.bout_position(pair(1, 0)),
                Ok(position(RoundStage::Final, 1, 1))
            );
        }
    }

    #[test]
    fn bout_part_tells_parts_from_the_main_bracket() {
        let b = drawn(18);
        assert_eq!(b.bout_part(pair(5, 0)), Some(1));
        assert_eq!(b.bout_part(pair(4, 0)), Some(1));
        assert_eq!(b.bout_part(pair(4, 1)), Some(5)); // root (3, 1)
        assert_eq!(b.bout_part(pair(5, 8)), Some(2)); // root (3, 4)
        assert_eq!(b.bout_part(pair(3, 0)), None);
        assert_eq!(b.bout_part(pair(1, 0)), None);
        assert_eq!(b.bout_part(BoutKey::ThirdPlace), None);
        assert_eq!(b.bout_part(pair(4, 3)), None, "root (3, 3) has no part");
        assert_eq!(b.bout_part(pair(5, 99)), None);
        assert_eq!(b.bout_part(pair(9, 0)), None);
    }

    // --- Third place ---

    #[test]
    fn third_place_bout_on_main_semifinals() {
        let mut b = drawn(16);
        b.set_third_place_match(true).unwrap();
        let played = {
            while let Some(&key) = b.pending_bouts().first() {
                b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
            }
            b
        };
        assert!(played.bouts.contains_key(&BoutKey::ThirdPlace));
        let table = places(&played);
        assert_eq!(count(&table, Place::Exact(3)), 1);
        assert_eq!(count(&table, Place::Exact(4)), 1);
        assert_eq!(count(&table, Place::SharedThird), 0);
        assert_eq!(count(&table, Place::Eliminated), 12);
    }

    #[test]
    fn third_place_bout_in_a_single_part() {
        let mut b = drawn(4);
        b.set_third_place_match(true).unwrap();
        assert!(b.third_place.is_some());
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
        assert!(b.bout_position(BoutKey::ThirdPlace).is_ok());
        let table = places(&b);
        assert_eq!(count(&table, Place::Exact(3)), 1);
        assert_eq!(count(&table, Place::Exact(4)), 1);
    }

    #[test]
    fn third_place_is_refused_only_when_round_two_are_part_finals() {
        for (n, refused) in [(5, true), (8, true), (9, false), (16, false), (18, false)] {
            let result = drawn(n).set_third_place_match(true);
            assert_eq!(result.is_err(), refused, "n = {n}");
        }
    }

    // --- A standard bracket ---

    #[test]
    fn a_standard_bracket_has_no_festival_parts() {
        let (mut b, _, _) = draw(&field(8), DrawMode::Spread, 7).unwrap();
        assert_eq!(b.festival, None);
        assert!(b.festival_parts().is_empty());
        assert_eq!(b.bout_part(pair(3, 0)), None);
        assert!(b.festival_medals().is_empty());
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
        assert!(b.festival_medals().is_empty());
        let table = places(&b);
        assert_eq!(count(&table, Place::Range { from: 5, to: 8 }), 4);
        assert_eq!(count(&table, Place::Eliminated), 0);
    }

    // --- The draw ---

    #[test]
    fn same_seed_same_draw() {
        for n in [1, 3, 5, 8, 18, 33] {
            let e = field(n);
            let first = draw_festival(&e, 42).unwrap();
            assert_eq!(draw_festival(&e, 42).unwrap(), first);
        }
        let e = field(18);
        let first = draw_festival(&e, 42).unwrap();
        assert!((43..60).any(|seed| draw_festival(&e, seed).unwrap().0 != first.0));
    }

    #[test]
    fn refusals_as_in_the_standard_draw() {
        assert_eq!(draw_festival(&[], 1).err(), Some(BracketError::Empty));
        let mut e = field(3);
        e[0].seed = Some(ManualSeed::Top);
        e[1].seed = Some(ManualSeed::Top);
        assert_eq!(
            draw_festival(&e, 1).err(),
            Some(BracketError::DuplicateManualSeed(ManualSeed::Top))
        );
        let e = [ent(1, None), ent(2, None), ent(1, None)];
        assert!(matches!(
            draw_festival(&e, 1),
            Err(BracketError::Occupied(_))
        ));
    }

    #[test]
    fn report_and_draw_numbers() {
        let (b, numbers, report) = draw_festival(&field(5), 9).unwrap();
        assert_eq!(
            report,
            DrawReport {
                mode: DrawMode::Spread,
                seed: 9,
                entrants: 5,
                size: 8,
                walkovers: 3,
                unavoidable_conflicts: 0,
                actual_conflicts: 0,
                rule_notes: vec![],
            }
        );
        let top_to_bottom: Vec<(DivisionEntryId, u16)> = b.slots[3]
            .iter()
            .filter_map(|slot| slot.entrant)
            .zip(1..)
            .collect();
        assert_eq!(numbers, top_to_bottom);
    }

    #[test]
    fn bouts_are_numbered_canonically() {
        let b = drawn(5);
        let pending = b.pending_bouts();
        assert_eq!(b.bouts[&pending[0]].number, 1);
        assert!(matches!(pending[0], BoutKey::Main { round: 3, .. }));
        let numbers: BTreeSet<u32> = play_out(b).bouts.values().map(|bout| bout.number).collect();
        assert_eq!(numbers, (1..=4).collect());
    }

    #[test]
    fn different_clubs_are_separated() {
        for seed in 0..50 {
            let (b, _, report) = draw_festival(&clubs(4, 4), seed).unwrap();
            assert_eq!(report.actual_conflicts, 0);
            assert_eq!(report.unavoidable_conflicts, 0);
            for semifinal in b.slots[3].chunks(2) {
                let club = |i: usize| semifinal[i].entrant.unwrap().0 <= 4;
                assert_ne!(club(0), club(1), "same-key semifinal, seed {seed}");
            }
            for part in b.festival_parts() {
                let first_club = part.entrants.iter().filter(|e| e.0 <= 4).count();
                assert_eq!(first_club, 2, "seed {seed}");
            }
        }
    }

    #[test]
    fn a_part_of_three_avoids_a_same_key_semifinal_when_it_can() {
        for seed in 0..50 {
            let (_, _, report) = draw_festival(&clubs(2, 1), seed).unwrap();
            assert_eq!(report.actual_conflicts, 0, "seed {seed}");
            let (_, _, report) = draw_festival(&clubs(3, 3), seed).unwrap();
            assert_eq!(report.actual_conflicts, 0, "seed {seed}");
        }
    }

    #[test]
    fn conflicts_are_measured_against_the_semifinals_there_are() {
        // One club: 8 in 2 parts have 4 semifinals, 18 in 5 parts have 8, 5 in parts 3, 2 have 1.
        for (n, conflicts) in [(8, 4), (18, 8), (5, 1), (2, 0)] {
            let (_, _, report) = draw_festival(&clubs(n, 0), 3).unwrap();
            assert_eq!(report.unavoidable_conflicts, conflicts, "n = {n}");
            assert_eq!(report.actual_conflicts, conflicts, "n = {n}");
        }
    }

    // --- Manual seeds ---

    #[test]
    fn seeds_land_at_the_ends() {
        for n in 2..=40 {
            let mut e = field(n);
            e[1].seed = Some(ManualSeed::Top);
            e[0].seed = Some(ManualSeed::Bottom);
            for seed in 0..10 {
                let (b, _, _) = draw_festival(&e, seed).unwrap();
                let layout = b.festival.as_ref().unwrap();
                let lowest = layout.roots.iter().map(|r| r.position).min().unwrap();
                let highest = layout.roots.iter().map(|r| r.position).max().unwrap();
                assert_eq!(
                    b.slot(s(b.depth, lowest * 4)).unwrap().entrant,
                    Some(id(2)),
                    "n = {n}, seed {seed}"
                );
                assert_eq!(
                    b.slot(s(b.depth, highest * 4 + 3)).unwrap().entrant,
                    Some(id(1)),
                    "n = {n}, seed {seed}"
                );
                assert_eq!(b.entrants().len(), n as usize);
                let sized = festival_part_sizes(n as usize);
                assert_eq!(sizes(&b), sized, "n = {n}, seed {seed}");
            }
        }
    }

    #[test]
    fn a_lone_entrant_keeps_its_seed_slot() {
        let mut e = field(1);
        e[0].seed = Some(ManualSeed::Bottom);
        let (b, _, _) = draw_festival(&e, 1).unwrap();
        assert_eq!(b.slot(s(2, 3)).unwrap().entrant, Some(id(1)));
        assert_eq!(b.slot(s(0, 0)).unwrap().entrant, Some(id(1)));
    }

    #[test]
    fn with_one_part_the_seeds_take_different_semifinals() {
        for seed in 0..50 {
            // Top's club of two would otherwise put Bottom in Top's semifinal.
            let mut e = clubs(2, 2);
            e[0].seed = Some(ManualSeed::Top);
            e[2].seed = Some(ManualSeed::Bottom);
            let (b, _, report) = draw_festival(&e, seed).unwrap();
            assert_eq!(b.slot(s(2, 0)).unwrap().entrant, Some(id(1)));
            assert_eq!(b.slot(s(2, 3)).unwrap().entrant, Some(id(3)));
            assert_eq!(report.actual_conflicts, 0, "seed {seed}");

            let mut e = field(3);
            e[0].seed = Some(ManualSeed::Top);
            e[2].seed = Some(ManualSeed::Bottom);
            let (b, _, _) = draw_festival(&e, seed).unwrap();
            assert_eq!(b.slot(s(2, 0)).unwrap().entrant, Some(id(1)));
            assert_eq!(b.slot(s(2, 3)).unwrap().entrant, Some(id(3)));
            assert_eq!(b.pending_bouts().len(), 1);
        }
    }

    // --- Medals ---

    #[test]
    fn a_withdrawn_member_gets_no_festival_medal() {
        let mut b = play_out(drawn(4));
        assert_eq!(b.festival_medals().len(), 4);
        let loser = b.slots[2]
            .iter()
            .position(|slot| slot.outcome == Outcome::Loss)
            .unwrap();
        let out = b.slots[2][loser].entrant.unwrap();
        b.slots[2][loser].outcome = Outcome::Withdrawn;
        let medals = b.festival_medals();
        assert_eq!(medals.len(), 3);
        assert!(medals.iter().all(|medal| medal.entrant != out));
        assert_eq!(places(&b)[&out], Place::Withdrawn);
    }

    #[test]
    fn a_part_with_a_vacant_top_is_over() {
        let mut b = drawn(4);
        for key in b.pending_bouts() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
        assert!(b.festival_medals().is_empty());
        for finalist in &mut b.slots[1] {
            finalist.outcome = Outcome::Withdrawn;
        }
        b.slots[0][0].outcome = Outcome::Vacant;
        assert_eq!(b.festival_medals().len(), 2);
    }

    // --- Edits ---

    #[test]
    fn membership_follows_removal_and_addition() {
        let mut b = drawn(5);
        let gone = b.festival_parts()[1].entrants[0];
        let stays = b.festival_parts()[1].entrants[1];
        b.remove_entrant(gone, false).unwrap();
        assert_eq!(sizes(&b), [3, 1]);
        assert_eq!(
            b.festival_medals(),
            vec![FestivalMedal {
                part: 2,
                entrant: stays
            }]
        );

        // The smaller part takes the seat, and the walkover of its lone member is retracted.
        let added = b.add_entrant(id(99)).unwrap();
        assert_eq!(sizes(&b), [3, 2]);
        assert!(b.festival_parts()[1].entrants.contains(&id(99)));
        assert_eq!(added.position / 4, b.festival_parts()[1].root.position);
    }

    #[test]
    fn a_new_entrant_under_a_free_root_opens_a_part() {
        let mut b = drawn(20);
        assert_eq!(sizes(&b), [4; 5]);
        assert_eq!(b.add_entrant(id(21)), Ok(s(5, 12)));
        assert_eq!(b.festival.as_ref().unwrap().roots.len(), 6);
        assert_eq!(sizes(&b), [4, 4, 4, 4, 4, 1]);
        assert_eq!(b.festival_parts()[5].no, 6);
        assert_eq!(b.festival_parts()[5].root, s(3, 3));
        assert_eq!(b.add_entrant(id(22)), Ok(s(5, 14)), "the other semifinal");
        assert_eq!(b.bout_part(pair(5, 6)), Some(6));
        let mut decisive = 0;
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
            decisive += 1;
        }
        assert_eq!(decisive, 21);
        assert_eq!(b.festival_medals().len(), 22);
    }

    #[test]
    fn a_late_entrant_fills_the_smallest_part_before_opening_a_new_one() {
        let mut b = drawn(21);
        assert_eq!(sizes(&b), [4, 4, 4, 3, 3, 3]);
        b.add_entrant(id(22)).unwrap();
        assert_eq!(sizes(&b), [4, 4, 4, 4, 3, 3]);
        b.add_entrant(id(23)).unwrap();
        assert_eq!(sizes(&b), [4, 4, 4, 4, 4, 3]);
        b.add_entrant(id(24)).unwrap();
        assert_eq!(sizes(&b), [4; 6]);
        b.add_entrant(id(25)).unwrap();
        assert_eq!(sizes(&b), [4, 4, 4, 4, 4, 4, 1]);
    }

    #[test]
    fn a_part_whose_final_is_played_gives_way_to_the_next_smallest() {
        // Part 2 of 5 has two members who walk over to its final.
        let mut b = drawn(5);
        assert_eq!(sizes(&b), [3, 2]);
        b.decide(pair(2, 1), Side::Red, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(b.add_entrant(id(6)).map(|r| r.position / 4), Ok(0));
        assert_eq!(sizes(&b), [4, 2]);
    }

    #[test]
    fn third_place_needs_a_real_semifinal_on_a_festival_bracket() {
        let mut two = drawn(2);
        assert_eq!(
            two.set_third_place_match(true),
            Err(BracketError::NoSemifinals)
        );
        assert_eq!(two.third_place, None);
        assert_eq!(drawn(3).set_third_place_match(true), Ok(()));
        assert_eq!(drawn(4).set_third_place_match(true), Ok(()));
    }

    #[test]
    fn a_swap_into_a_free_root_opens_a_part() {
        let mut b = drawn(20);
        let from = s(5, 0);
        let moved = b.slot(from).unwrap().entrant.unwrap();
        b.swap(from, s(5, 12), false).unwrap();
        assert_eq!(b.festival_parts()[5].entrants, vec![moved]);
        assert_eq!(sizes(&b), [3, 4, 4, 4, 4, 1]);
    }

    #[test]
    fn direct_placement_is_refused_on_a_festival_bracket() {
        let mut b = drawn(5);
        let before = b.clone();
        let free = (0..8u32)
            .map(|position| s(3, position))
            .find(|&r| b.slot(r).unwrap().entrant.is_none())
            .unwrap();
        assert_eq!(
            b.place_entrant_at(free, id(9)),
            Err(BracketError::BoutsPlayed)
        );
        assert_eq!(b, before);
    }

    // --- Late entrants with every main slot taken ---

    fn change_count(b: &mut Bracket, scope: TulCountScope) {
        let at = Timestamp {
            date: Date::new(2025, 11, 16).unwrap(),
            time: TimeOfDay::new(10, 0).unwrap(),
        };
        b.change_tul_count(scope, TulsPerMeeting::Two, at, "c".into(), String::new())
            .unwrap();
    }

    fn numbers_are_canonical(b: &Bracket) -> bool {
        b.canonical_numbers()
            .into_iter()
            .all(|(key, number)| b.bouts.get(&key).is_none_or(|bout| bout.number == number))
    }

    fn played(b: &Bracket) -> Vec<crate::bracket::Bout> {
        b.bouts
            .values()
            .filter(|bout| !bout.attempts.is_empty())
            .cloned()
            .collect()
    }

    fn assert_unchanged(before: &[crate::bracket::Bout], after: &Bracket) {
        for bout in before {
            assert_eq!(after.bout(bout.key), Ok(bout));
        }
    }

    #[test]
    fn a_second_member_meets_the_first_in_the_final_of_the_part() {
        let mut b = drawn(1);
        assert_eq!(b.add_entrant(id(2)), Ok(s(2, 2)));
        assert_eq!(b.pending_bouts(), vec![pair(1, 0)]);
        let table = places(&play_out(b));
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
    }

    #[test]
    fn four_plus_one_with_nothing_played_is_laid_anew_as_three_and_two() {
        let mut b = drawn(4);
        let members = b.festival_parts()[0].entrants.clone();
        let seat = b.add_entrant(id(5)).unwrap();
        assert_eq!(b.slot(seat).unwrap().entrant, Some(id(5)));
        assert_eq!(sizes(&b), [3, 2]);
        assert_eq!(b.depth, 3);
        assert_eq!(b.festival.as_ref().unwrap().main_round, 1);
        // Dealt in part order, the new entrant last: part 1 takes the first, third and fifth.
        assert_eq!(b.festival_parts()[1].entrants, vec![members[1], members[3]]);
        assert_eq!(pending_by_round(&b), BTreeMap::from([(3, 1), (2, 1)]));
        assert!(numbers_are_canonical(&b));
        let same = {
            let mut again = drawn(4);
            again.add_entrant(id(5)).unwrap();
            again
        };
        assert_eq!(b, same, "no rng");

        let played = play_out(b);
        let table = places(&played);
        assert_eq!(table.len(), 5);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
        assert_eq!(count(&table, Place::Eliminated), 3);
    }

    #[test]
    fn every_full_festival_is_laid_anew_while_nothing_is_played() {
        for n in [8, 16, 32] {
            let mut b = drawn(n);
            assert!(sizes(&b).iter().all(|size| *size == 4), "n = {n}");
            let main_round = b.festival.as_ref().unwrap().main_round;
            b.add_entrant(id(n + 1)).unwrap();
            assert_eq!(sizes(&b), festival_part_sizes(n as usize + 1), "n = {n}");
            assert_eq!(b.festival.as_ref().unwrap().main_round, main_round + 1);
            assert!(numbers_are_canonical(&b));
            play_out(b);
        }
    }

    #[test]
    fn laying_anew_keeps_the_journal_rows_that_still_mean_the_same() {
        let mut b = drawn(8);
        for scope in [
            TulCountScope::Division,
            TulCountScope::Round(1),
            TulCountScope::Round(2),
            TulCountScope::Round(3),
            TulCountScope::Bout(pair(3, 0)),
        ] {
            change_count(&mut b, scope);
        }
        let rows = b.tul_changes.clone();
        b.add_entrant(id(9)).unwrap();
        assert_eq!(b.festival.as_ref().unwrap().main_round, 2);

        // Main rounds stay; part rounds follow the part down, and the bout row's pair is gone.
        let moved = |row: &TulCountChange, round: u8| TulCountChange {
            scope: TulCountScope::Round(round),
            ..row.clone()
        };
        assert_eq!(
            b.tul_changes,
            vec![
                rows[0].clone(),
                rows[1].clone(),
                moved(&rows[2], 3),
                moved(&rows[3], 4),
            ]
        );
    }

    #[test]
    fn a_count_for_the_part_semifinals_still_means_them_after_laying_anew() {
        let mut b = drawn(8);
        change_count(&mut b, TulCountScope::Round(3));
        b.add_entrant(id(9)).unwrap();
        let one = TulsPerMeeting::One;
        assert_eq!(b.tuls_for(pair(4, 0), one), Ok(TulsPerMeeting::Two));
        assert_eq!(b.tuls_for(pair(3, 0), one), Ok(one), "the part's final");
    }

    #[test]
    fn repeated_late_entrants_go_to_the_smallest_part() {
        let mut b = drawn(16);
        let first = b.pending_bouts()[0];
        b.decide(first, Side::Red, WinMethod::ManualEntry).unwrap();
        for (late, wanted) in [(17, [5, 4, 4, 4]), (18, [5, 5, 4, 4]), (19, [5, 5, 5, 4])] {
            let before = played(&b);
            b.add_entrant(id(late)).unwrap();
            assert_unchanged(&before, &b);
            let mut part_sizes = sizes(&b);
            part_sizes.sort_unstable_by(|x, y| y.cmp(x));
            assert_eq!(part_sizes, wanted);
        }
        assert_eq!(play_out(b).festival_medals().len(), 19);
    }

    #[test]
    fn a_main_range_counts_part_winners_and_main_pairs() {
        // Five parts: one main bout in round 3, whose loser is fifth among the five part winners.
        let table = places(&play_out(drawn(20)));
        assert_eq!(count(&table, Place::Range { from: 5, to: 8 }), 1);
        assert_eq!(count(&table, Place::Eliminated), 15);
    }

    #[test]
    fn four_plus_one_with_a_semifinal_played_makes_a_part_of_five() {
        let mut b = drawn(4);
        let first = b.pending_bouts()[0];
        b.decide(first, Side::Red, WinMethod::ManualEntry).unwrap();
        let before = played(&b);
        let seat = b.add_entrant(id(5)).unwrap();
        assert_eq!(seat.round, 3);
        assert_unchanged(&before, &b);
        assert_eq!(sizes(&b), [5]);
        assert_eq!(b.festival.as_ref().unwrap().main_round, 0);
        let preliminary = pair(3, seat.position / 2);
        assert_eq!(b.bout_part(preliminary), Some(1));
        assert_eq!(
            b.bout_position(preliminary).unwrap().stage,
            RoundStage::Quarterfinal
        );
        let played = play_out(b);
        let table = places(&played);
        assert_eq!(table.len(), 5);
        assert_eq!(count(&table, Place::SharedThird), 2);
        assert_eq!(count(&table, Place::Range { from: 5, to: 8 }), 1);
    }

    #[test]
    fn sixteen_plus_one_with_a_part_played_makes_a_part_of_five_and_medals_follow() {
        let mut b = drawn(16);
        let first = b.pending_bouts()[0];
        b.decide(first, Side::Red, WinMethod::ManualEntry).unwrap();
        let before = played(&b);
        let keys_before: Vec<BoutKey> = b.bouts.keys().copied().collect();
        let seat = b.add_entrant(id(17)).unwrap();
        assert_unchanged(&before, &b);
        assert_eq!(b.depth, 5);
        assert_eq!(b.festival.as_ref().unwrap().main_round, 2);
        let mut part_sizes = sizes(&b);
        part_sizes.sort_unstable();
        assert_eq!(part_sizes, [4, 4, 4, 5]);

        let preliminary = pair(5, seat.position / 2);
        let part = b.bout_part(preliminary).unwrap();
        assert_eq!(b.festival_parts()[usize::from(part) - 1].entrants.len(), 5);
        assert_eq!(
            b.bout_position(preliminary).unwrap(),
            BoutPosition {
                stage: RoundStage::Quarterfinal,
                index: 1,
                count: 1
            }
        );
        // Only the pair the pushed entrant left is gone, until its winner comes back.
        let gone: Vec<&BoutKey> = keys_before
            .iter()
            .filter(|key| !b.bouts.contains_key(key))
            .collect();
        assert_eq!(gone.len(), 1);

        let played = play_out(b);
        assert_eq!(played.festival_medals().len(), 17);
        let winners = played
            .bouts
            .values()
            .filter(|bout| bout.winner.is_some())
            .count();
        assert_eq!(winners, 16);
        let table = places(&played);
        assert_eq!(table.len(), 17);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::SharedThird), 2);
        assert_eq!(count(&table, Place::Eliminated), 13);
    }

    #[test]
    fn a_part_with_a_free_seat_still_comes_first_after_the_bracket_has_grown() {
        let mut b = drawn(16);
        let first = b.pending_bouts()[0];
        b.decide(first, Side::Red, WinMethod::ManualEntry).unwrap();
        b.add_entrant(id(17)).unwrap();
        let last_part = b.festival_parts().last().unwrap().clone();
        assert_eq!(last_part.entrants.len(), 4);
        b.remove_entrant(last_part.entrants[0], true).unwrap();

        let seat = b.add_entrant(id(18)).unwrap();
        assert_eq!(seat.round, 4, "the seat of a part stays in its own round");
        assert!(b
            .festival_parts()
            .last()
            .unwrap()
            .entrants
            .contains(&id(18)));
        play_out(b);
    }

    #[test]
    fn a_festival_with_everyone_played_has_no_entry_point() {
        let mut b = play_out(drawn(16));
        let before = b.clone();
        assert_eq!(b.add_entrant(id(17)), Err(BracketError::NoLateEntryPoint));
        assert_eq!(b, before);

        // Every semifinal of four parts decided: no entrant is left unplayed, the finals wait.
        let mut b = drawn(16);
        for key in b.pending_bouts() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
        let before = b.clone();
        assert_eq!(b.add_entrant(id(17)), Err(BracketError::NoLateEntryPoint));
        assert_eq!(b, before);
    }

    // --- Serde ---

    #[test]
    fn json_round_trip() {
        let mut b = drawn(18);
        let first = b.pending_bouts()[0];
        b.decide(first, Side::Blue, WinMethod::ManualEntry).unwrap();
        let text = serde_json::to_string(&b).unwrap();
        let back: Bracket = serde_json::from_str(&text).unwrap();
        assert_eq!(back, b);
        assert!(back.festival.is_some());

        let parts = b.festival_parts();
        let text = serde_json::to_string(&parts).unwrap();
        assert_eq!(
            serde_json::from_str::<Vec<FestivalPart>>(&text).unwrap(),
            parts
        );
        let medals = play_out(drawn(18)).festival_medals();
        let text = serde_json::to_string(&medals).unwrap();
        assert_eq!(
            serde_json::from_str::<Vec<FestivalMedal>>(&text).unwrap(),
            medals
        );
    }
}
