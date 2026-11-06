//! Division: one competition group with its entrants (types only; manual operations live elsewhere).

use serde::{Deserialize, Serialize};

use crate::{
    AgeRange, CategoryId, Discipline, DivisionEntryId, DivisionId, EntryId, Mode, QualRange,
    Reporting, RoundRules, ScoredFormat, Sex, TeamId, TulsPerMeeting, WeightClass,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Participant {
    Athlete(EntryId),
    Team(TeamId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DivisionFormat {
    Bracket,
    ScoredList,
}

/// Derived from the bracket and bouts, never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DivisionState {
    Draft,
    Drawn,
    Running,
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DivisionEntry {
    pub id: DivisionEntryId,
    pub participant: Participant,
    pub draw_number: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Division {
    pub id: DivisionId,
    /// `None`: the UI derives the label from the attributes below.
    pub name: Option<String>,
    pub source_category: Option<CategoryId>,
    pub mode: Mode,
    pub discipline: Discipline,
    pub sex: Option<Sex>,
    pub age: Option<AgeRange>,
    pub qual: Option<QualRange>,
    pub weight: Option<WeightClass>,
    pub round_rules: Option<RoundRules>,
    pub format: DivisionFormat,
    pub reporting: Reporting,
    pub tuls_per_meeting: TulsPerMeeting,
    pub scored_format: Option<ScoredFormat>,
    pub third_place_match: bool,
    pub entrants: Vec<DivisionEntry>,
    pub seq: u32,
}

impl Division {
    pub fn format_for(discipline: Discipline) -> DivisionFormat {
        if discipline.is_scored() {
            DivisionFormat::ScoredList
        } else {
            DivisionFormat::Bracket
        }
    }
}
