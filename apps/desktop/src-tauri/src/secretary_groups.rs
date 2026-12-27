//! Explicit, replayable secretary edits; original files and results are never overwritten.
use champ_core::{
    AthleteEntry, BoutKey, Bracket, CategoryId, CategoryScheme, Division, DivisionEntryId,
    DivisionId, Grouping, GroupingInput, Mode, Participant, SlotRef, Team, TournamentSettings,
};
use serde::{Deserialize, Serialize};

const INVALID: &str = "secretary.errors.groupEdit";
pub const INELIGIBLE: &str = "secretary.errors.groupEligibility";

pub(crate) fn compatible_override_discipline(
    a: champ_core::Discipline,
    b: champ_core::Discipline,
) -> bool {
    a == b
        || matches!(
            (a, b),
            (
                champ_core::Discipline::PowerMeter,
                champ_core::Discipline::Breaking
            ) | (
                champ_core::Discipline::Breaking,
                champ_core::Discipline::PowerMeter
            )
        )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum GroupEdit {
    Merge {
        source: String,
        target: String,
        #[serde(default, rename = "override")]
        allow_override: bool,
    },
    Split {
        source: String,
        entrants: Vec<i64>,
    },
    Move {
        source: String,
        target: String,
        entrant: i64,
        #[serde(default, rename = "override")]
        allow_override: bool,
    },
    Place {
        participant: Participant,
        target: String,
    },
    Rename {
        source: String,
        name: String,
    },
    #[serde(rename_all = "camelCase")]
    SwapBetween {
        source: String,
        target: String,
        source_entrant: i64,
        target_entrant: i64,
        #[serde(default, rename = "override")]
        allow_override: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BracketEdit {
    ThirdPlace {
        group: String,
        enabled: bool,
    },
    Swap {
        group: String,
        first: i64,
        second: i64,
    },
    SwapPairs {
        group: String,
        first: u32,
        second: u32,
    },
    SwapColors {
        group: String,
        number: u32,
    },
    UndoSwap {
        group: String,
        revision: usize,
    },
    Remove {
        group: String,
        entrant: i64,
    },
    Add {
        group: String,
        participant: Participant,
    },
}

impl BracketEdit {
    pub fn group(&self) -> &str {
        match self {
            Self::ThirdPlace { group, .. }
            | Self::Swap { group, .. }
            | Self::SwapPairs { group, .. }
            | Self::SwapColors { group, .. }
            | Self::UndoSwap { group, .. }
            | Self::Remove { group, .. }
            | Self::Add { group, .. } => group,
        }
    }

    pub fn is_swap(&self) -> bool {
        matches!(
            self,
            Self::Swap { .. } | Self::SwapPairs { .. } | Self::SwapColors { .. }
        )
    }

    pub fn swap_in(&self, bracket: &mut Bracket, confirmed: bool) -> Result<(), String> {
        match self {
            Self::Swap { first, second, .. } => {
                let slot = |id| {
                    bracket
                        .slots
                        .iter()
                        .enumerate()
                        .rev()
                        .find_map(|(round, slots)| {
                            slots
                                .iter()
                                .position(|s| s.entrant == Some(DivisionEntryId(id)))
                                .map(|position| SlotRef {
                                    round: round as u8,
                                    position: position as u32,
                                })
                        })
                        .ok_or(INVALID)
                };
                let a = slot(*first)?;
                let b = slot(*second)?;
                bracket.swap(a, b, confirmed).map_err(|_| INVALID.into())
            }
            Self::SwapPairs { first, second, .. } => {
                let first = numbered_pair(bracket, *first)?;
                let second = numbered_pair(bracket, *second)?;
                bracket
                    .swap_pairs(first, second, confirmed)
                    .map_err(|_| INVALID.into())
            }
            Self::SwapColors { number, .. } => {
                let pair = numbered_pair(bracket, *number)?;
                bracket
                    .swap_colors(pair, confirmed)
                    .map_err(|_| INVALID.into())
            }
            _ => Err(INVALID.into()),
        }
    }
}

pub(crate) const UNDO_UNAVAILABLE: &str = "secretary.errors.undoSwapUnavailable";

/// A non-swap edit or an undo closes the previous swap in the same category.
pub(crate) fn pending_swap<'a>(
    edits: &'a [BracketEdit],
    group: &str,
) -> Option<(usize, &'a BracketEdit)> {
    edits
        .iter()
        .enumerate()
        .rfind(|(_, edit)| edit.group() == group)
        .filter(|(_, edit)| edit.is_swap())
        .map(|(index, edit)| (index + 1, edit))
}

pub(crate) fn resolve_bracket_edit<'a>(
    edits: &'a [BracketEdit],
    edit: &'a BracketEdit,
) -> Result<&'a BracketEdit, String> {
    match edit {
        BracketEdit::UndoSwap { group, revision } => pending_swap(edits, group)
            .filter(|(current, _)| current == revision)
            .map(|(_, swap)| swap)
            .ok_or_else(|| UNDO_UNAVAILABLE.into()),
        _ => Ok(edit),
    }
}

