//! The draw: places entrants in a fresh bracket, reproducibly from a seed.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use rand::seq::SliceRandom;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use super::separation::{min_possible_conflicts, round_one_conflicts};
use super::{Bracket, BracketError, ManualSeed, Outcome, Slot, SlotRef};
use crate::{DivisionEntryId, DrawMode, MatchKey};

/// One entrant as the draw sees it; `key` comes from `separation_key`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawEntrant {
    pub id: DivisionEntryId,
    pub key: Option<MatchKey>,
    pub seed: Option<ManualSeed>,
}

/// Structured note about the draw: the UI renders the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DrawRuleNote {
    ByesNotDrawnT24,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawReport {
    pub mode: DrawMode,
    pub seed: u64,
    pub entrants: u32,
    pub size: u32,
    pub walkovers: u32,
    pub unavoidable_conflicts: u32,
    pub actual_conflicts: u32,
    pub rule_notes: Vec<DrawRuleNote>,
}

/// The bracket, the draw numbers and the report.
type Drawn = (Bracket, Vec<(DivisionEntryId, u16)>, DrawReport);

/// Standard seeding positions (1-based seeds) for a power-of-two `size`. For the printed layout;
/// the draw itself uses `pair_order`.
pub fn seed_order(size: u32) -> Vec<u32> {
    let mut v = vec![1u32];
    while (v.len() as u32) < size {
        let n = v.len() as u32 * 2;
        v = v.iter().flat_map(|&s| [s, n + 1 - s]).collect();
    }
    v
}

/// Bit-reversal permutation of `0..pairs`, for a power-of-two `pairs`.
pub fn pair_order(pairs: u32) -> Vec<u32> {
    let bits = pairs.trailing_zeros();
    (0..pairs)
        .map(|i| {
            if bits == 0 {
                0
            } else {
                i.reverse_bits() >> (32 - bits)
            }
        })
        .collect()
}

/// Same inputs and seed give an identical result. The second value holds the draw numbers `1..=n`
/// in bracket order.
pub fn draw(entrants: &[DrawEntrant], mode: DrawMode, seed: u64) -> Result<Drawn, BracketError> {
    if entrants.is_empty() {
        return Err(BracketError::Empty);
    }
    for manual in [ManualSeed::Top, ManualSeed::Bottom] {
        if entrants.iter().filter(|e| e.seed == Some(manual)).count() > 1 {
            return Err(BracketError::DuplicateManualSeed(manual));
        }
    }
    match mode {
        DrawMode::Spread => spread_draw(entrants, seed),
        // Task 10 replaces this arm with the legacy layout; until then there is no bracket to give.
        DrawMode::Legacy => Err(BracketError::Empty),
    }
}

fn spread_draw(entrants: &[DrawEntrant], seed: u64) -> Result<Drawn, BracketError> {
    let depth = Bracket::size_for(entrants.len());
    let size = 1usize << depth;
    let mut rng = ChaCha8Rng::seed_from_u64(seed);

    let mut order: Vec<Option<&DrawEntrant>> = grouped_order(entrants, &mut rng)
        .into_iter()
        .map(Some)
        .collect();
    order.resize(size, None);
    let layout = if size == 1 {
        order
    } else {
        spread_pairs(order, size / 2)
            .into_iter()
            .flatten()
            .collect()
    };

    // Direct placement: `draw` derives walkovers once, after every entrant is in (ruling P8).
    let mut bracket = Bracket::empty(depth);
    for (position, entrant) in (0u32..).zip(&layout) {
        if let Some(entrant) = entrant {
            if let Some(held) = bracket.start_slot_of(entrant.id) {
                return Err(BracketError::Occupied(held));
            }
            let r = SlotRef {
                round: depth,
                position,
            };
            bracket.set_slot(
                r,
                Slot {
                    entrant: Some(entrant.id),
                    outcome: Outcome::None,
                },
            );
        }
    }
    bracket.derive_walkovers();
    bracket.sync_bouts(); // Numbers every bout canonically (ruling P9).

    let numbers = layout.iter().flatten().map(|e| e.id).zip(1u16..).collect();
    let keys: BTreeMap<_, _> = entrants.iter().map(|e| (e.id, e.key.clone())).collect();
    let key_list: Vec<_> = entrants.iter().map(|e| e.key.clone()).collect();
    let unavoidable_conflicts = min_possible_conflicts(&key_list, size);
    let actual_conflicts = round_one_conflicts(&bracket, &keys);
    debug_assert_eq!(actual_conflicts, unavoidable_conflicts);
    let walkovers = bracket
        .slots
        .iter()
        .flatten()
        .filter(|slot| slot.outcome == Outcome::Walkover)
        .count() as u32;
    let report = DrawReport {
        mode: DrawMode::Spread,
        seed,
        entrants: entrants.len() as u32,
        size: size as u32,
        walkovers,
        unavoidable_conflicts,
        actual_conflicts,
        rule_notes: Vec::new(),
    };
    Ok((bracket, numbers, report))
}

