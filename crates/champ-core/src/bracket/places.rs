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
                    r => range_of_round(r),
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

/// Round 3 is 5-8, round 4 is 9-16, round `r` is `2^(r-1)+1 ..= 2^r`.
fn range_of_round(round: usize) -> Place {
    let clamp = |n: u64| u16::try_from(n).unwrap_or(u16::MAX - 2);
    let exponent = round.saturating_sub(1).min(14) as u32;
    Place::Range {
        from: clamp((1u64 << exponent) + 1),
        to: clamp(1u64 << (exponent + 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BracketError, Side, WinMethod};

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
        let mut b = filled(6, 33);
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