pub fn key(division: &Division) -> String {
    division.source_category.map_or_else(
        || format!("manual-{}", division.id.0),
        |id| id.0.to_string(),
    )
}

fn index(grouping: &Grouping, id: &str) -> Result<usize, String> {
    grouping
        .divisions
        .iter()
        .position(|d| key(d) == id)
        .ok_or_else(|| INVALID.into())
}

pub fn eligible_for_division(
    input: &GroupingInput<'_>,
    division: &Division,
    participant: Participant,
) -> bool {
    let Some(category) = division.source_category else {
        return false;
    };
    let matching = |result: Result<Vec<CategoryId>, champ_core::UnassignedReason>| {
        result.is_ok_and(|categories| categories.contains(&category))
    };
    match participant {
        Participant::Athlete(id) => {
            division.mode == Mode::Individual
                && input
                    .entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .is_some_and(|entry| {
                        entry.disciplines.contains(&division.discipline)
                            && matching(champ_core::eligible_categories(
                                input.scheme,
                                input.settings,
                                entry,
                                division.discipline,
                            ))
                    })
        }
        Participant::Team(id) => {
            input
                .teams
                .iter()
                .find(|team| team.id == id)
                .is_some_and(|team| {
                    team.mode == division.mode
                        && champ_core::grouping::team_categories(input, team)
                            .into_iter()
                            .any(|(discipline, result)| {
                                discipline == division.discipline && matching(result)
                            })
                })
        }
    }
}

