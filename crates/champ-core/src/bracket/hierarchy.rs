//! Improve a spread draw while preserving its manual seeds, byes and festival part sizes.

use std::collections::BTreeMap;

use rand::{seq::IndexedRandom, SeedableRng};
use rand_chacha::ChaCha8Rng;

use super::draw::{place_spread_layout, DrawEntrant, Drawn};
use super::{BracketError, MAX_BRACKET_DEPTH};
use crate::{Affiliation, DivisionEntryId, MatchKey};

const CRITERIA: usize = 3;
const ROUNDS: usize = MAX_BRACKET_DEPTH as usize;
const COACH: u8 = 1;
const CLUB: u8 = 2;
const FEDERATION_OR_REGION: u8 = 4;
const EXHAUSTIVE_SWAP_LIMIT: usize = 48;
type Cost = [i32; CRITERIA * ROUNDS];

#[derive(Default)]
struct Keys {
    coaches: Vec<MatchKey>,
    club: Option<MatchKey>,
    federation: Option<MatchKey>,
    region: Option<MatchKey>,
}

impl Keys {
    fn from_affiliation(affiliation: &Affiliation) -> Self {
        let key = |value: &str| Some(MatchKey::of(value)).filter(|key| !key.is_empty());
        let mut coaches: Vec<_> = affiliation.coach.split(',').filter_map(key).collect();
        coaches.sort_unstable();
        coaches.dedup();
        Self {
            coaches,
            club: key(&affiliation.club),
            federation: key(&affiliation.federation),
            region: key(&affiliation.region),
        }
    }

    fn shared(&self, other: &Self) -> u8 {
        let matches = |a: &Option<MatchKey>, b: &Option<MatchKey>| a.is_some() && a == b;
        let coach = self
            .coaches
            .iter()
            .any(|coach| other.coaches.contains(coach));
        let club = matches(&self.club, &other.club);
        let federation_or_region =
            matches(&self.federation, &other.federation) || matches(&self.region, &other.region);
        u8::from(coach) * COACH
            + u8::from(club) * CLUB
            + u8::from(federation_or_region) * FEDERATION_OR_REGION
    }
}

struct Relations {
    keys: Vec<Keys>,
    table: Option<Vec<u8>>,
}

impl Relations {
    fn new(keys: Vec<Keys>) -> Self {
        // Cache pairs for normal tournament sizes and keep the memory bound for large core callers.
        let table = (keys.len() <= 2_000).then(|| {
            keys.iter()
                .enumerate()
                .flat_map(|(a, left)| keys[..a].iter().map(|right| left.shared(right)))
                .collect()
        });
        Self { keys, table }
    }

    fn shared(&self, a: usize, b: usize) -> u8 {
        let (a, b) = (a.max(b), a.min(b));
        match &self.table {
            Some(table) => table[a * (a - 1) / 2 + b],
            None => self.keys[a].shared(&self.keys[b]),
        }
    }
}

/// First possible meeting, counting from round one (siblings differ only in their lowest bit).
fn meeting_index(a: usize, b: usize) -> usize {
    (a ^ b).ilog2() as usize
}

fn cost_change(positions: &[usize], relations: &Relations, a: usize, b: usize) -> Cost {
    let mut change = [0; CRITERIA * ROUNDS];
    for (other, &position) in positions.iter().enumerate() {
        if other == a || other == b {
            continue;
        }
        let first = relations.shared(a, other);
        let second = relations.shared(b, other);
        if first == second {
            continue;
        }
        let was = meeting_index(positions[a], position);
        let becomes = meeting_index(positions[b], position);
        for criterion in 0..CRITERIA {
            let bit = 1 << criterion;
            let difference = i32::from(first & bit != 0) - i32::from(second & bit != 0);
            change[criterion * ROUNDS + was] -= difference;
            change[criterion * ROUNDS + becomes] += difference;
        }
    }
    change
}

fn separate(positions: &mut [usize], movable: &[usize], relations: &Relations, seed: u64) {
    let no_change = [0; CRITERIA * ROUNDS];
    if movable.len() <= EXHAUSTIVE_SWAP_LIMIT {
        // Keep the best available improvement per pass. Compare all coach rounds before any
        // club round, and all club rounds before federation or region.
        for _ in 0..movable.len() {
            let mut best = no_change;
            let mut swap = None;
            for (index, &a) in movable.iter().enumerate() {
                for &b in &movable[index + 1..] {
                    let change = cost_change(positions, relations, a, b);
                    if change < best {
                        best = change;
                        swap = Some((a, b));
                    }
                }
            }
            let Some((a, b)) = swap else { break };
            positions.swap(a, b);
        }
    } else {
        // Bound the work for large brackets. The seed still determines all choices.
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let trials = (8 * movable.len()).min(8_000_000 / positions.len());
        for _ in 0..trials {
            let [a, b] = movable.sample_array(&mut rng).unwrap_or_default();
            if a != b && cost_change(positions, relations, a, b) < no_change {
                positions.swap(a, b);
            }
        }
    }
}

