use std::collections::{BTreeMap, BTreeSet};

use champ_core::{
    meeting_pool, AthleteEntry, BoutKey, Bracket, Discipline, Division, DivisionEntryId, Outcome,
    Qualification, SlotRef, Team, TulName, TulsPerMeeting,
};
use champ_mat::views::entrant_tul_qualification;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
pub struct TulTiming {
    pub meetings: Vec<TulTimingMeeting>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TulTimingMeeting {
    pub tuls: u8,
    /// In performance order: the confirmed choice or the eligible options for each performance.
    pub programs: Vec<Vec<TulName>>,
}

pub(super) fn project(
    division: &Division,
    bracket: Option<&Bracket>,
    entries: &[AthleteEntry],
    teams: &[Team],
) -> Option<TulTiming> {
    if division.discipline != Discipline::Tul {
        return None;
    }
    let ranks: BTreeMap<_, _> = division
        .entrants
        .iter()
        .map(|e| {
            (
                e.id,
                entrant_tul_qualification(division, e.id, entries, teams),
            )
        })
        .collect();
    let meetings = match bracket {
        None => {
            let all: BTreeSet<_> = ranks.values().copied().collect();
            let pool = pool_between(&all, &all);
            let count = number_of_tuls(division.tuls_per_meeting);
            let meeting = TulTimingMeeting {
                tuls: count,
                programs: vec![pool; usize::from(count)],
            };
            vec![meeting; division.entrants.len().saturating_sub(1)]
        }
        Some(bracket) => bracket
            .scheduled_bouts()
            .into_iter()
            .map(|key| {
                let count = number_of_tuls(
                    bracket
                        .tuls_for(key, division.tuls_per_meeting)
                        .unwrap_or(division.tuls_per_meeting),
                );
                let [red, blue] = ranks_for_bout(bracket, key, &ranks);
                let pool = pool_between(&red, &blue);
                let planned = bracket
                    .bout(key)
                    .map_or(&[][..], |bout| bout.planned_tuls.as_slice());
                let programs = (1..=count)
                    .map(|pass_no| {
                        if let Some(choice) =
                            planned.iter().find(|choice| choice.pass_no == pass_no)
                        {
                            return vec![choice.tul.clone()];
                        }
                        let available: Vec<_> = pool
                            .iter()
                            .filter(|name| {
                                !planned
                                    .iter()
                                    .any(|choice| choice.pass_no != pass_no && choice.tul == **name)
                            })
                            .cloned()
                            .collect();
                        if available.is_empty() {
                            pool.clone()
                        } else {
                            available
                        }
                    })
                    .collect();
                TulTimingMeeting {
                    tuls: count,
                    programs,
                }
            })
            .collect(),
    };
    Some(TulTiming { meetings })
}

fn number_of_tuls(format: TulsPerMeeting) -> u8 {
    match format {
        TulsPerMeeting::One => 1,
        TulsPerMeeting::Two => 2,
    }
}

fn ranks_for_bout(
    bracket: &Bracket,
    key: BoutKey,
    ranks: &BTreeMap<DivisionEntryId, Qualification>,
) -> [BTreeSet<Qualification>; 2] {
    let (red, blue) = bracket.bout_entrants(key).unwrap_or_default();
    [(0, red), (1, blue)].map(|(side, current)| {
        if let Some(rank) = current.and_then(|entry| ranks.get(&entry)) {
            return BTreeSet::from([*rank]);
        }
        let mut options = BTreeSet::new();
        match key {
            BoutKey::Main { round, pair } => {
                let slot = SlotRef {
                    round,
                    position: 2 * pair + side,
                };
                collect_ranks(bracket, slot, ranks, &mut options);
            }
            BoutKey::ThirdPlace => {
                for position in [2 * side, 2 * side + 1] {
                    collect_ranks(bracket, SlotRef { round: 2, position }, ranks, &mut options);
                }
            }
        }
        options
    })
}

fn collect_ranks(
    bracket: &Bracket,
    slot: SlotRef,
    ranks: &BTreeMap<DivisionEntryId, Qualification>,
    options: &mut BTreeSet<Qualification>,
) {
    let Ok(current) = bracket.slot(slot) else {
        return;
    };
    if let Some(rank) = current.entrant.and_then(|entry| ranks.get(&entry)) {
        options.insert(*rank);
    } else if current.outcome != Outcome::Vacant && slot.round < bracket.depth {
        for position in [2 * slot.position, 2 * slot.position + 1] {
            collect_ranks(
                bracket,
                SlotRef {
                    round: slot.round + 1,
                    position,
                },
                ranks,
                options,
            );
        }
    }
}

fn pool_between(red: &BTreeSet<Qualification>, blue: &BTreeSet<Qualification>) -> Vec<TulName> {
    let possible_ceilings: BTreeSet<_> = red
        .iter()
        .flat_map(|r| blue.iter().map(move |b| (*r).min(*b)))
        .collect();
    possible_ceilings
        .into_iter()
        .flat_map(|q| meeting_pool(q, q))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