pub fn apply_groups(
    grouping: &mut Grouping,
    scheme: &mut CategoryScheme,
    edits: &[GroupEdit],
    settings: &TournamentSettings,
    entries: &[AthleteEntry],
    teams: &[Team],
) -> Result<(), String> {
    if edits.len() > 10_000 {
        return Err(INVALID.into());
    }
    for (step, edit) in edits.iter().enumerate() {
        let eligible = |division: &Division, participant| {
            eligible_for_division(
                &GroupingInput {
                    scheme,
                    settings,
                    entries,
                    teams,
                },
                division,
                participant,
            )
        };
        let next_entry = DivisionEntryId(
            grouping
                .divisions
                .iter()
                .flat_map(|d| &d.entrants)
                .map(|e| e.id.0)
                .max()
                .unwrap_or(0)
                + 1,
        );
        match edit {
            GroupEdit::Merge {
                source,
                target,
                allow_override,
            } => {
                let a = index(grouping, source)?;
                let b = index(grouping, target)?;
                if a == b {
                    return Err(INVALID.into());
                }
                if *allow_override {
                    let from_div = &grouping.divisions[a];
                    let to_div = &grouping.divisions[b];
                    if from_div.mode != to_div.mode
                        || !compatible_override_discipline(from_div.discipline, to_div.discipline)
                    {
                        return Err(INELIGIBLE.into());
                    }
                    if from_div.entrants.iter().any(|entry| {
                        to_div
                            .entrants
                            .iter()
                            .any(|existing| existing.participant == entry.participant)
                    }) {
                        return Err(INVALID.into());
                    }
                } else if grouping.divisions[a]
                    .entrants
                    .iter()
                    .any(|entry| !eligible(&grouping.divisions[b], entry.participant))
                {
                    return Err(INELIGIBLE.into());
                }
                let target_label =
                    champ_mat::board_category(&grouping.divisions[b], champ_mat::Lang::Ru);
                let source_label =
                    champ_mat::board_category(&grouping.divisions[a], champ_mat::Lang::Ru);
                let mut source_for_merge = grouping.divisions[a].clone();
                if *allow_override
                    && compatible_override_discipline(
                        source_for_merge.discipline,
                        grouping.divisions[b].discipline,
                    )
                {
                    source_for_merge.discipline = grouping.divisions[b].discipline;
                }
                let mut merged = Division::merge(
                    &grouping.divisions[b],
                    &source_for_merge,
                    grouping.divisions[b].id,
                )
                .map_err(|_| INVALID)?;
                merged.source_category = grouping.divisions[b].source_category;
                merged.name = Some(format!("{target_label} + {source_label}"));
                grouping.divisions[b] = merged;
                grouping.divisions.remove(a);
            }
            GroupEdit::Split { source, entrants } => {
                let at = index(grouping, source)?;
                let source_label =
                    champ_mat::board_category(&grouping.divisions[at], champ_mat::Lang::Ru);
                let id =
                    DivisionId(grouping.divisions.iter().map(|d| d.id.0).max().unwrap_or(0) + 1);
                let selected: Vec<_> = entrants.iter().map(|&id| DivisionEntryId(id)).collect();
                let (rest, mut new) = grouping.divisions[at]
                    .split(&selected, id)
                    .map_err(|_| INVALID)?;
                let old_category = new.source_category.ok_or(INVALID)?;
                let group = scheme
                    .age_groups
                    .iter_mut()
                    .find(|g| g.categories.iter().any(|c| c.id == old_category))
                    .ok_or(INVALID)?;
                let mut category = group
                    .categories
                    .iter()
                    .find(|c| c.id == old_category)
                    .ok_or(INVALID)?
                    .clone();
                category.id = CategoryId(-(step as i64 + 1));
                new.source_category = Some(category.id);
                new.name = Some(format!("{source_label} — часть 2"));
                group.categories.push(category);
                grouping.divisions[at] = rest;
                grouping.divisions.push(new);
            }
            GroupEdit::Move {
                source,
                target,
                entrant,
                allow_override,
            } => {
                let a = index(grouping, source)?;
                let b = index(grouping, target)?;
                if a == b {
                    return Err(INVALID.into());
                }
                let mut from = grouping.divisions[a].clone();
                let mut to = grouping.divisions[b].clone();
                let participant = from
                    .entrants
                    .iter()
                    .find(|entry| entry.id == DivisionEntryId(*entrant))
                    .ok_or(INVALID)?
                    .participant;
                let orig_from_discipline = from.discipline;
                if *allow_override {
                    if from.mode != to.mode
                        || !compatible_override_discipline(from.discipline, to.discipline)
                    {
                        return Err(INELIGIBLE.into());
                    }
                    if to
                        .entrants
                        .iter()
                        .any(|entry| entry.participant == participant)
                    {
                        return Err(INVALID.into());
                    }
                    from.discipline = to.discipline;
                } else if !eligible(&to, participant) {
                    return Err(INELIGIBLE.into());
                }
                champ_core::move_entrant(&mut from, &mut to, DivisionEntryId(*entrant), next_entry)
                    .map_err(|_| INVALID)?;
                from.discipline = orig_from_discipline;
                grouping.divisions[b] = to;
                if from.entrants.is_empty() {
                    grouping.divisions.remove(a);
                } else {
                    grouping.divisions[a] = from;
                }
            }
            GroupEdit::Place {
                participant,
                target,
            } => {
                let at = index(grouping, target)?;
                let division = &mut grouping.divisions[at];
                if !eligible(division, *participant) {
                    return Err(INELIGIBLE.into());
                }
                let unassigned = grouping
                    .unassigned
                    .iter()
                    .position(|u| {
                        u.participant == *participant
                            && u.mode == division.mode
                            && u.discipline == division.discipline
                    })
                    .ok_or(INVALID)?;
                division
                    .add_participant(*participant, next_entry)
                    .map_err(|_| INVALID)?;
                grouping.unassigned.remove(unassigned);
            }
            GroupEdit::Rename { source, name } => {
                let at = index(grouping, source)?;
                let trimmed = name.trim();
                if trimmed.is_empty() || trimmed.chars().count() > 200 {
                    return Err(INVALID.into());
                }
                grouping.divisions[at].name = Some(trimmed.to_owned());
            }
            GroupEdit::SwapBetween {
                source,
                target,
                source_entrant,
                target_entrant,
                allow_override,
            } => {
                let a = index(grouping, source)?;
                let b = index(grouping, target)?;
                if a == b {
                    return Err(INVALID.into());
                }
                let pos_a = grouping.divisions[a]
                    .entrants
                    .iter()
                    .position(|entry| entry.id == DivisionEntryId(*source_entrant))
                    .ok_or(INVALID)?;
                let pos_b = grouping.divisions[b]
                    .entrants
                    .iter()
                    .position(|entry| entry.id == DivisionEntryId(*target_entrant))
                    .ok_or(INVALID)?;
                let part_a = grouping.divisions[a].entrants[pos_a].participant;
                let part_b = grouping.divisions[b].entrants[pos_b].participant;
                if part_a == part_b {
                    return Err(INVALID.into());
                }
                if grouping.divisions[a].mode != grouping.divisions[b].mode
                    || !compatible_override_discipline(
                        grouping.divisions[a].discipline,
                        grouping.divisions[b].discipline,
                    )
                {
                    return Err(INELIGIBLE.into());
                }
                if grouping.divisions[b]
                    .entrants
                    .iter()
                    .any(|entry| entry.participant == part_a)
                    || grouping.divisions[a]
                        .entrants
                        .iter()
                        .any(|entry| entry.participant == part_b)
                {
                    return Err(INVALID.into());
                }
                if !*allow_override
                    && (!eligible(&grouping.divisions[b], part_a)
                        || !eligible(&grouping.divisions[a], part_b))
                {
                    return Err(INELIGIBLE.into());
                }
                grouping.divisions[a].entrants[pos_a].participant = part_b;
                grouping.divisions[b].entrants[pos_b].participant = part_a;
            }
        }
        grouping.divisions.retain(|d| !d.entrants.is_empty());
    }
    Ok(())
}