/// Sorts the seeded entrants to the front of everything, then of their group.
fn seed_rank(entrant: &DrawEntrant) -> u8 {
    match entrant.seed {
        Some(ManualSeed::Top) => 0,
        Some(ManualSeed::Bottom) => 1,
        None => 2,
    }
}

/// Step 2 of the spread: the sequence `S` without its byes. Groups by key, largest first, each
/// `None` key its own group; the seeded groups then move to the front. Shuffling before a stable
/// sort makes the rng break the ties, so the result does not depend on the platform.
fn grouped_order<'a>(entrants: &'a [DrawEntrant], rng: &mut ChaCha8Rng) -> Vec<&'a DrawEntrant> {
    let mut by_key: BTreeMap<&MatchKey, Vec<&DrawEntrant>> = BTreeMap::new();
    let mut groups = Vec::new();
    for entrant in entrants {
        match &entrant.key {
            Some(key) => by_key.entry(key).or_default().push(entrant),
            None => groups.push(vec![entrant]),
        }
    }
    groups.extend(by_key.into_values());
    groups.shuffle(rng);
    groups.sort_by_key(|group| Reverse(group.len()));
    for group in &mut groups {
        group.shuffle(rng);
        group.sort_by_key(|entrant| seed_rank(entrant));
    }
    groups.sort_by_key(|group| group.iter().map(|entrant| seed_rank(entrant)).min());
    groups.into_iter().flatten().collect()
}

/// Steps 3 to 6 of the spread: `order` is `S` with its byes, of length `2 * pairs`, `pairs >= 1`.
/// Returns the pairs by bracket position, red first.
fn spread_pairs(
    mut order: Vec<Option<&DrawEntrant>>,
    pairs: usize,
) -> Vec<[Option<&DrawEntrant>; 2]> {
    let seed_at = |order: &[Option<&DrawEntrant>], i: usize| {
        order.get(i).copied().flatten().and_then(|e| e.seed)
    };
    // Top's group fills exactly the first half, so Top would face Bottom and they could not reach
    // both edges. Bottom's new opponent is in Top's group, so no same-key pair appears.
    if pairs >= 2
        && seed_at(&order, 0) == Some(ManualSeed::Top)
        && seed_at(&order, pairs) == Some(ManualSeed::Bottom)
    {
        order.swap(pairs, pairs + 1);
    }

    // A group in a run of at most `pairs` positions has no same-key pair; bit-reversal sends
    // consecutive members of the largest group to opposite halves, then opposite quarters.
    let (firsts, seconds) = order.split_at(pairs);
    let mut placed: Vec<(u32, [Option<&DrawEntrant>; 2])> = pair_order(pairs as u32)
        .into_iter()
        .zip(firsts.iter().zip(seconds))
        .map(|(position, (&first, &second))| (position, [first, second]))
        .collect();
    placed.sort_by_key(|(position, _)| *position);
    let mut layout: Vec<_> = placed.into_iter().map(|(_, pair)| pair).collect();

    move_seeded_pair(&mut layout, ManualSeed::Top, 0, 0);
    move_seeded_pair(&mut layout, ManualSeed::Bottom, pairs - 1, 1);
    layout
}

