//! Properties of the spread draw over random fields.

use std::collections::{BTreeMap, BTreeSet};

use champ_core::{
    draw, draw_festival, min_possible_conflicts, places, round_one_conflicts, seed_order, Attempt,
    AttemptOutcome, AttemptScores, Bout, BoutKey, Bracket, BracketError, DivisionEntryId,
    DrawEntrant, DrawMode, DrawReport, ManualSeed, MatchKey, Outcome, Place, ProtestId,
    RevertCause, Side, WinMethod,
};
use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use proptest::sample::Index;

/// `clubs[i]` is the club of entrant `i + 1`; a Top or Bottom index picks a seeded entrant.
fn build(clubs: &[u8], top: Option<usize>, bottom: Option<usize>) -> Vec<DrawEntrant> {
    clubs
        .iter()
        .enumerate()
        .map(|(i, club)| DrawEntrant {
            id: DivisionEntryId(i as i64 + 1),
            key: Some(MatchKey::of(&format!("club {club}"))),
            seed: if top == Some(i) {
                Some(ManualSeed::Top)
            } else if bottom == Some(i) {
                Some(ManualSeed::Bottom)
            } else {
                None
            },
        })
        .collect()
}

/// n in 1..=70, keys from 1..=6 clubs, seed any u64, no manual seeds.
fn unseeded_field() -> impl Strategy<Value = (Vec<DrawEntrant>, u64)> {
    (1usize..=70, 1u8..=6)
        .prop_flat_map(|(n, clubs)| (vec(0..clubs, n), any::<u64>()))
        .prop_map(|(clubs, seed)| (build(&clubs, None, None), seed))
}

/// As `unseeded_field`, with optional Top and Bottom on random entrants.
fn seeded_field() -> impl Strategy<Value = (Vec<DrawEntrant>, u64)> {
    (1usize..=70, 1u8..=6)
        .prop_flat_map(|(n, clubs)| {
            (
                vec(0..clubs, n),
                option::of(0..n),
                option::of(0..n),
                any::<u64>(),
            )
        })
        .prop_map(|(clubs, top, bottom, seed)| (build(&clubs, top, bottom), seed))
}

fn draw_mode() -> impl Strategy<Value = DrawMode> {
    prop_oneof![Just(DrawMode::Spread), Just(DrawMode::Legacy)]
}

fn spread(entrants: &[DrawEntrant], seed: u64) -> (Bracket, DrawReport) {
    let (bracket, _, report) = draw(entrants, DrawMode::Spread, seed).unwrap();
    (bracket, report)
}

fn entry_round(b: &Bracket) -> &[champ_core::Slot] {
    &b.slots[usize::from(b.depth)]
}

fn seeded_id(entrants: &[DrawEntrant], seed: ManualSeed) -> Option<DivisionEntryId> {
    entrants.iter().find(|e| e.seed == Some(seed)).map(|e| e.id)
}

fn assert_separation_is_optimal(entrants: &[DrawEntrant], seed: u64) -> Result<(), TestCaseError> {
    let (b, report) = spread(entrants, seed);
    let keys: BTreeMap<_, _> = entrants.iter().map(|e| (e.id, e.key.clone())).collect();
    let key_list: Vec<_> = entrants.iter().map(|e| e.key.clone()).collect();
    let actual = round_one_conflicts(&b, &keys);
    prop_assert_eq!(report.actual_conflicts, actual);
    prop_assert_eq!(actual, min_possible_conflicts(&key_list, 1usize << b.depth));
    prop_assert_eq!(report.unavoidable_conflicts, actual);
    Ok(())
}