pub fn apply_bracket(
    division: &mut Division,
    bracket: &mut Bracket,
    edits: &[BracketEdit],
    allowed: &[Participant],
    next_entry: &mut i64,
    confirmed: bool,
) -> Result<(), String> {
    let group = key(division);
    for (index, recorded) in edits.iter().enumerate().filter(|(_, e)| e.group() == group) {
        let edit = resolve_bracket_edit(&edits[..index], recorded)?;
        if bracket.has_played_bouts() && !confirmed {
            return Err("secretary.errors.alreadyStarted".into());
        }
        match edit {
            BracketEdit::ThirdPlace { enabled, .. } => {
                bracket
                    .set_third_place_match(*enabled)
                    .map_err(|_| INVALID)?;
                division.third_place_match = *enabled;
            }
            BracketEdit::Swap { .. }
            | BracketEdit::SwapPairs { .. }
            | BracketEdit::SwapColors { .. } => {
                edit.swap_in(bracket, confirmed)?;
            }
            BracketEdit::UndoSwap { .. } => return Err(UNDO_UNAVAILABLE.into()),
            BracketEdit::Remove { entrant, .. } => {
                champ_core::remove_drawn_entrant(
                    division,
                    bracket,
                    DivisionEntryId(*entrant),
                    confirmed,
                )
                .map_err(|_| INVALID)?;
            }
            BracketEdit::Add { participant, .. } => {
                if !allowed.contains(participant) {
                    return Err(INELIGIBLE.into());
                }
                champ_core::add_late_entrant(
                    division,
                    bracket,
                    *participant,
                    DivisionEntryId(*next_entry),
                )
                .map_err(|_| INVALID)?;
                *next_entry += 1;
            }
        }
    }
    Ok(())
}

fn numbered_pair(bracket: &Bracket, number: u32) -> Result<BoutKey, String> {
    bracket
        .bouts
        .iter()
        .find_map(|(&key, bout)| {
            (matches!(key, BoutKey::Main { .. }) && bout.number == number).then_some(key)
        })
        .ok_or_else(|| INVALID.into())
}
