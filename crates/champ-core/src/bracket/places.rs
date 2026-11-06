//! Final places read off a bracket: exact for the top two, shared bronze or a third-place bout,
//! ranges below.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{BoutKey, Bracket, Outcome, SlotRef};
use crate::DivisionEntryId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Medal {
    Gold,
    Silver,
    Bronze,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Place {
    Exact(u16),
    /// Lost a semifinal; both semifinal losers hold bronze.
    SharedThird,
    Range {
        from: u16,
        to: u16,
    },
    Eliminated,
    Withdrawn,
}

impl Place {
    pub fn sort_key(self) -> u16 {
        match self {
            Place::Exact(n) => n,
            Place::SharedThird => 3,
            Place::Range { from, .. } => from,
            Place::Eliminated => u16::MAX - 1,
            Place::Withdrawn => u16::MAX,
        }
    }

    pub fn medal(self) -> Option<Medal> {
        match self {
            Place::Exact(1) => Some(Medal::Gold),
            Place::Exact(2) => Some(Medal::Silver),
            Place::Exact(3) | Place::SharedThird => Some(Medal::Bronze),
            _ => None,
        }
    }
}

/// Only entrants whose final place is known. The legacy program's separate place for the 1/8
/// round is not reproduced. On a festival bracket with a main bracket, a loss inside a part wins no
/// category place; with a single part, that part's final decides the category by the usual table.
pub fn places(b: &Bracket) -> BTreeMap<DivisionEntryId, Place> {
    let mut out = BTreeMap::new();
    let in_a_part_below_main = |round: usize| {
        b.festival
            .as_ref()
            .is_some_and(|f| f.main_round > 0 && round > usize::from(f.main_round))
    };
    let third_place_bout = b.third_place.is_some() && b.bout_position(BoutKey::ThirdPlace).is_ok();
    // Third-place enabled over a single real semifinal: that loser is third (ruling P15).
    let lone_semifinal_loser = b.third_place.is_some() && !third_place_bout;
    let range_starts = RangeStarts::of(b);

    if let Some(champion) = champion(b) {
        out.insert(champion, Place::Exact(1));
    }
    for (round, slots) in b.slots.iter().enumerate() {
        for slot in slots {
            let Some(entrant) = slot.entrant else {
                continue;
            };
            let place = match slot.outcome {
                Outcome::Withdrawn => Place::Withdrawn,
                Outcome::Loss if in_a_part_below_main(round) => Place::Eliminated,
                Outcome::Loss => match round {
                    1 => Place::Exact(2),
                    2 if lone_semifinal_loser => Place::Exact(3),
                    2 => Place::SharedThird,
                    r => range_of_round(r, &range_starts),
                },
                _ => continue,
            };
            if place == Place::Withdrawn || !out.contains_key(&entrant) {
                out.insert(entrant, place);
            }
        }
    }
    for slot in b.third_place.iter().flatten() {
        if let (Some(e), Outcome::Withdrawn) = (slot.entrant, slot.outcome) {
            out.insert(e, Place::Withdrawn);
        }
    }
    if third_place_bout {
        for slot in b.third_place.iter().flatten() {
            let decided = match (slot.entrant, slot.outcome) {
                (Some(e), Outcome::Win) => Some((e, Place::Exact(3))),
                (Some(e), Outcome::Loss) => Some((e, Place::Exact(4))),
                _ => None,
            };
            if let Some((e, place)) = decided {
                if out.get(&e) != Some(&Place::Withdrawn) {
                    out.insert(e, place);
                }
            }
        }
    }
    out
}

/// The champion slot holds an entrant and the final, if there is one, is decided. A final whose
/// pair came apart keeps only its history and no longer stands in the way.
fn champion(b: &Bracket) -> Option<DivisionEntryId> {
    let top = SlotRef {
        round: 0,
        position: 0,
    };
    let entrant = b.slot(top).ok()?.entrant?;
    let the_final = BoutKey::Main { round: 1, pair: 0 };
    let final_pending = b.pair_complete(the_final)
        && b.bouts
            .get(&the_final)
            .is_some_and(|bout| bout.winner.is_none());
    (!final_pending).then_some(entrant)
}

/// What a range starts from, read off the structure so it does not move during play: a pair counts
/// when both its sides hold an entrant, whatever has become of them since.
struct RangeStarts {
    /// Who competes: every entrant, or the part winners on a festival with a main bracket.
    participants: usize,
    /// Index `r`: the pairs those participants meet in rounds `>= r`.
    pairs_from_round: Vec<usize>,
}

impl RangeStarts {
    fn of(b: &Bracket) -> RangeStarts {
        let main_round = b.festival.as_ref().map_or(0, |f| usize::from(f.main_round));
        let depth = usize::from(b.depth);
        let mut pairs_from_round = vec![0; depth + 2];
        let mut main_participants = 0;
        let mut below_main = 0;
        let mut held: Vec<bool> = b.slots.get(depth).map_or_else(Vec::new, |slots| {
            slots.iter().map(|slot| slot.entrant.is_some()).collect()
        });
        for round in (1..=depth).rev() {
            if round == main_round {
                main_participants = held.iter().filter(|side| **side).count();
                below_main = pairs_from_round[round + 1];
            }
            let pairs = held
                .chunks(2)
                .filter(|sides| sides.iter().all(|side| *side))
                .count();
            pairs_from_round[round] = pairs_from_round[round + 1] + pairs;
            held = b.slots[round - 1]
                .iter()
                .zip(held.chunks(2))
                .map(|(slot, sides)| slot.entrant.is_some() || sides.iter().any(|side| *side))
                .collect();
        }
        for pairs in &mut pairs_from_round {
            *pairs = pairs.saturating_sub(below_main);
        }
        RangeStarts {
            participants: if main_round > 0 {
                main_participants
            } else {
                b.entrants().len()
            },
            pairs_from_round,
        }
    }

    fn start_of(&self, round: usize) -> usize {
        let pairs = self.pairs_from_round.get(round).copied().unwrap_or(0);
        1 + self.participants.saturating_sub(pairs)
    }
}

/// `to` is by the round table, `2^r`. `from` is what is left above this round: `2^(r-1)+1` on a
/// level bracket, so round 3 is 5-8 and round 4 is 9-16, and lower on one a late entrant made
/// uneven, where the last of seven is 7-16.
fn range_of_round(round: usize, starts: &RangeStarts) -> Place {
    let clamp = |n: u64| u16::try_from(n).unwrap_or(u16::MAX - 2);
    let exponent = round.saturating_sub(1).min(14) as u32;
    Place::Range {
        from: clamp(starts.start_of(round) as u64),
        to: clamp(1u64 << (exponent + 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bracket::{draw, DrawEntrant, RevertCause};
    use crate::{BracketError, DrawMode, ProtestId, Side, WinMethod};

    fn e(i: i64) -> DivisionEntryId {
        DivisionEntryId(i)
    }

    fn filled(depth: u8, n: i64) -> Bracket {
        let mut b = Bracket::empty(depth);
        for i in 1..=n {
            b.place_entrant(
                SlotRef {
                    round: depth,
                    position: (i - 1) as u32,
                },
                e(i),
            )
            .unwrap();
        }
        b
    }

    /// Plays up to `limit` pending bouts, red winning each.
    fn play(b: &mut Bracket, limit: usize) {
        for _ in 0..limit {
            let Some(&key) = b.pending_bouts().first() else {
                return;
            };
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
        }
    }

    fn count(map: &BTreeMap<DivisionEntryId, Place>, place: Place) -> usize {
        map.values().filter(|&&p| p == place).count()
    }

    fn drawn(n: i64, mode: DrawMode, seed: u64) -> Bracket {
        let field: Vec<DrawEntrant> = (1..=n)
            .map(|i| DrawEntrant {
                id: e(i),
                key: None,
                seed: None,
            })
            .collect();
        draw(&field, mode, seed).unwrap().0
    }

    #[test]
    fn a_fresh_draw_keeps_the_ranges_of_the_round_table() {
        for mode in [DrawMode::Spread, DrawMode::Legacy] {
            for n in 1..=70 {
                let mut b = drawn(n, mode, 5);
                play(&mut b, usize::MAX);
                for place in places(&b).into_values() {
                    if let Place::Range { from, to } = place {
                        assert_eq!(from, to / 2 + 1, "{mode:?} n = {n}");
                    }
                }
            }
        }
        for (n, round_from, round_to) in [(8, 5, 8), (33, 33, 64), (5, 5, 8), (9, 9, 16)] {
            let mut b = drawn(n, DrawMode::Spread, 5);
            play(&mut b, 1);
            let wanted = Place::Range {
                from: round_from,
                to: round_to,
            };
            assert_eq!(count(&places(&b), wanted), 1, "n = {n}");
        }
    }

    #[test]
    fn a_range_starts_inside_the_field_after_late_entrants() {
        let mut b = drawn(5, DrawMode::Spread, 631);
        b.add_entrant(e(6)).unwrap();
        let bye_against_bye = BoutKey::Main { round: 2, pair: 1 };
        assert!(b.pending_bouts().contains(&bye_against_bye));
        b.decide(bye_against_bye, Side::Red, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(b.add_entrant(e(7)).unwrap().round, 4);

        // Stable from the first bout on: the structure gives it, not how far play has come.
        play(&mut b, 1);
        let last_of_seven = Place::Range { from: 7, to: 16 };
        assert_eq!(count(&places(&b), last_of_seven), 1);

        play(&mut b, usize::MAX);
        let table = places(&b);
        assert_eq!(table.len(), 7);
        assert_eq!(count(&table, Place::Exact(1)), 1);
        assert_eq!(count(&table, Place::Exact(2)), 1);
        assert_eq!(count(&table, Place::SharedThird), 2);
        assert_eq!(count(&table, Place::Range { from: 5, to: 8 }), 2);
        assert_eq!(count(&table, last_of_seven), 1);
    }

    #[test]
    fn a_disqualified_pair_does_not_move_the_ranges() {
        let mut b = filled(4, 16);
        let first = BoutKey::Main { round: 4, pair: 0 };
        b.decide(first, Side::Red, WinMethod::ManualEntry).unwrap();
        b.disqualify_both(first, RevertCause::Protest(ProtestId(1)))
            .unwrap();
        play(&mut b, usize::MAX);
        let table = places(&b);
        assert_eq!(count(&table, Place::Range { from: 5, to: 8 }), 3);
        assert_eq!(count(&table, Place::Range { from: 9, to: 16 }), 7);
    }

    #[test]
    fn one_entrant_is_first() {
        let b = filled(0, 1);
        assert_eq!(places(&b), BTreeMap::from([(e(1), Place::Exact(1))]));
    }

    #[test]
    fn two_entrants_first_and_second() {
        let mut b = filled(1, 2);
        assert!(places(&b).is_empty());
        play(&mut b, 1);
        assert_eq!(
            places(&b),
            BTreeMap::from([(e(1), Place::Exact(1)), (e(2), Place::Exact(2))])
        );
        assert_eq!(
            b.set_third_place_match(true),
            Err(BracketError::NoSemifinals)
        );
    }

    #[test]
    fn eight_entrants_full_table() {
        let mut b = filled(3, 8);
        play(&mut b, usize::MAX);
        let p = places(&b);
        assert_eq!(p.len(), 8);
        assert_eq!(count(&p, Place::Exact(1)), 1);
        assert_eq!(count(&p, Place::Exact(2)), 1);
        assert_eq!(count(&p, Place::SharedThird), 2);
        assert_eq!(count(&p, Place::Range { from: 5, to: 8 }), 4);
    }

    #[test]
    fn third_place_bout_is_off_unless_toggled() {
        let mut b = filled(2, 4);
        play(&mut b, usize::MAX);
        assert!(!b.bouts.contains_key(&BoutKey::ThirdPlace));
        assert!(b.pending_bouts().is_empty());
        assert_eq!(count(&places(&b), Place::SharedThird), 2);
    }

    #[test]
    fn third_place_bout_gives_three_and_four() {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        play(&mut b, 2);
        assert_eq!(count(&places(&b), Place::SharedThird), 2);
        assert!(b.pending_bouts().contains(&BoutKey::ThirdPlace));
        play(&mut b, usize::MAX);
        let p = places(&b);
        assert_eq!(count(&p, Place::SharedThird), 0);
        assert_eq!(count(&p, Place::Exact(3)), 1);
        assert_eq!(count(&p, Place::Exact(4)), 1);
        assert_eq!(count(&p, Place::Exact(1)), 1);
        assert_eq!(count(&p, Place::Exact(2)), 1);
    }

    #[test]
    fn single_semifinal_loser_is_third_when_toggled() {
        let mut b = filled(2, 3);
        b.set_third_place_match(true).unwrap();
        play(&mut b, usize::MAX);
        assert!(!b.bouts.contains_key(&BoutKey::ThirdPlace));
        let p = places(&b);
        assert_eq!(p.len(), 3);
        assert_eq!(count(&p, Place::Exact(3)), 1);
        assert_eq!(count(&p, Place::SharedThird), 0);
    }

    #[test]
    fn thirty_three_entrants_entry_round_loser() {
        let mut b = drawn(33, DrawMode::Spread, 3);
        play(&mut b, 1);
        let p = places(&b);
        assert_eq!(p.len(), 1);
        assert_eq!(count(&p, Place::Range { from: 33, to: 64 }), 1);
    }

    #[test]
    fn incomplete_bracket_has_partial_places() {
        let mut b = filled(2, 4);
        play(&mut b, 1);
        assert_eq!(places(&b), BTreeMap::from([(e(2), Place::SharedThird)]));
    }

    #[test]
    fn withdrawn_entrant_is_withdrawn_whatever_the_round() {
        let mut b = filled(3, 8);
        b.slots[3][5].outcome = Outcome::Withdrawn;
        assert_eq!(places(&b), BTreeMap::from([(e(6), Place::Withdrawn)]));
    }

    #[test]
    fn medals_by_place() {
        assert_eq!(Place::Exact(1).medal(), Some(Medal::Gold));
        assert_eq!(Place::Exact(2).medal(), Some(Medal::Silver));
        assert_eq!(Place::SharedThird.medal(), Some(Medal::Bronze));
        assert_eq!(Place::Exact(3).medal(), Some(Medal::Bronze));
        for p in [
            Place::Exact(4),
            Place::Range { from: 5, to: 8 },
            Place::Eliminated,
            Place::Withdrawn,
        ] {
            assert_eq!(p.medal(), None);
        }
    }

    #[test]
    fn sort_keys() {
        assert_eq!(Place::Exact(4).sort_key(), 4);
        assert_eq!(Place::SharedThird.sort_key(), 3);
        assert_eq!(Place::Range { from: 5, to: 8 }.sort_key(), 5);
        assert_eq!(Place::Eliminated.sort_key(), u16::MAX - 1);
        assert_eq!(Place::Withdrawn.sort_key(), u16::MAX);
    }
}
