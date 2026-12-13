use std::collections::{BTreeMap, BTreeSet};

use champ_core::{
    meeting_pool_for_pass, AthleteEntry, BoutKey, Bracket, Discipline, Division, DivisionEntryId,
    Outcome, Qualification, SlotRef, Team, TulName, TulsPerMeeting,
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
            // Before the draw, every rank except a lone highest rank can be the
            // lower qualification of a pair. An athlete cannot face themselves.
            let mut candidates: Vec<_> = ranks.values().copied().collect();
            candidates.sort_unstable();
            candidates.pop();
            let ceilings = candidates.into_iter().collect();
            let count = number_of_tuls(division.tuls_per_meeting);
            let meeting = TulTimingMeeting {
                tuls: count,
                programs: (1..=count)
                    .map(|pass| pool_for_pass(&ceilings, pass))
                    .collect(),
            };
            vec![meeting; division.entrants.len().saturating_sub(1)]
        }
        Some(bracket) => bracket
            .scheduled_bouts()
            .into_iter()
            .map(|key| {
                let count = number_of_tuls(
                    bracket
                        .tuls_for(key, division.tuls_at(bracket, key))
                        .unwrap_or_else(|_| division.tuls_at(bracket, key)),
                );
                let [red, blue] = ranks_for_bout(bracket, key, &ranks);
                let ceilings = possible_ceilings(&red, &blue);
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
                        let pool = pool_for_pass(&ceilings, pass_no);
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
                            pool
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

fn possible_ceilings(
    red: &BTreeSet<Qualification>,
    blue: &BTreeSet<Qualification>,
) -> BTreeSet<Qualification> {
    red.iter()
        .flat_map(|r| blue.iter().map(move |b| (*r).min(*b)))
        .collect()
}

fn pool_for_pass(ceilings: &BTreeSet<Qualification>, pass: u8) -> Vec<TulName> {
    ceilings
        .iter()
        .flat_map(|&q| meeting_pool_for_pass(q, q, pass, false))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dan_timing_follows_the_mat_for_each_pass_and_possible_finalists() {
        let first = Qualification::dan(1).unwrap();
        let second = Qualification::dan(2).unwrap();
        let third = Qualification::dan(3).unwrap();
        let known = possible_ceilings(&BTreeSet::from([first]), &BTreeSet::from([third]));
        let expected = |rank| {
            champ_core::designated_dan_pool(rank)
                .unwrap()
                .into_iter()
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            pool_for_pass(&known, 1)
                .into_iter()
                .collect::<BTreeSet<_>>(),
            expected(first)
        );
        assert_eq!(pool_for_pass(&known, 2).len(), 12);

        let pending = possible_ceilings(&BTreeSet::from([first, third]), &BTreeSet::from([second]));
        let candidates: BTreeSet<_> = pool_for_pass(&pending, 1).into_iter().collect();
        assert_eq!(candidates, &expected(first) | &expected(second));
    }
}
