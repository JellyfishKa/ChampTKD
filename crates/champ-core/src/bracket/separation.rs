//! Separation keys: which entrants should not meet in the entry round.

use std::collections::BTreeMap;

use super::{Bracket, Slot};
use crate::{Affiliation, DivisionEntryId, MatchKey, SeparationLevel};

/// `None` for `SeparationLevel::None` or when a needed field is empty.
pub fn separation_key(a: &Affiliation, level: SeparationLevel) -> Option<MatchKey> {
    let key = |field: &str| Some(MatchKey::of(field)).filter(|k| !k.is_empty());
    match level {
        SeparationLevel::None => None,
        SeparationLevel::Club => key(&a.club),
        SeparationLevel::Region => key(&a.region),
        SeparationLevel::ClubAndRegion => {
            key(&a.region)?;
            key(&a.club)?;
            Some(MatchKey::pair(&a.region, &a.club))
        }
        SeparationLevel::Department => key(&a.department),
        SeparationLevel::District => key(&a.district),
        SeparationLevel::Coach => key(&a.coach),
        // The hierarchical draw compares all coach names after the initial spread.
        SeparationLevel::Hierarchy => a.coach.split(',').find_map(key),
    }
}

/// Pairs in the entry round whose entrants have equal `Some` keys.
pub fn round_one_conflicts(b: &Bracket, keys: &BTreeMap<DivisionEntryId, Option<MatchKey>>) -> u32 {
    let key_of = |slot: &Slot| {
        slot.entrant
            .and_then(|e| keys.get(&e))
            .and_then(Option::as_ref)
    };
    let entry_round = b
        .slots
        .get(usize::from(b.depth))
        .map_or(&[][..], Vec::as_slice);
    entry_round
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|[red, blue]| key_of(red).is_some_and(|key| key_of(blue) == Some(key)))
        .count() as u32
}

/// Only the largest `Some`-key group can force same-key pairs: `max(0, largest − size/2)`.
pub fn min_possible_conflicts(keys: &[Option<MatchKey>], size: usize) -> u32 {
    if size < 2 {
        return 0;
    }
    let mut groups: BTreeMap<&MatchKey, usize> = BTreeMap::new();
    for key in keys.iter().flatten() {
        *groups.entry(key).or_default() += 1;
    }
    let largest = groups.into_values().max().unwrap_or(0);
    largest.saturating_sub(size / 2) as u32
}