/// Draws, then plays every bout in pending order; `choices` cycle through (blue wins, tie first).
/// Returns the fresh bracket, the finished one and every attempt in the order it was recorded.
fn play_out(
    entrants: &[DrawEntrant],
    mode: DrawMode,
    seed: u64,
    third_place: bool,
    choices: &[(bool, bool)],
) -> (Bracket, Bracket, Vec<(BoutKey, Attempt)>) {
    let (mut fresh, _, _) = draw(entrants, mode, seed).unwrap();
    if third_place && fresh.depth >= 2 {
        fresh.set_third_place_match(true).unwrap();
    }
    let mut played = fresh.clone();
    let mut recorded = Vec::new();
    let mut choices = choices.iter().cycle();
    while let Some(&key) = played.pending_bouts().first() {
        let &(blue_wins, tie_first) = choices.next().unwrap();
        if tie_first {
            let tie = Attempt {
                seq: 1,
                scores: AttemptScores::None,
                outcome: AttemptOutcome::Tie,
                duration_seconds: None,
            };
            played.record_attempt(key, tie.clone()).unwrap();
            recorded.push((key, tie));
        }
        let side = if blue_wins { Side::Blue } else { Side::Red };
        played.decide(key, side, WinMethod::ManualEntry).unwrap();
        let attempt = played.bout(key).unwrap().attempts.last().unwrap().clone();
        recorded.push((key, attempt));
    }
    (fresh, played, recorded)
}

/// Plays up to `moves` pending bouts, each move picking the bout and the side.
fn play_some(b: &mut Bracket, moves: &[(Index, bool)]) {
    for (pick, blue_wins) in moves {
        let pending = b.pending_bouts();
        if pending.is_empty() {
            return;
        }
        let side = if *blue_wins { Side::Blue } else { Side::Red };
        b.decide(*pick.get(&pending), side, WinMethod::ManualEntry)
            .unwrap();
    }
}

fn played_bouts(b: &Bracket) -> Vec<Bout> {
    b.bouts
        .values()
        .filter(|bout| !bout.attempts.is_empty())
        .cloned()
        .collect()
}

/// Whoever is in the bracket and has not been on either side of a played bout.
fn unplayed_entrants(b: &Bracket) -> Vec<DivisionEntryId> {
    b.entrants()
        .into_iter()
        .filter(|e| {
            !played_bouts(b).iter().any(|bout| {
                let (red, blue) = b.bout_entrants(bout.key).unwrap();
                red == Some(*e) || blue == Some(*e)
            })
        })
        .collect()
}