pub(crate) fn improve_draw(
    drawn: Drawn,
    entrants: &[DrawEntrant],
    affiliations: &BTreeMap<DivisionEntryId, &Affiliation>,
    seed: u64,
) -> Result<Drawn, BracketError> {
    if entrants.len() < 2 {
        return Ok(drawn);
    }
    let bracket = &drawn.0;
    let depth = bracket.depth;
    let entry_round = &bracket.slots[usize::from(depth)];
    let position_by_id: BTreeMap<_, _> = entry_round
        .iter()
        .enumerate()
        .filter_map(|(position, slot)| slot.entrant.map(|entrant| (entrant, position)))
        .collect();
    let mut positions = entrants
        .iter()
        .map(|entrant| position_by_id[&entrant.id])
        .collect::<Vec<_>>();
    let movable: Vec<_> = entrants
        .iter()
        .enumerate()
        .filter_map(|(index, entrant)| entrant.seed.is_none().then_some(index))
        .collect();
    let relations = Relations::new(
        entrants
            .iter()
            .map(|e| {
                affiliations
                    .get(&e.id)
                    .map_or_else(Keys::default, |affiliation| {
                        Keys::from_affiliation(affiliation)
                    })
            })
            .collect(),
    );
    separate(&mut positions, &movable, &relations, seed);

    let mut layout = vec![None; entry_round.len()];
    let mut indexes = vec![None; entry_round.len()];
    for (index, &position) in positions.iter().enumerate() {
        layout[position] = Some(&entrants[index]);
        indexes[position] = Some(index);
    }
    let festival = drawn.0.festival;
    let capacity = festival
        .as_ref()
        .map_or(layout.len(), |parts| 4 * parts.roots.len());
    let (mut bracket, numbers, mut report) =
        place_spread_layout(entrants, depth, &layout, capacity, seed)?;
    bracket.festival = festival;
    report.actual_conflicts = indexes
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|pair| {
            pair[0]
                .zip(pair[1])
                .is_some_and(|(a, b)| relations.shared(a, b) & COACH != 0)
        })
        .count() as u32;
    let mut coach_sizes = BTreeMap::<_, usize>::new();
    for coach in relations.keys.iter().flat_map(|keys| &keys.coaches) {
        *coach_sizes.entry(coach).or_default() += 1;
    }
    let largest = coach_sizes.into_values().max().unwrap_or(0);
    report.unavoidable_conflicts = largest.saturating_sub(capacity / 2) as u32;
    Ok((bracket, numbers, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{draw, draw_festival, DrawMode, ManualSeed};

    fn affinity(coach: &str, club: &str, federation: &str, region: &str) -> Affiliation {
        Affiliation {
            coach: coach.into(),
            club: club.into(),
            federation: federation.into(),
            region: region.into(),
            ..Affiliation::default()
        }
    }

    fn entrants(n: i64) -> Vec<DrawEntrant> {
        (1..=n)
            .map(|id| DrawEntrant {
                id: DivisionEntryId(id),
                key: None,
                seed: None,
            })
            .collect()
    }

    fn position(bracket: &crate::Bracket, id: i64) -> usize {
        bracket.slots[usize::from(bracket.depth)]
            .iter()
            .position(|slot| slot.entrant == Some(DivisionEntryId(id)))
            .unwrap()
    }

    #[test]
    fn coach_club_and_federation_pairs_can_all_wait_for_the_final() {
        let entrants = entrants(8);
        let values = [
            affinity("Иванов, Ковалёв", "", "", ""),
            affinity("ковалев", "", "", ""),
            affinity("", "Клуб 1", "", ""),
            affinity("", "клуб 1", "", ""),
            affinity("", "", "Федерация", "Мордовия"),
            affinity("", "", "федерация", "Пенза"),
            affinity("", "", "", "Татарстан"),
            affinity("", "", "", "татарстан"),
        ];
        let affiliations = entrants
            .iter()
            .zip(&values)
            .map(|(e, a)| (e.id, a))
            .collect();
        for seed in 0..16 {
            let base = draw(&entrants, DrawMode::Spread, seed).unwrap();
            let improved = improve_draw(base.clone(), &entrants, &affiliations, seed).unwrap();
            assert_eq!(
                improve_draw(base, &entrants, &affiliations, seed).unwrap(),
                improved
            );
            let (bracket, _, report) = improved;
            for (left, right) in [(1, 2), (3, 4), (5, 6), (7, 8)] {
                assert_eq!(
                    meeting_index(position(&bracket, left), position(&bracket, right)),
                    2
                );
            }
            assert_eq!(report.actual_conflicts, 0);
        }
    }

    #[test]
    fn a_later_coach_meeting_beats_an_earlier_club_meeting() {
        let values = [
            affinity("Иванов", "Клуб", "", ""),
            affinity("Иванов", "", "", ""),
            affinity("", "Клуб", "", ""),
            Affiliation::default(),
        ];
        let relations = Relations::new(values.iter().map(Keys::from_affiliation).collect());
        let delta = cost_change(&[0, 1, 2, 3], &relations, 1, 2);
        assert_eq!(delta[0], -1);
        assert_eq!(delta[ROUNDS], 1);
        assert!(delta < [0; CRITERIA * ROUNDS]);
    }

    #[test]
    fn festival_keeps_seed_slots_byes_and_part_sizes() {
        let mut entrants = entrants(7);
        entrants[0].seed = Some(ManualSeed::Top);
        entrants[6].seed = Some(ManualSeed::Bottom);
        let same = affinity("Иванов", "Клуб", "Федерация", "Регион");
        let affiliations = entrants.iter().take(4).map(|e| (e.id, &same)).collect();
        let base = draw_festival(&entrants, 17).unwrap();
        let improved = improve_draw(base.clone(), &entrants, &affiliations, 17).unwrap();
        for id in [1, 7] {
            assert_eq!(position(&base.0, id), position(&improved.0, id));
        }
        assert_eq!(base.0.festival, improved.0.festival);
        assert_eq!(base.2.walkovers, improved.2.walkovers);
        let occupied = |bracket: &crate::Bracket| {
            bracket.slots[usize::from(bracket.depth)]
                .iter()
                .map(|slot| slot.entrant.is_some())
                .collect::<Vec<_>>()
        };
        assert_eq!(occupied(&base.0), occupied(&improved.0));
    }
}