/// Seeds move whole pairs, which keeps every round-one pairing. `side` is 0 for red, 1 for blue.
fn move_seeded_pair(
    layout: &mut [[Option<&DrawEntrant>; 2]],
    manual: ManualSeed,
    target: usize,
    side: usize,
) {
    let is_seeded =
        |entrant: &Option<&DrawEntrant>| entrant.is_some_and(|e| e.seed == Some(manual));
    let Some(found) = layout.iter().position(|pair| pair.iter().any(&is_seeded)) else {
        return;
    };
    layout.swap(found, target);
    if let Some(pair) = layout.get_mut(target) {
        if !pair.get(side).is_some_and(is_seeded) {
            pair.swap(0, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bracket::separation::separation_key;
    use crate::bracket::BoutKey;
    use crate::{Affiliation, SeparationLevel};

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

    fn seeded(i: i64, key: Option<&str>, seed: ManualSeed) -> DrawEntrant {
        DrawEntrant {
            seed: Some(seed),
            ..ent(i, key)
        }
    }

    /// `first` entrants of club "a" followed by `second` of club "b".
    fn clubs(first: i64, second: i64) -> Vec<DrawEntrant> {
        (1..=first)
            .map(|i| ent(i, Some("a")))
            .chain((1..=second).map(|i| ent(first + i, Some("b"))))
            .collect()
    }

    fn entry_round(b: &Bracket) -> Vec<Option<i64>> {
        b.slots[usize::from(b.depth)]
            .iter()
            .map(|slot| slot.entrant.map(|e| e.0))
            .collect()
    }

    fn assert_no_bye_meets_a_bye(b: &Bracket) {
        for pair in b.slots[usize::from(b.depth)].chunks(2) {
            assert!(pair.iter().any(|slot| slot.entrant.is_some()), "bye vs bye");
        }
    }

    // --- Orders ---

    #[test]
    fn seed_and_pair_orders() {
        assert_eq!(seed_order(8), vec![1, 8, 4, 5, 2, 7, 3, 6]);
        assert_eq!(seed_order(1), vec![1]);
        assert_eq!(pair_order(8), vec![0, 4, 2, 6, 1, 5, 3, 7]);
        assert_eq!(pair_order(1), vec![0]);
    }

    // --- Sizes ---

    #[test]
    fn single_entrant() {
        let (b, nums, r) = draw(&[ent(1, None)], DrawMode::Spread, 7).unwrap();
        assert_eq!(b.depth, 0);
        assert_eq!(b.slots[0][0].entrant, Some(id(1)));
        assert!(b.pending_bouts().is_empty());
        assert_eq!(nums, vec![(id(1), 1)]);
        assert_eq!(r.walkovers, 0);
    }

    #[test]
    fn empty_is_error() {
        assert_eq!(
            draw(&[], DrawMode::Spread, 1).err(),
            Some(BracketError::Empty)
        );
    }

    #[test]
    fn thirty_three_entrants() {
        // 33 in 64 slots: 31 byes, 31 walkovers, one real round-6 bout. Fifteen round-5 pairs are
        // two walkovers, known already; the sixteenth waits for that bout's winner (ruling P4).
        let e: Vec<_> = (1..=33).map(|i| ent(i, None)).collect();
        let (b, _, r) = draw(&e, DrawMode::Spread, 3).unwrap();
        assert_eq!(b.depth, 6);
        assert_eq!(r.walkovers, 31);
        assert_eq!(r.entrants, 33);
        assert_eq!(r.size, 64);
        let pending = b.pending_bouts();
        let in_round = |wanted: u8| {
            pending
                .iter()
                .filter(|key| matches!(key, BoutKey::Main { round, .. } if *round == wanted))
                .count()
        };
        assert_eq!(in_round(6), 1);
        assert_eq!(in_round(5), 15);
        assert_eq!(pending.len(), 16);
    }

    #[test]
    fn bouts_are_numbered_canonically() {
        // Five in eight: one real pair in round 3 is number 1, then the round-2 pairs in order
        // (ruling P9). Only the complete round-2 pair has a `Bout` yet.
        let e: Vec<_> = (1..=5).map(|i| ent(i, None)).collect();
        let (b, _, _) = draw(&e, DrawMode::Spread, 11).unwrap();
        assert_eq!(b.bouts.len(), 2);
        let pending = b.pending_bouts();
        assert!(matches!(pending[0], BoutKey::Main { round: 3, .. }));
        assert_eq!(b.bouts[&pending[0]].number, 1);
        let BoutKey::Main { round: 2, pair } = pending[1] else {
            panic!("expected a round-2 pair, got {:?}", pending[1]);
        };
        assert_eq!(b.bouts[&pending[1]].number, 2 + pair);
    }

    // --- Reproducibility ---

    #[test]
    fn same_seed_same_bracket() {
        for n in [4, 5, 8, 16, 33] {
            let e: Vec<_> = (1..=n).map(|i| ent(i, None)).collect();
            let first = draw(&e, DrawMode::Spread, 42).unwrap();
            assert_eq!(draw(&e, DrawMode::Spread, 42).unwrap(), first);
            let other = draw(&e, DrawMode::Spread, 43).unwrap();
            assert_ne!(other.0, first.0, "n = {n}");
        }
    }

    /// Pins one concrete arrangement. A `rand` or `rand_chacha` upgrade that changes the stream or
    /// the shuffle would silently change every draw for the same seed, so a published draw could no
    /// longer be reproduced. If this fails after an upgrade, reconsider the upgrade: do not just
    /// update the expected values.
    #[test]
    fn seed_42_arrangement_is_pinned() {
        let e = vec![
            ent(1, Some("a")),
            ent(2, Some("a")),
            ent(3, Some("a")),
            ent(4, Some("b")),
            ent(5, Some("b")),
            ent(6, Some("c")),
            ent(7, Some("d")),
            ent(8, None),
            ent(9, None),
            ent(10, None),
            ent(11, None),
        ];
        let (b, _, _) = draw(&e, DrawMode::Spread, 42).unwrap();
        let expected = [
            Some(1),
            Some(8),
            Some(4),
            None,
            Some(3),
            Some(10),
            Some(9),
            None,
            Some(2),
            Some(11),
            Some(7),
            None,
            Some(5),
            None,
            Some(6),
            None,
        ];
        assert_eq!(entry_round(&b), expected);
    }

    // --- Separation ---

    #[test]
    fn all_one_club_reports_conflicts() {
        let (_, _, r) = draw(&clubs(8, 0), DrawMode::Spread, 5).unwrap();
        assert_eq!(r.unavoidable_conflicts, 4);
        assert_eq!(r.actual_conflicts, 4);
    }

    #[test]
    fn two_clubs_five_three_are_separated() {
        let (_, _, r) = draw(&clubs(5, 3), DrawMode::Spread, 5).unwrap();
        assert_eq!(r.unavoidable_conflicts, 1, "5 > 4 pairs");
        assert_eq!(r.actual_conflicts, 1);
        let (_, _, r) = draw(&clubs(4, 4), DrawMode::Spread, 5).unwrap();
        assert_eq!(r.unavoidable_conflicts, 0);
        assert_eq!(r.actual_conflicts, 0);
    }

    #[test]
    fn none_keys_are_their_own_groups() {
        let e: Vec<_> = (1..=8).map(|i| ent(i, None)).collect();
        let (b, _, r) = draw(&e, DrawMode::Spread, 5).unwrap();
        assert_eq!(r.unavoidable_conflicts, 0);
        assert_eq!(r.actual_conflicts, 0);
        let keys: BTreeMap<_, _> = e.iter().map(|x| (x.id, None)).collect();
        assert_eq!(round_one_conflicts(&b, &keys), 0);
    }

    #[test]
    fn conflict_counts() {
        let a = Some(MatchKey::of("a"));
        let b = Some(MatchKey::of("b"));
        assert_eq!(min_possible_conflicts(&[], 0), 0);
        assert_eq!(
            min_possible_conflicts(std::slice::from_ref(&a), 1),
            0,
            "size < 2 (P6)"
        );
        assert_eq!(min_possible_conflicts(&[a.clone(), a.clone()], 2), 1);
        assert_eq!(
            min_possible_conflicts(&[a.clone(), a.clone(), a.clone(), b, None], 8),
            0
        );
        assert_eq!(min_possible_conflicts(&[None, None, None], 4), 0);

        let mut bracket = Bracket::empty(2);
        for (position, i) in [(0, 1), (1, 2), (2, 3), (3, 4)] {
            let r = SlotRef { round: 2, position };
            bracket.place_entrant(r, id(i)).unwrap();
        }
        let keys: BTreeMap<_, _> = [
            (id(1), a.clone()),
            (id(2), a.clone()),
            (id(3), a),
            (id(4), None),
        ]
        .into_iter()
        .collect();
        assert_eq!(round_one_conflicts(&bracket, &keys), 1);
    }

    #[test]
    fn separation_level_none_gives_no_keys() {
        let a = Affiliation {
            club: "Тигр".into(),
            region: "Мордовия".into(),
            ..Default::default()
        };
        assert_eq!(separation_key(&a, SeparationLevel::None), None);
        assert_eq!(
            separation_key(&a, SeparationLevel::Club),
            Some(MatchKey::of("тигр"))
        );
        assert_eq!(
            separation_key(&Affiliation::default(), SeparationLevel::Club),
            None
        );
        assert_eq!(separation_key(&a, SeparationLevel::Coach), None); // field empty
    }

    #[test]
    fn each_separation_level_reads_its_field() {
        let a = Affiliation {
            district: "ПФО".into(),
            region: "Мордовия".into(),
            department: "Динамо".into(),
            club: "Тигр".into(),
            city: "Саранск".into(),
            coach: "Иванов".into(),
        };
        let of = |s| Some(MatchKey::of(s));
        assert_eq!(separation_key(&a, SeparationLevel::Region), of("Мордовия"));
        assert_eq!(
            separation_key(&a, SeparationLevel::Department),
            of("Динамо")
        );
        assert_eq!(separation_key(&a, SeparationLevel::District), of("ПФО"));
        assert_eq!(separation_key(&a, SeparationLevel::Coach), of("Иванов"));
        assert_eq!(
            separation_key(&a, SeparationLevel::ClubAndRegion),
            Some(MatchKey::pair("Мордовия", "Тигр"))
        );
    }

    #[test]
    fn club_and_region_needs_both_fields() {
        let club_only = Affiliation {
            club: "Тигр".into(),
            ..Default::default()
        };
        let region_only = Affiliation {
            region: "Мордовия".into(),
            ..Default::default()
        };
        let blank_club = Affiliation {
            club: "   ".into(),
            ..Default::default()
        };
        assert_eq!(
            separation_key(&club_only, SeparationLevel::ClubAndRegion),
            None
        );
        assert_eq!(
            separation_key(&region_only, SeparationLevel::ClubAndRegion),
            None
        );
        assert_eq!(separation_key(&blank_club, SeparationLevel::Club), None);
    }

    // --- Manual seeds ---

    #[test]
    fn manual_seeds_go_to_top_and_bottom() {
        let mut e: Vec<_> = (1..=7).map(|i| ent(i, None)).collect();
        e[3].seed = Some(ManualSeed::Top);
        e[5].seed = Some(ManualSeed::Bottom);
        for seed in 0..50 {
            let (b, _, _) = draw(&e, DrawMode::Spread, seed).unwrap();
            assert_eq!(b.slots[3][0].entrant, Some(id(4)));
            assert_eq!(b.slots[3][7].entrant, Some(id(6)));
        }
    }

    #[test]
    fn manual_seeds_in_small_sizes() {
        for seed in 0..50 {
            let one = [seeded(1, None, ManualSeed::Bottom)];
            let (b, _, _) = draw(&one, DrawMode::Spread, seed).unwrap();
            assert_eq!(b.slots[0][0].entrant, Some(id(1)));

            let two = [
                seeded(1, None, ManualSeed::Bottom),
                seeded(2, None, ManualSeed::Top),
            ];
            let (b, _, _) = draw(&two, DrawMode::Spread, seed).unwrap();
            assert_eq!(b.slots[1][0].entrant, Some(id(2)));
            assert_eq!(b.slots[1][1].entrant, Some(id(1)));

            let bottom_only = [ent(1, None), seeded(2, None, ManualSeed::Bottom)];
            let (b, _, _) = draw(&bottom_only, DrawMode::Spread, seed).unwrap();
            assert_eq!(b.slots[1][1].entrant, Some(id(2)));

            let three = [
                seeded(1, None, ManualSeed::Bottom),
                ent(2, None),
                seeded(3, None, ManualSeed::Top),
            ];
            let (b, _, _) = draw(&three, DrawMode::Spread, seed).unwrap();
            assert_eq!(b.slots[2][0].entrant, Some(id(3)));
            assert_eq!(b.slots[2][3].entrant, Some(id(1)));
            assert_no_bye_meets_a_bye(&b);
        }
    }

    #[test]
    fn seeds_sharing_a_group_keep_the_separation() {
        let mut e = clubs(5, 3);
        e[0].seed = Some(ManualSeed::Top);
        e[1].seed = Some(ManualSeed::Bottom);
        for seed in 0..50 {
            let (b, _, r) = draw(&e, DrawMode::Spread, seed).unwrap();
            assert_eq!(b.slots[3][0].entrant, Some(id(1)));
            assert_eq!(b.slots[3][7].entrant, Some(id(2)));
            assert_eq!(r.actual_conflicts, 1);
        }
    }

    #[test]
    fn top_group_of_exactly_half_never_faces_bottom() {
        // Step 3: with Top's group filling exactly the first half, Bottom would be Top's opponent.
        for (first, second) in [(4, 4), (4, 1), (2, 2), (2, 1)] {
            let mut e = clubs(first, second);
            e[0].seed = Some(ManualSeed::Top);
            e[first as usize].seed = Some(ManualSeed::Bottom);
            let last = e.len().next_power_of_two() - 1;
            let depth = usize::from(Bracket::size_for(e.len()));
            for seed in 0..50 {
                let (b, _, r) = draw(&e, DrawMode::Spread, seed).unwrap();
                assert_eq!(b.slots[depth][0].entrant, Some(id(1)));
                assert_eq!(b.slots[depth][last].entrant, Some(id(first + 1)));
                assert_eq!(r.actual_conflicts, 0, "{first}+{second}");
                assert_no_bye_meets_a_bye(&b);
            }
        }
    }

    #[test]
    fn duplicate_seed_is_refused() {
        let e = [
            seeded(1, None, ManualSeed::Top),
            seeded(2, None, ManualSeed::Top),
            ent(3, None),
        ];
        assert_eq!(
            draw(&e, DrawMode::Spread, 1).err(),
            Some(BracketError::DuplicateManualSeed(ManualSeed::Top))
        );
        let e = [
            seeded(1, None, ManualSeed::Bottom),
            seeded(2, None, ManualSeed::Bottom),
        ];
        assert_eq!(
            draw(&e, DrawMode::Spread, 1).err(),
            Some(BracketError::DuplicateManualSeed(ManualSeed::Bottom))
        );
    }

    #[test]
    fn a_repeated_entrant_is_refused() {
        // Same rule as `place_entrant`: one entrant, one starting slot.
        let e = [ent(1, None), ent(2, None), ent(1, None)];
        assert!(matches!(
            draw(&e, DrawMode::Spread, 1),
            Err(BracketError::Occupied(_))
        ));
    }

    // --- Report ---

    #[test]
    fn spread_report_has_no_rule_notes() {
        let e: Vec<_> = (1..=5).map(|i| ent(i, None)).collect();
        let (_, _, r) = draw(&e, DrawMode::Spread, 9).unwrap();
        assert_eq!(
            r,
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
    }

    #[test]
    fn draw_numbers_follow_bracket_order() {
        let e: Vec<_> = (1..=11).map(|i| ent(i, None)).collect();
        let (b, nums, _) = draw(&e, DrawMode::Spread, 13).unwrap();
        let top_to_bottom: Vec<(DivisionEntryId, u16)> = b.slots[4]
            .iter()
            .filter_map(|slot| slot.entrant)
            .zip(1..)
            .collect();
        assert_eq!(nums, top_to_bottom);
        assert_eq!(nums.len(), 11);
    }
}