/// The add either keeps every played bout and plays out to `n` decisive bouts with everyone placed,
/// or it refuses with nobody left unplayed and nothing changed.
fn check_late_entry(b: &Bracket) -> Result<(), TestCaseError> {
    let mut after = b.clone();
    let n = b.entrants().len();
    let late = DivisionEntryId(100_000);
    match after.add_entrant(late) {
        Ok(slot) => {
            prop_assert_eq!(after.slot(slot).unwrap().entrant, Some(late));
            for bout in played_bouts(b) {
                prop_assert_eq!(after.bout(bout.key).unwrap(), &bout);
            }
            let mut decided = played_bouts(&after).len();
            while let Some(&key) = after.pending_bouts().first() {
                after
                    .decide(key, Side::Red, WinMethod::ManualEntry)
                    .unwrap();
                decided += 1;
            }
            prop_assert_eq!(decided, n);
            let numbers: BTreeSet<u32> = after.bouts.values().map(|x| x.number).collect();
            prop_assert_eq!(numbers.len(), after.bouts.len());
            if after.festival.is_some() {
                // A loss inside a part wins no category place: the medals are the part's own.
                prop_assert_eq!(after.festival_medals().len(), n + 1);
                prop_assert_eq!(places(&after).len(), n + 1);
            } else {
                let held = places_held(&after, n + 1)?;
                prop_assert!(held.values().all(|&holders| holders == 1));
            }
        }
        Err(refused) => {
            prop_assert_eq!(refused, BracketError::NoLateEntryPoint);
            prop_assert_eq!(unplayed_entrants(b), Vec::new());
            prop_assert_eq!(&after, b);
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn a_late_entrant_keeps_every_played_bout(
        n in 1i64..=40,
        mode in draw_mode(),
        seed in any::<u64>(),
        moves in vec((any::<Index>(), any::<bool>()), 0..48),
    ) {
        let entrants = build(&vec![0; n as usize], None, None);
        let (mut b, _, _) = draw(&entrants, mode, seed).unwrap();
        play_some(&mut b, &moves);
        check_late_entry(&b)?;
    }

    #[test]
    fn a_late_entrant_keeps_every_played_bout_of_a_festival(
        n in 1i64..=40,
        seed in any::<u64>(),
        moves in vec((any::<Index>(), any::<bool>()), 0..48),
    ) {
        let entrants = build(&vec![0; n as usize], None, None);
        let (mut b, _, _) = draw_festival(&entrants, seed).unwrap();
        play_some(&mut b, &moves);
        check_late_entry(&b)?;
    }

    #[test]
    fn several_late_entrants_in_a_row_keep_the_places_complete(
        n in 1i64..=20,
        mode in draw_mode(),
        seed in any::<u64>(),
        moves in vec((any::<Index>(), any::<bool>()), 0..12),
        late in 1i64..=6,
    ) {
        let entrants = build(&vec![0; n as usize], None, None);
        let (mut b, _, _) = draw(&entrants, mode, seed).unwrap();
        play_some(&mut b, &moves);
        let mut added = 0;
        for id in 0..late {
            if b.add_entrant(DivisionEntryId(1000 + id)).is_ok() {
                added += 1;
            }
        }
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Blue, WinMethod::ManualEntry).unwrap();
        }
        let held = places_held(&b, n as usize + added)?;
        prop_assert!(held.values().all(|&holders| holders == 1));
    }

    #[test]
    fn every_entrant_exactly_once((entrants, seed) in seeded_field(), mode in draw_mode()) {
        let (b, _, _) = draw(&entrants, mode, seed).unwrap();
        let mut starting = Vec::new();
        for (round, slots) in b.slots.iter().enumerate() {
            for (position, slot) in slots.iter().enumerate() {
                let Some(held) = slot.entrant else { continue };
                if slot.outcome == Outcome::None {
                    starting.push(held);
                } else {
                    prop_assert!(matches!(slot.outcome, Outcome::Walkover | Outcome::Win));
                    let children = &b.slots[round + 1][position * 2..position * 2 + 2];
                    prop_assert!(children.iter().any(|child| child.entrant == Some(held)));
                }
            }
        }
        starting.sort_unstable();
        let input: Vec<DivisionEntryId> = entrants.iter().map(|e| e.id).collect();
        prop_assert_eq!(starting, input);
    }

    #[test]
    fn decisive_bouts_are_n_minus_one((entrants, seed) in seeded_field(), mode in draw_mode()) {
        let (mut b, _, _) = draw(&entrants, mode, seed).unwrap();
        let mut decided = 0;
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
            decided += 1;
        }
        prop_assert_eq!(decided, entrants.len() - 1);
    }

    #[test]
    fn advancement_replay_is_idempotent(
        (entrants, seed) in seeded_field(),
        mode in draw_mode(),
        third_place in any::<bool>(),
        choices in vec(any::<(bool, bool)>(), 1..16),
    ) {
        let (fresh, played, recorded) = play_out(&entrants, mode, seed, third_place, &choices);

        let mut replay = fresh;
        for (key, attempt) in &recorded {
            replay.record_attempt(*key, attempt.clone()).unwrap();
        }
        prop_assert_eq!(&replay, &played);

        for (key, attempt) in &recorded {
            replay.record_attempt(*key, attempt.clone()).unwrap();
        }
        prop_assert_eq!(&replay, &played);
    }

    #[test]
    fn undoing_everything_in_reverse_restores_the_draw(
        (entrants, seed) in seeded_field(),
        mode in draw_mode(),
        third_place in any::<bool>(),
        choices in vec(any::<(bool, bool)>(), 1..16),
    ) {
        let (fresh, mut played, recorded) = play_out(&entrants, mode, seed, third_place, &choices);
        for (key, _) in recorded.iter().rev() {
            played.undo_last_attempt(*key).unwrap();
        }
        prop_assert_eq!(played, fresh);
    }

    #[test]
    fn reopen_then_replay_restores(
        (entrants, seed) in seeded_field(),
        mode in draw_mode(),
        third_place in any::<bool>(),
        choices in vec(any::<(bool, bool)>(), 1..16),
        pick in any::<Index>(),
    ) {
        prop_assume!(entrants.len() >= 2);
        let (_, mut played, _) = play_out(&entrants, mode, seed, third_place, &choices);
        let table = places(&played);
        let numbers = |b: &Bracket| -> Vec<(BoutKey, u32)> {
            b.bouts.values().map(|bout| (bout.key, bout.number)).collect()
        };
        let before = numbers(&played);

        let keys: Vec<BoutKey> = played.bouts.keys().copied().collect();
        let key = *pick.get(&keys);
        let reverted = played.reopen_bout(key, RevertCause::Protest(ProtestId(1))).unwrap();
        prop_assert_eq!(reverted[0], key);
        prop_assert_eq!(numbers(&played), before.clone());

        for key in reverted {
            let side = played.bout(key).unwrap().reverted[0].winner.unwrap();
            played.decide(key, side, WinMethod::ManualEntry).unwrap();
        }
        prop_assert_eq!(places(&played), table);
        prop_assert_eq!(numbers(&played), before);
        prop_assert!(played.pending_bouts().is_empty());
    }

    #[test]
    fn byes_never_meet_byes((entrants, seed) in seeded_field()) {
        let (b, _) = spread(&entrants, seed);
        for pair in entry_round(&b).chunks(2) {
            prop_assert!(pair.iter().any(|slot| slot.entrant.is_some()));
        }
    }

    #[test]
    fn separation_is_optimal((entrants, seed) in seeded_field()) {
        assert_separation_is_optimal(&entrants, seed)?;
    }

    #[test]
    fn separation_is_optimal_without_seeds((entrants, seed) in unseeded_field()) {
        assert_separation_is_optimal(&entrants, seed)?;
    }

    #[test]
    fn seeds_land_on_the_edges((entrants, seed) in seeded_field()) {
        prop_assume!(entrants.len() >= 2);
        let (b, _) = spread(&entrants, seed);
        let entry = entry_round(&b);
        if let Some(top) = seeded_id(&entrants, ManualSeed::Top) {
            prop_assert_eq!(entry[0].entrant, Some(top));
        }
        if let Some(bottom) = seeded_id(&entrants, ManualSeed::Bottom) {
            prop_assert_eq!(entry[entry.len() - 1].entrant, Some(bottom));
        }
    }

    #[test]
    fn seeds_one_two_opposite_halves((entrants, seed) in unseeded_field()) {
        let mut sizes: BTreeMap<&MatchKey, usize> = BTreeMap::new();
        for key in entrants.iter().filter_map(|e| e.key.as_ref()) {
            *sizes.entry(key).or_default() += 1;
        }
        let largest = sizes.values().copied().max().unwrap_or(0);
        prop_assume!(entrants.len() >= 2 && largest >= 2);

        // S[0] is the red slot of pair position 0; S[1] the red slot of the first pair of the
        // lower half (for one pair: its blue slot). Both come from a largest group.
        let (b, _) = spread(&entrants, seed);
        let entry = entry_round(&b);
        let half = entry.len() / 2;
        let key_at = |position: usize| {
            let held = entry[position].entrant.unwrap();
            entrants.iter().find(|e| e.id == held).unwrap().key.as_ref().unwrap()
        };
        prop_assert_eq!(key_at(0), key_at(half));
        prop_assert_eq!(sizes[key_at(0)], largest);

        // The same promise in the printed layout: seeds 1 and 2 sit in opposite halves.
        let order = seed_order(entry.len() as u32);
        let at = |s: u32| order.iter().position(|&x| x == s).unwrap();
        prop_assert!(at(1) < half && at(2) >= half);
    }

    #[test]
    fn festival_plays_out((entrants, seed) in seeded_field()) {
        let (mut b, _, _) = draw_festival(&entrants, seed).unwrap();

        let parts = b.festival_parts();
        let sizes: Vec<usize> = parts.iter().map(|part| part.entrants.len()).collect();
        let (smallest, largest) = (sizes.iter().min().unwrap(), sizes.iter().max().unwrap());
        prop_assert!(*largest <= 4);
        prop_assert!(largest - smallest <= 1);
        let mut members: Vec<DivisionEntryId> = parts
            .iter()
            .flat_map(|part| part.entrants.iter().copied())
            .collect();
        members.sort_unstable();
        let input: Vec<DivisionEntryId> = entrants.iter().map(|e| e.id).collect();
        prop_assert_eq!(members, input);

        let layout = b.festival.clone().unwrap();
        if layout.main_round > 0 {
            for pair in 0..1u32 << (layout.main_round - 1) {
                prop_assert!(layout.roots.iter().any(|root| root.position / 2 == pair));
            }
        }

        let mut decided = 0;
        while let Some(&key) = b.pending_bouts().first() {
            b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
            decided += 1;
        }
        prop_assert_eq!(decided, entrants.len() - 1);
        let table = places(&b);
        prop_assert_eq!(table.values().filter(|&&p| p == Place::Exact(1)).count(), 1);
        prop_assert_eq!(b.festival_medals().len(), entrants.len());
    }

    #[test]
    fn places_partition(
        (entrants, seed) in seeded_field(),
        mode in draw_mode(),
        third_place in any::<bool>(),
        choices in vec(any::<(bool, bool)>(), 1..16),
    ) {
        let n = entrants.len();
        let (_, played, _) = play_out(&entrants, mode, seed, third_place, &choices);
        let table = places(&played);
        for entrant in &entrants {
            prop_assert!(table.contains_key(&entrant.id));
        }
        // A fresh draw is level: every value 1..=n is covered exactly once.
        let mut held = places_held(&played, n)?;
        held.retain(|&k, _| k as usize <= n);
        let expected: BTreeMap<u32, u32> = (1..=n as u32).map(|k| (k, 1)).collect();
        prop_assert_eq!(held, expected);
    }
}

/// `n` entrants placed: one gold, one silver, the bronze as the bouts gave it. Returns how many hold
/// each place value, a range counted from its start, where `SharedThird` covers 3 and 4. A bracket
/// with a late preliminary can leave a gap: a loser in its round is 9-16 however few are below 9.
fn places_held(played: &Bracket, n: usize) -> Result<BTreeMap<u32, u32>, TestCaseError> {
    let table = places(played);
    prop_assert_eq!(table.len(), n);
    let holders = |wanted: Place| table.values().filter(|&&p| p == wanted).count();
    prop_assert_eq!(holders(Place::Exact(1)), 1);
    prop_assert_eq!(holders(Place::Exact(2)), usize::from(n >= 2));
    if n >= 4 {
        let bronze = (
            holders(Place::SharedThird),
            holders(Place::Exact(3)),
            holders(Place::Exact(4)),
        );
        prop_assert!(bronze == (2, 0, 0) || bronze == (0, 1, 1));
    } else if n == 3 {
        prop_assert_eq!(holders(Place::SharedThird) + holders(Place::Exact(3)), 1);
        prop_assert_eq!(holders(Place::Exact(4)), 0);
    }

    let mut covered = BTreeMap::<u32, u32>::new();
    let mut ranges = BTreeMap::<(u16, u16), u32>::new();
    for place in table.values() {
        match *place {
            Place::Exact(k) => *covered.entry(u32::from(k)).or_default() += 1,
            Place::Range { from, to } => *ranges.entry((from, to)).or_default() += 1,
            _ => {}
        }
    }
    for ((from, to), count) in ranges {
        prop_assert!(count <= u32::from(to - from) + 1);
        for k in 0..count {
            *covered.entry(u32::from(from) + k).or_default() += 1;
        }
    }
    if holders(Place::SharedThird) > 0 {
        for k in [3u32, 4] {
            *covered.entry(k).or_default() += 1;
        }
    }
    Ok(covered)
}
