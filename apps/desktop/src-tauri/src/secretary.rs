//! The secretary's single-computer demonstration, from pasted signups to a playable database.

#[path = "secretary_scheme.rs"]
mod custom_categories;
use custom_categories::custom_scheme;
#[path = "secretary_legacy_groups.rs"]
mod legacy_groups;
pub use legacy_groups::LegacyGroup;
#[path = "secretary_tul_timing.rs"]
mod tul_timing;
pub use tul_timing::TulTiming;
#[path = "secretary_pace.rs"]
mod pace;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::Path;

use crate::secretary_excel::{discipline_named, SignupRow};
pub use crate::secretary_groups::BracketEdit;
use champ_core::{
    assign, draw_division, draw_division_with_affiliations, separation_key, tidy_name,
    weight_table_templates, Affiliation, AgeGroup, AgeGroupId, AgeRange, AthleteEntry, Bracket,
    Category, CategoryId, CategoryScheme, Date, Delegation, DelegationId, Discipline, Division,
    DrawEntrant, EntryId, GroupingInput, Mat, MatId, MatchKey, Mode, Participant, QualRange,
    Qualification, Reporting, SchemeId, SeparationLevel, Sex, SparringVariant, TournamentSettings,
    Weight, WeightAgeGroup,
};
use champ_store::Store;
use serde::{Deserialize, Serialize};

const DEMO_DATE: Date = Date {
    year: 2026,
    month: 11,
    day: 14,
};
const SPARRING: Discipline = Discipline::Sparring(SparringVariant::Standard);
const MAX_SIGNUPS: usize = 5_000;
const MAX_MATS: u8 = 50;
const FAILED: &str = "secretary.errors.failed";

#[path = "secretary_corrections.rs"]
mod corrections;
pub use corrections::correct_entry;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryInput {
    pub name: String,
    pub signups: String,
    #[serde(default)]
    pub group_edits: Vec<crate::secretary_groups::GroupEdit>,
    #[serde(default)]
    pub bracket_edits: Vec<crate::secretary_groups::BracketEdit>,
    #[serde(default)]
    pub signup_rows: Vec<SignupRow>,
    #[serde(default)]
    pub late_signup_rows: Vec<SignupRow>,
    #[serde(default)]
    pub ldj_files: Vec<champ_core::LdjFile>,
    #[serde(default)]
    pub teams: Vec<SecretaryTeam>,
    #[serde(default)]
    pub world_cup_teams: bool,
    #[serde(default)]
    pub regional_team_quota: bool,
    #[serde(default)]
    pub correction_log: Vec<SecretaryCorrection>,
    #[serde(default)]
    pub entry_overrides: BTreeMap<i64, AthleteEntry>,
    #[serde(default)]
    pub entry_form_overrides: BTreeMap<i64, SignupRow>,
    #[serde(default)]
    pub mat_by_division: BTreeMap<String, u8>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_mats: Vec<u8>,
    #[serde(default)]
    pub category_codes: BTreeMap<String, String>,
    #[serde(default)]
    pub order_by_division: BTreeMap<String, u32>,
    #[serde(default)]
    pub reporting_by_division: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bout_formats: BTreeMap<String, SecretaryBoutFormat>,
    pub date: Option<Date>,
    pub end_date: Option<Date>,
    pub draw_mode: Option<champ_core::DrawMode>,
    pub separation: Option<SeparationLevel>,
    pub tied_third: Option<champ_core::TiedThird>,
    pub pair_quota: Option<PairQuota>,
    #[serde(default)]
    pub age_rule: champ_core::AgeRule,
    #[serde(default)]
    pub category_rules: String,
    #[serde(default)]
    pub legacy_scheme_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_groups: Option<Vec<LegacyGroup>>,
    #[serde(default)]
    pub legacy_draw_rows: usize,
    #[serde(default)]
    pub legacy_draw: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_place: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub legacy_mat_names: BTreeMap<u8, String>,
    #[serde(default)]
    pub discipline: SecretaryDiscipline,
    pub day_plan: Option<DayPlan>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mandate_by_athlete: BTreeMap<i64, MandateRow>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SecretaryDiscipline {
    #[default]
    Sparring,
    Tul,
    Both,
    Scored,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryTeam {
    name: String,
    member_ids: Vec<i64>,
    discipline: TeamDiscipline,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum TeamDiscipline {
    Sparring,
    Tul,
    Traditional,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayPlan {
    start: String,
    end: String,
    break_minutes: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    break_start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adjust_pace: Option<bool>,
    minutes_per_bout: u16,
    minutes_per_tul: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tul_overhead_seconds: Option<u16>,
    #[serde(default)]
    opening_minutes: u16,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryCorrection {
    #[serde(default)]
    pub fields: Vec<String>,
    pub athlete_id: i64,
    pub name: String,
    pub at: u64,
    pub source: String,
    pub paid: bool,
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub check_category: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryCorrectionInput {
    pub entry_id: i64,
    pub row: SignupRow,
    pub document: String,
    pub source: String,
    pub paid: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MandateRow {
    weight_grams: Option<u32>,
    admitted: bool,
    qualification: Option<Qualification>,
    document_note: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryDocument {
    pub input: SecretaryInput,
    pub preview: SecretaryPreview,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryPlan {
    #[serde(default)]
    mat_by_division: BTreeMap<String, u8>,
    #[serde(default)]
    extra_mats: Vec<u8>,
    #[serde(default)]
    category_codes: BTreeMap<String, String>,
    #[serde(default)]
    order_by_division: BTreeMap<String, u32>,
    #[serde(default)]
    reporting_by_division: BTreeMap<String, bool>,
    day_plan: Option<DayPlan>,
    bout_formats: Option<BTreeMap<String, SecretaryBoutFormat>>,
}

impl SecretaryPlan {
    pub(crate) fn changes_shared_assignment(
        &self,
        document: &SecretaryDocument,
        shared: impl Fn(u16) -> bool,
    ) -> bool {
        document.preview.divisions.iter().any(|division| {
            let next = self.mat_by_division.get(&division.id).copied().unwrap_or(1);
            division.mat != next && (shared(division.mat.into()) || shared(next.into()))
        })
    }

    pub(crate) fn take_bout_formats(
        &mut self,
    ) -> Result<Option<BTreeMap<String, SecretaryBoutFormat>>, String> {
        if self.bout_formats.is_some()
            && (!self.mat_by_division.is_empty()
                || !self.category_codes.is_empty()
                || !self.order_by_division.is_empty()
                || !self.reporting_by_division.is_empty()
                || self.day_plan.is_some())
        {
            return Err(INVALID_BOUT_FORMAT.into());
        }
        Ok(self.bout_formats.take())
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryPreview {
    /// Runtime only. A reopened secretary may already have paired laptops even
    /// when nobody has opened the connection details in this window yet.
    #[serde(skip_deserializing, skip_serializing_if = "std::ops::Not::not")]
    pub paired_mats: bool,
    #[serde(default)]
    pub weight_warnings: Vec<SecretaryWeightWarning>,
    #[serde(default)]
    pub auto_placed: Vec<SecretaryAutoPlacement>,
    #[serde(default)]
    pub grouping_warnings: Vec<SecretaryGroupingWarning>,
    #[serde(default)]
    pub pair_warnings: Vec<PairWarning>,
    #[serde(default)]
    pub team_warnings: Vec<TeamWarning>,
    #[serde(default)]
    pub unassigned: Vec<SecretaryUnassigned>,
    pub athlete_count: usize,
    pub club_count: usize,
    pub division_count: usize,
    pub bout_count: usize,
    pub divisions: Vec<SecretaryDivision>,
    #[serde(default)]
    pub athletes: Vec<SecretaryAthlete>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryWeightWarning {
    pub full_name: String,
    pub declared_category: String,
    pub measured_kg: f64,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SecretaryCategoryChoice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SecretaryAutoPlacement {
    pub participant: Participant,
    pub name: String,
    pub chosen: String,
    pub candidates: Vec<SecretaryCategoryChoice>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SecretaryGroupingWarning {
    pub kind: String,
    pub names: Vec<String>,
    pub category: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamWarning {
    pub region: String,
    pub discipline: String,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PairQuota {
    One,
    Two,
    RussianCup,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairWarning {
    pub region: String,
    pub category: String,
    pub count: usize,
    pub limit: usize,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryAthlete {
    id: i64,
    #[serde(default)]
    age: Option<u16>,
    name: String,
    club: String,
    #[serde(default)]
    region: String,
    #[serde(default)]
    coach: String,
    #[serde(default)]
    applicant: String,
    weight_grams: u32,
    admitted: bool,
    qualification: Option<String>,
    document_note: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryDivision {
    #[serde(default)]
    pub compatible_group_ids: Vec<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub can_register: bool,
    #[serde(default)]
    pub third_place_match: bool,
    #[serde(default)]
    pub late_entries: Vec<SecretaryGroupEntrant>,
    #[serde(default)]
    pub entrants: Vec<SecretaryGroupEntrant>,
    pub id: String,
    pub name: String,
    pub athlete_count: usize,
    pub bout_count: usize,
    pub mat: u8,
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub discipline: SecretaryDiscipline,
    #[serde(default)]
    pub matches: Vec<SecretaryMatch>,
    #[serde(default)]
    pub has_bracket: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_swap: Option<SecretaryLastSwap>,
    #[serde(default)]
    pub reporting: bool,
    #[serde(default)]
    pub black_belt: bool,
    #[serde(default)]
    pub performance_count: usize,
    #[serde(default)]
    pub scored_played: usize,
    #[serde(default)]
    pub scored_closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bout_format: Option<SecretaryBoutFormat>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub format_lock: Option<&'static str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tul_timing: Option<TulTiming>,
    /// Staged sparring uses the actual round and rest durations in scheduled order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sparring_seconds: Option<Vec<u32>>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub live_timing: Option<pace::LiveTiming>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryLastSwap {
    revision: usize,
    can_undo: bool,
    #[serde(flatten)]
    summary: SecretarySwapSummary,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum SecretarySwapSummary {
    Athletes { athletes: [String; 2] },
    Pairs { bouts: [u32; 2] },
    Colors { bouts: [u32; 1] },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryMatch {
    number: u32,
    round: u8,
    red: Option<String>,
    blue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    red_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blue_id: Option<i64>,
    #[serde(default)]
    can_swap: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    winner: Option<String>,
}

struct Draft {
    settings: TournamentSettings,
    scheme: CategoryScheme,
    delegations: Vec<Delegation>,
    entries: Vec<AthleteEntry>,
    ldj_files: Vec<champ_core::LdjFile>,
    teams: Vec<champ_core::Team>,
    drawn: Vec<(Division, Option<Bracket>, Option<champ_core::ScoredList>)>,
    preview: SecretaryPreview,
}

pub fn preview(input: SecretaryInput) -> Result<SecretaryPreview, String> {
    Ok(draft(input)?.preview)
}

/// Fresh forms from registered entries, including later mandate corrections.
pub fn registered_workbooks(
    path: &Path,
    kind: crate::secretary_excel::WorkbookKind,
) -> Result<Vec<crate::secretary_excel::WorkbookImport>, String> {
    use crate::secretary_excel::{WorkbookImport, WorkbookKind};
    let document = load(path)?;
    let entries = Store::open(path)
        .map_err(report_failure)?
        .load_entries()
        .map_err(report_failure)?;
    let qual = |value: Option<Qualification>| {
        value
            .map(|q| match q.kind() {
                champ_core::QualKind::Gup(n) => format!("{n} гуп"),
                champ_core::QualKind::Dan(n) => format!("{n} дан"),
            })
            .unwrap_or_default()
    };
    let programme = |discipline: Discipline| match discipline {
        Discipline::Sparring(SparringVariant::Standard) => "Спарринг",
        Discipline::Sparring(SparringVariant::FullLight) => "Фул-лайт",
        Discipline::Sparring(SparringVariant::LightLow) => "Лайт-лоу",
        Discipline::Tul => "Туль",
        Discipline::Traditional => "Традиционный спарринг",
        Discipline::Breaking => "Разбивание досок",
        Discipline::PowerMeter => "Силомер",
        Discipline::ChildPower => "Детский силовой тест",
        Discipline::SpecialTechnique => "Спецтехника",
    };
    let rows: Vec<_> = entries
        .iter()
        .map(|entry| {
            let original = document
                .input
                .entry_form_overrides
                .get(&entry.id.0)
                .or_else(|| {
                    document
                        .input
                        .signup_rows
                        .iter()
                        .chain(&document.input.late_signup_rows)
                        .find(|row| {
                            let born = champ_core::parse_ldj_date(&row.birth_date).or_else(|| {
                                let (year, rest) = row.birth_date.split_once('-')?;
                                let (month, day) = rest.split_once('-')?;
                                Date::new(
                                    year.parse().ok()?,
                                    month.parse().ok()?,
                                    day.parse().ok()?,
                                )
                            });
                            let male = matches!(
                                row.sex.trim().to_lowercase().as_str(),
                                "м" | "m" | "мужской"
                            );
                            MatchKey::of(&row.full_name) == MatchKey::of(&entry.full_name)
                                && born == entry.birth_date
                                && male == (entry.sex == Sex::Male)
                        })
                });
            SignupRow {
                row_no: entry.id.0 as u32,
                source_file: original
                    .map(|row| row.source_file.clone())
                    .unwrap_or_default(),
                programmes_specified: true,
                full_name: entry.full_name.clone(),
                birth_date: entry
                    .birth_date
                    .map(|date| format!("{:02}.{:02}.{:04}", date.day, date.month, date.year))
                    .unwrap_or_default(),
                sex: if entry.sex == Sex::Male { "М" } else { "Ж" }.into(),
                sport_qual: entry.sport_rank.clone().unwrap_or_default(),
                tech_qual: qual(entry.tech_qual),
                tul_qual: qual(entry.tul_qual),
                weight: entry
                    .weight
                    .map(|weight| format!("{}", weight.as_grams() as f64 / 1000.0))
                    .unwrap_or_default(),
                weight_category: original
                    .map(|row| row.weight_category.clone())
                    .unwrap_or_default(),
                disciplines: entry
                    .disciplines
                    .iter()
                    .map(|d| programme(*d))
                    .collect::<Vec<_>>()
                    .join(", "),
                city: entry.affiliation.city.clone(),
                federation: entry.affiliation.federation.clone(),
                region: entry.affiliation.region.clone(),
                district: entry.affiliation.district.clone(),
                department: entry.affiliation.department.clone(),
                club: entry.affiliation.club.clone(),
                coach: entry.affiliation.coach.clone(),
                medical: document
                    .input
                    .mandate_by_athlete
                    .get(&entry.id.0)
                    .map(|row| {
                        if row.admitted {
                            "Допущен"
                        } else {
                            "Не допущен"
                        }
                        .into()
                    })
                    .unwrap_or_else(|| original.map(|row| row.medical.clone()).unwrap_or_default()),
                legacy_team_flags: original
                    .map(|row| row.legacy_team_flags.clone())
                    .unwrap_or_default(),
            }
        })
        .collect();
    if matches!(kind, WorkbookKind::Signup) {
        return Ok(vec![WorkbookImport::Signup(rows)]);
    }
    let mut regions: BTreeMap<String, Vec<champ_core::LdjRow>> = BTreeMap::new();
    for (row, entry) in rows.into_iter().zip(&entries) {
        regions
            .entry(row.region)
            .or_default()
            .push(champ_core::LdjRow {
                row_no: row.row_no,
                document: match &entry.document {
                    Some(champ_core::AthleteDocument::Numbered(number)) => number.clone(),
                    Some(champ_core::AthleteDocument::Pending) => "на оформлении".into(),
                    None => String::new(),
                },
                full_name: row.full_name,
                sex: row.sex,
                birth_date: row.birth_date,
                sport_qual: row.sport_qual,
                tech_qual: row.tech_qual,
                weight: row.weight,
                disciplines: entry.disciplines.iter().map(|d| (*d, true)).collect(),
                department: row.department,
                club: row.club,
                coach: row.coach,
            });
    }
    let mut files = Vec::new();
    for (region, rows) in regions {
        for (part, chunk) in rows.chunks(champ_core::LDJ_MAX_ROWS_PER_FILE).enumerate() {
            let rows = chunk
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    let mut row = row.clone();
                    row.row_no = index as u32 + 1;
                    row
                })
                .collect();
            files.push(WorkbookImport::Ldj(champ_core::LdjFile {
                id: champ_core::LdjFileId(files.len() as i64 + 1),
                source_name: format!("ЛДЖ {region} — {}", part + 1),
                region: region.clone(),
                rows,
            }));
        }
    }
    Ok(files)
}

pub fn load(path: &Path) -> Result<SecretaryDocument, String> {
    let connection =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(report_failure)?;
    let _ = connection.busy_timeout(std::time::Duration::from_secs(5));
    read_document(&connection)
}

const INVALID_BOUT_FORMAT: &str = "secretary.errors.invalidBoutFormat";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LaterTul {
    pub from: champ_core::StageFrom,
    pub count: u8,
    pub tuls: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LaterSparring {
    pub from: champ_core::StageFrom,
    pub count: u8,
    pub rounds: u8,
    pub round_seconds: u16,
}

/// Keep the one-transition shape used by existing secretary documents.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum LaterStages<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> LaterStages<T> {
    fn project(
        division: &Division,
        convert: impl Fn(champ_core::StageFormat) -> Option<T>,
    ) -> Option<Self> {
        match division.stage_format.as_ref()?.stages() {
            [one] => convert(*one).map(Self::One),
            many => many
                .iter()
                .copied()
                .map(convert)
                .collect::<Option<Vec<_>>>()
                .map(Self::Many),
        }
    }

    fn schedule(
        &self,
        convert: impl FnMut(&T) -> Result<champ_core::StageFormat, String>,
    ) -> Result<champ_core::StageSchedule, String> {
        let stages = match self {
            Self::One(one) => std::slice::from_ref(one),
            Self::Many(many) => many.as_slice(),
        };
        let stages = stages.iter().map(convert).collect::<Result<Vec<_>, _>>()?;
        champ_core::StageSchedule::new(stages).map_err(|_| INVALID_BOUT_FORMAT.into())
    }
}

/// What the mat's normal bout setup takes from its category.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SecretaryBoutFormat {
    PowerMeter {
        strikes: u8,
    },
    Tul {
        tuls: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        later: Option<LaterStages<LaterTul>>,
    },
    Sparring {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        later: Option<LaterStages<LaterSparring>>,
        rounds: u8,
        round_seconds: u16,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fixed_rounds: bool,
    },
}

fn sparring_round_rules(division: &Division) -> champ_core::RoundRules {
    division.round_rules.clone().unwrap_or_else(|| {
        let preset = if division.mode == Mode::Individual {
            champ_bout::ROUND_PRESETS[0]
        } else {
            champ_bout::TEAM_ROUND_PRESETS[0]
        };
        champ_core::RoundRules {
            round_seconds: preset.seconds,
            break_seconds: champ_bout::BREAK_SECONDS_FULL,
            rounds: preset.rounds,
            tie_break: champ_core::SparringTieBreak::default(),
        }
    })
}

fn tul_count(tuls: champ_core::TulsPerMeeting) -> u8 {
    match tuls {
        champ_core::TulsPerMeeting::One => 1,
        champ_core::TulsPerMeeting::Two => 2,
    }
}

fn checked_tuls(count: u8) -> Result<champ_core::TulsPerMeeting, String> {
    match count {
        1 => Ok(champ_core::TulsPerMeeting::One),
        2 => Ok(champ_core::TulsPerMeeting::Two),
        _ => Err(INVALID_BOUT_FORMAT.into()),
    }
}

impl SecretaryBoutFormat {
    pub(crate) fn of(division: &Division) -> Option<Self> {
        use champ_core::StageFormat;
        match division.discipline {
            Discipline::PowerMeter => Some(Self::PowerMeter {
                strikes: division.scored_format.as_ref()?.strikes,
            }),
            Discipline::Tul => Some(Self::Tul {
                tuls: tul_count(division.tuls_per_meeting),
                later: LaterStages::project(division, |stage| match stage {
                    StageFormat::Tul { from, count, tuls } => Some(LaterTul {
                        from,
                        count,
                        tuls: tul_count(tuls),
                    }),
                    _ => None,
                }),
            }),
            Discipline::Sparring(_) => {
                let rules = sparring_round_rules(division);
                Some(Self::Sparring {
                    rounds: rules.rounds,
                    round_seconds: rules.round_seconds,
                    fixed_rounds: division.mode != Mode::Individual,
                    later: LaterStages::project(division, |stage| match stage {
                        StageFormat::Sparring {
                            from,
                            count,
                            rounds,
                            round_seconds,
                        } => Some(LaterSparring {
                            from,
                            count,
                            rounds,
                            round_seconds,
                        }),
                        _ => None,
                    }),
                })
            }
            _ => None,
        }
    }

    fn apply(&self, division: &mut Division) -> Result<(), String> {
        use champ_core::StageFormat;
        match (self, division.discipline) {
            (Self::PowerMeter { strikes }, Discipline::PowerMeter) => {
                let format = division.scored_format.as_mut().ok_or(INVALID_BOUT_FORMAT)?;
                if *strikes != format.strikes {
                    if !matches!(*strikes, 1 | 2) {
                        return Err(INVALID_BOUT_FORMAT.into());
                    }
                    format.strikes = *strikes;
                    format.strike_names.clear();
                }
            }
            (Self::Tul { tuls, later }, Discipline::Tul) => {
                let first = checked_tuls(*tuls)?;
                division.stage_format = later
                    .as_ref()
                    .map(|stages| {
                        stages.schedule(|next| {
                            Ok(StageFormat::Tul {
                                from: next.from,
                                count: next.count,
                                tuls: checked_tuls(next.tuls)?,
                            })
                        })
                    })
                    .transpose()?;
                division.tuls_per_meeting = first;
            }
            (
                Self::Sparring {
                    rounds,
                    round_seconds,
                    later,
                    ..
                },
                Discipline::Sparring(_),
            ) => {
                let mode = champ_mat::device_mode(division).map_err(|_| INVALID_BOUT_FORMAT)?;
                let mut rules = sparring_round_rules(division);
                let mut setup =
                    champ_bout::BoutSetup::sparring(champ_bout::ROUND_PRESETS[0]).with_mode(mode);
                setup.break_seconds = rules.break_seconds;
                let mut check = |rounds, seconds| {
                    setup.rounds = rounds;
                    setup.round_seconds = seconds;
                    setup.validate().map_err(|_| INVALID_BOUT_FORMAT)
                };
                check(*rounds, *round_seconds)?;
                division.stage_format = later
                    .as_ref()
                    .map(|stages| {
                        stages.schedule(|next| {
                            check(next.rounds, next.round_seconds)?;
                            Ok(StageFormat::Sparring {
                                from: next.from,
                                count: next.count,
                                rounds: next.rounds,
                                round_seconds: next.round_seconds,
                            })
                        })
                    })
                    .transpose()?;
                rules.rounds = *rounds;
                rules.round_seconds = *round_seconds;
                division.round_rules = Some(rules);
            }
            _ => return Err(INVALID_BOUT_FORMAT.into()),
        }
        Ok(())
    }
}

fn staged_sparring_seconds(division: &Division, bracket: Option<&Bracket>) -> Option<Vec<u32>> {
    if division.stage_format.is_none() || !matches!(division.discipline, Discipline::Sparring(_)) {
        return None;
    }
    let bracket = bracket?;
    bracket
        .scheduled_bouts()
        .into_iter()
        .map(|key| {
            let rules = division.round_rules_at(bracket, key)?;
            let rounds = u32::from(rules.rounds);
            Some(
                rounds * u32::from(rules.round_seconds)
                    + rounds.saturating_sub(1) * u32::from(rules.break_seconds),
            )
        })
        .collect()
}

/// Refresh displayed pairs and their editability from the canonical bracket.
pub(crate) fn load_live_brackets(path: &Path) -> Result<SecretaryDocument, String> {
    let mut document = load(path)?;
    document.preview.paired_mats = crate::lan::has_paired_mats(path);
    let store = Store::open(path).map_err(report_failure)?;
    let active_division = store
        .load_mat_state()
        .map_err(report_failure)?
        .filter(|state| state.on_board)
        .map(|state| state.division);
    let snapshot = store.load_results_snapshot().map_err(report_failure)?;
    let stamps = pace::timestamps(path, snapshot.revision).map_err(report_failure)?;
    // Older documents lack ages. Use the same calendar and IDs as category assignment.
    let ages: BTreeMap<_, _> = snapshot
        .entries
        .iter()
        .filter_map(|entry| {
            let age = champ_core::age_on(
                snapshot.settings.age_rule,
                entry.birth_date?,
                snapshot.settings.age_reference(),
            )?;
            Some((entry.id.0, age))
        })
        .collect();
    for athlete in &mut document.preview.athletes {
        athlete.age = ages.get(&athlete.id).copied();
    }
    let names: BTreeMap<_, _> = snapshot
        .entries
        .iter()
        .map(|entry| (Participant::Athlete(entry.id), entry.full_name.as_str()))
        .chain(
            snapshot
                .teams
                .iter()
                .map(|team| (Participant::Team(team.id), team.name.as_str())),
        )
        .collect();
    let mut shared_mats = BTreeMap::new();
    for entry in snapshot.divisions {
        let on_board = active_division == Some(entry.division.id);
        let group = crate::secretary_groups::key(&entry.division);
        let Some(displayed) = document
            .preview
            .divisions
            .iter_mut()
            .find(|division| division.id == group)
        else {
            continue;
        };
        displayed.name = champ_mat::setup::category_title(&entry.division, champ_mat::Lang::Ru);
        displayed.bout_format = SecretaryBoutFormat::of(&entry.division);
        displayed.format_lock = if on_board
            || matches!(
                crate::secretary_reports::division_state(&entry),
                champ_core::DivisionState::Running | champ_core::DivisionState::Finished
            ) {
            Some("started")
        } else if entry.mat.is_some_and(|mat| {
            *shared_mats
                .entry(mat)
                .or_insert_with(|| crate::lan::was_shared(path, mat))
        }) {
            Some("shared")
        } else {
            None
        };
        displayed.tul_timing = tul_timing::project(
            &entry.division,
            entry.bracket.as_ref(),
            &snapshot.entries,
            &snapshot.teams,
        );
        displayed.sparring_seconds =
            staged_sparring_seconds(&entry.division, entry.bracket.as_ref());
        displayed.has_bracket = entry.bracket.is_some();
        pace::update(displayed, &entry, &stamps, on_board);
        let Some(bracket) = entry.bracket else {
            continue;
        };
        displayed.entrants = group_entrants(&entry.division, &names);
        displayed.matches = match_lines(&entry.division, &bracket, &names);
        displayed.last_swap =
            last_swap_info(displayed, &bracket, &document.input.bracket_edits, on_board);
        if on_board {
            for row in &mut displayed.matches {
                row.can_swap = false;
            }
        }
    }
    Ok(document)
}

#[derive(Debug, Serialize)]
pub struct PrintableBracket {
    id: String,
    title: String,
    bracket: champ_mat::views::BracketView,
    officials: champ_store::ReportOfficials,
}

/// Reads the selected brackets and their rosters from one snapshot of the saved tournament.
pub(crate) fn print_brackets(
    path: &Path,
    ids: Vec<String>,
    lang: champ_mat::Lang,
) -> Result<Vec<PrintableBracket>, String> {
    const INVALID_SELECTION: &str = "print.bracket.selectionChanged";
    if ids.is_empty() {
        return Err(INVALID_SELECTION.into());
    }
    let snapshot = Store::open_read_only(path)
        .and_then(|store| store.load_results_snapshot())
        .map_err(report_failure)?;
    let mut available: BTreeMap<_, _> = snapshot
        .divisions
        .iter()
        .filter_map(|data| {
            data.bracket.as_ref().map(|bracket| {
                (
                    crate::secretary_groups::key(&data.division),
                    (&data.division, bracket),
                )
            })
        })
        .collect();
    ids.into_iter()
        .map(|id| {
            let (division, bracket) = available
                .remove(&id)
                .ok_or_else(|| INVALID_SELECTION.to_owned())?;
            let roster = champ_mat::Roster::build(
                division,
                &snapshot.entries,
                &snapshot.teams,
                &snapshot.delegations,
            );
            Ok(PrintableBracket {
                id,
                title: champ_mat::category_label(division, lang),
                bracket: champ_mat::views::printable_bracket(bracket, &roster),
                officials: snapshot.officials.clone(),
            })
        })
        .collect()
}

/// The current drawn category, for the secretary and the local mat's bracket editor.
pub fn bracket_editor(
    path: &Path,
    division_id: champ_core::DivisionId,
) -> Result<SecretaryDivision, String> {
    let (division, bracket, _) = Store::open(path)
        .and_then(|store| store.load_division(division_id))
        .map_err(report_failure)?;
    if bracket.is_none() {
        return Err("secretary.errors.groupEdit".into());
    }
    let key = crate::secretary_groups::key(&division);
    load_live_brackets(path)?
        .preview
        .divisions
        .into_iter()
        .find(|item| item.id == key)
        .ok_or_else(|| "secretary.errors.groupEdit".into())
}

fn last_swap_info(
    category: &SecretaryDivision,
    bracket: &Bracket,
    edits: &[BracketEdit],
    on_board: bool,
) -> Option<SecretaryLastSwap> {
    let (revision, swap) = crate::secretary_groups::pending_swap(edits, &category.id)?;
    let name = |id| {
        category
            .entrants
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.name.clone())
    };
    let summary = match swap {
        BracketEdit::Swap { first, second, .. } => SecretarySwapSummary::Athletes {
            athletes: [name(*first)?, name(*second)?],
        },
        BracketEdit::SwapPairs { first, second, .. } => SecretarySwapSummary::Pairs {
            bouts: [*first, *second],
        },
        BracketEdit::SwapColors { number, .. } => SecretarySwapSummary::Colors { bouts: [*number] },
        _ => return None,
    };
    Some(SecretaryLastSwap {
        revision,
        can_undo: !on_board && swap.swap_in(&mut bracket.clone(), true).is_ok(),
        summary,
    })
}

fn match_lines(
    division: &Division,
    bracket: &Bracket,
    names: &BTreeMap<Participant, &str>,
) -> Vec<SecretaryMatch> {
    let entrants: BTreeMap<_, _> = division
        .entrants
        .iter()
        .filter_map(|entry| names.get(&entry.participant).map(|&name| (entry.id, name)))
        .collect();
    let name = |id| entrants.get(&id).map(|name| (*name).to_owned());
    let mut matches: Vec<_> = bracket
        .bouts
        .iter()
        .filter_map(|(&key, bout)| {
            let champ_core::BoutKey::Main { round, .. } = key else {
                return None;
            };
            let (red, blue) = bracket.bout_entrants(key).ok()?;
            let winner = bout
                .winner
                .and_then(|side| match side {
                    champ_core::Side::Red => red,
                    champ_core::Side::Blue => blue,
                })
                .and_then(name);
            Some(SecretaryMatch {
                number: bout.number,
                round,
                red: red.and_then(name),
                blue: blue.and_then(name),
                red_id: red.map(|entrant| entrant.0),
                blue_id: blue.map(|entrant| entrant.0),
                can_swap: bracket.can_swap_pair(key),
                winner,
            })
        })
        .collect();
    matches.sort_by_key(|bout| bout.number);
    matches
}

pub(crate) fn load_day_plan_minutes(source: &Path) -> (u32, u32) {
    let Ok(connection) = rusqlite::Connection::open(source) else {
        return (4, 5);
    };
    let Ok(doc) = read_document(&connection) else {
        return (4, 5);
    };
    match doc.input.day_plan {
        Some(plan) => (
            u32::from(plan.minutes_per_tul.max(1)),
            u32::from(plan.minutes_per_bout.max(1)),
        ),
        None => (4, 5),
    }
}

fn read_document(connection: &rusqlite::Connection) -> Result<SecretaryDocument, String> {
    let supported: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'secretary_document')",
        [], |row| row.get(0),
    ).map_err(report_failure)?;
    if !supported {
        return Err("secretary.errors.legacyFormat".into());
    }
    let json: String = connection
        .query_row(
            "SELECT json FROM secretary_document WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .map_err(report_failure)?;
    let (input, mut preview): (SecretaryInput, SecretaryPreview) =
        serde_json::from_str(&json).map_err(report_failure)?;
    // Older secretary documents have no hasBracket field. The saved bracket itself decides
    // whether an available category can be printed, even when it contains no bout.
    let mut statement = connection
        .prepare(
            "SELECT COALESCE(CAST(d.source_category_id AS TEXT), 'manual-' || d.id)
             FROM division d JOIN bracket b ON b.division_id = d.id",
        )
        .map_err(report_failure)?;
    let bracket_groups = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(report_failure)?
        .collect::<Result<BTreeSet<_>, _>>()
        .map_err(report_failure)?;
    for division in &mut preview.divisions {
        division.has_bracket = bracket_groups.contains(&division.id);
    }
    Ok(SecretaryDocument { input, preview })
}

fn write_document(
    connection: &rusqlite::Connection,
    input: &SecretaryInput,
    preview: &SecretaryPreview,
) -> Result<(), String> {
    let encoded = serde_json::to_string(&(input, preview)).map_err(report_failure)?;
    connection
        .execute(
            "INSERT OR REPLACE INTO secretary_document VALUES (1, ?1)",
            [encoded],
        )
        .map_err(report_failure)?;
    Ok(())
}

/// Recheck ownership under the host action lock. An offline mat may hold unsent results
/// even if the category still looks untouched in the secretary's copy.
pub fn save_requested_formats(
    path: &Path,
    formats: BTreeMap<String, SecretaryBoutFormat>,
) -> Result<SecretaryDocument, String> {
    if crate::lan::has_saved_host(path) {
        let doc = load_live_brackets(path)?;
        if doc
            .preview
            .divisions
            .iter()
            .any(|d| d.format_lock == Some("shared") && formats.contains_key(&d.id))
        {
            return Err("secretary.errors.sharedFormat".into());
        }
    }
    save_bout_formats(path, formats)
}

pub(crate) fn save_bout_formats(
    path: &Path,
    formats: BTreeMap<String, SecretaryBoutFormat>,
) -> Result<SecretaryDocument, String> {
    if formats.is_empty() {
        return load_live_brackets(path);
    }
    let mut store = Store::open(path).map_err(report_failure)?;
    let mut document = load(path)?;
    let snapshot = store.load_results_snapshot().map_err(report_failure)?;
    let mut canonical: BTreeMap<_, _> = snapshot
        .divisions
        .into_iter()
        .map(|entry| {
            (
                crate::secretary_groups::key(&entry.division),
                entry.division,
            )
        })
        .collect();
    let mut updated = Vec::with_capacity(formats.len());
    for (id, format) in formats {
        let mut division = canonical.remove(&id).ok_or(INVALID_BOUT_FORMAT)?;
        let displayed = document
            .preview
            .divisions
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or(INVALID_BOUT_FORMAT)?;
        let before = SecretaryBoutFormat::of(&division);
        let had_round_rules = division.round_rules.is_some();
        format.apply(&mut division)?;
        let after = SecretaryBoutFormat::of(&division).ok_or(INVALID_BOUT_FORMAT)?;
        if before.as_ref() == Some(&after) && had_round_rules == division.round_rules.is_some() {
            continue;
        }
        displayed.bout_format = Some(after.clone());
        document.input.bout_formats.insert(id, after);
        updated.push(division);
    }
    if !updated.is_empty() {
        let encoded =
            serde_json::to_string(&(&document.input, &document.preview)).map_err(report_failure)?;
        store
            .save_bout_formats_with_secretary_document(&updated, &encoded)
            .map_err(|error| match error {
                champ_store::StoreError::DivisionAlreadyStarted => {
                    "secretary.errors.alreadyStarted".into()
                }
                other => report_failure(other),
            })?;
    }
    load_live_brackets(path)
}

pub fn save_plan(path: &Path, plan: SecretaryPlan) -> Result<SecretaryDocument, String> {
    // Upgrade older databases before the raw transaction updates the additive public-code column.
    drop(Store::open(path).map_err(report_failure)?);
    let mut connection =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(report_failure)?;
    let _ = connection.busy_timeout(std::time::Duration::from_secs(5));
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(report_failure)?;
    let transaction = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(report_failure)?;
    let mut document = read_document(&transaction)?;
    let persisted_divisions: Vec<(String, i64)> = transaction
        .prepare(
            "SELECT COALESCE(CAST(source_category_id AS TEXT), 'manual-' || id), id FROM division",
        )
        .map_err(report_failure)?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(report_failure)?
        .collect::<Result<_, _>>()
        .map_err(report_failure)?;
    let persisted_count = persisted_divisions.len();
    let division_ids: BTreeMap<_, _> = persisted_divisions.into_iter().collect();
    let displayed_keys: BTreeSet<_> = document
        .preview
        .divisions
        .iter()
        .map(|division| division.id.as_str())
        .collect();
    if division_ids.len() != persisted_count
        || displayed_keys.len() != document.preview.divisions.len()
        || displayed_keys
            .iter()
            .any(|key| !division_ids.contains_key(*key))
    {
        return Err(report_failure(
            "ambiguous or unknown secretary division key",
        ));
    }
    let existing = &document.input;
    let order_mode_changed =
        existing.order_by_division.is_empty() != plan.order_by_division.is_empty();
    let changed = existing.mat_by_division != plan.mat_by_division
        || existing.order_by_division != plan.order_by_division
        || existing.reporting_by_division != plan.reporting_by_division;
    let previous: BTreeMap<_, _> = document
        .preview
        .divisions
        .iter()
        .map(|division| {
            (
                division.id.clone(),
                (division.mat, division.order, division.reporting),
            )
        })
        .collect();
    document.input.mat_by_division = plan.mat_by_division;
    let mut extra_mats: Vec<u8> = plan
        .extra_mats
        .into_iter()
        .filter(|&mat| (1..=50).contains(&mat))
        .collect();
    extra_mats.sort_unstable();
    extra_mats.dedup();
    document.input.extra_mats = extra_mats;
    document.input.category_codes = plan
        .category_codes
        .into_iter()
        .filter(|(_, code)| !code.is_empty())
        .collect();
    document.input.order_by_division = plan.order_by_division;
    document.input.reporting_by_division = plan.reporting_by_division;
    document.input.day_plan = plan.day_plan;
    // A live transfer preserves the public identifier printed on existing paperwork.
    // Only the exact persisted code AND assignment may retain its historical mat digits.
    let retained_codes: BTreeMap<String, (u8, String)> = transaction
        .prepare("SELECT COALESCE(CAST(source_category_id AS TEXT), 'manual-' || id), COALESCE(mat_id,0), code FROM division WHERE code IS NOT NULL")
        .map_err(report_failure)?
        .query_map([], |row| Ok((row.get::<_,String>(0)?, (row.get::<_,u8>(1)?,row.get::<_,String>(2)?))))
        .map_err(report_failure)?.collect::<Result<_,_>>().map_err(report_failure)?;
    validate_plan_with_retained_codes(&document.input, &retained_codes)?;
    for division in &mut document.preview.divisions {
        division.code = document.input.category_codes.get(&division.id).cloned();
        if let Some(&reporting) = document.input.reporting_by_division.get(&division.id) {
            division.reporting = reporting;
        }
        division.mat = document
            .input
            .mat_by_division
            .get(&division.id)
            .copied()
            .unwrap_or(1);
    }
    document.preview.divisions.sort_by_key(|division| {
        document
            .input
            .order_by_division
            .get(&division.id)
            .copied()
            .unwrap_or(division.order)
    });
    if changed {
        for (index, division) in document.preview.divisions.iter_mut().enumerate() {
            division.order = index as u32 + 1;
            let unchanged = previous.get(&division.id)
                == Some(&(division.mat, division.order, division.reporting));
            if unchanged && !order_mode_changed {
                continue;
            }
            let division_id = division_ids[&division.id];
            if unchanged {
                transaction
                    .execute(
                        "UPDATE division SET seq = ?1 WHERE id = ?2",
                        (
                            division.order
                                | if document.input.order_by_division.is_empty() {
                                    0
                                } else {
                                    champ_mat::setup::EXPLICIT_ORDER
                                },
                            division_id,
                        ),
                    )
                    .map_err(report_failure)?;
                continue;
            }
            let started: bool = transaction
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM division d WHERE d.id = ?1 AND (
                 EXISTS(SELECT 1 FROM mat_state s WHERE s.division_id = d.id) OR
                 EXISTS(SELECT 1 FROM mat_outbox o WHERE o.division_id = d.id)))",
                    [division_id],
                    |row| row.get(0),
                )
                .map_err(report_failure)?;
            if started {
                return Err("secretary.errors.alreadyStarted".into());
            }
            if division.mat > 0 {
                upsert_mat(&transaction, division.mat)?;
            }
            transaction
                .execute(
                    "UPDATE division SET mat_id = ?1, seq = ?2, reporting = ?4 WHERE id = ?3",
                    (
                        (division.mat > 0).then_some(division.mat),
                        division.order
                            | if document.input.order_by_division.is_empty() {
                                0
                            } else {
                                champ_mat::setup::EXPLICIT_ORDER
                            },
                        division_id,
                        if division.reporting {
                            "reporting"
                        } else {
                            "non_reporting"
                        },
                    ),
                )
                .map_err(report_failure)?;
        }
    }
    // Clear first so exchanging two valid public codes does not hit the unique index mid-update.
    for division in &document.preview.divisions {
        transaction
            .execute(
                "UPDATE division SET code = NULL WHERE id = ?1",
                [division_ids[&division.id]],
            )
            .map_err(report_failure)?;
    }
    for division in &document.preview.divisions {
        let division_id = division_ids[&division.id];
        transaction
            .execute(
                "UPDATE division SET code = ?1 WHERE id = ?2",
                (&division.code, division_id),
            )
            .map_err(report_failure)?;
    }
    write_document(&transaction, &document.input, &document.preview)?;
    transaction.commit().map_err(report_failure)?;
    load_live_brackets(path)
}

fn upsert_mat(connection: &rusqlite::Connection, mat: u8) -> Result<(), String> {
    connection
        .execute(
            "INSERT OR IGNORE INTO mat (id, name, seq) VALUES (?1, ?2, ?1)",
            (mat, format!("Ковёр {mat}")),
        )
        .map_err(report_failure)?;
    Ok(())
}

pub fn mandate(source: &Path, target: &Path, rows: &str) -> Result<SecretaryDocument, String> {
    let mut document = load(source)?;
    let store = Store::open(source).map_err(report_failure)?;
    let mat_state = store.load_mat_state().map_err(report_failure)?;
    if mat_state.as_ref().is_some_and(|state| state.on_board) {
        return Err("secretary.errors.boutOnBoard".into());
    }
    let started = mat_state.is_some() || !store.load_outbox().map_err(report_failure)?.is_empty();
    let mut entries = store.load_entries().map_err(report_failure)?;
    if rows.len() > 800_000 {
        return Err("secretary.errors.tooLong".into());
    }
    let known: BTreeSet<_> = document
        .preview
        .athletes
        .iter()
        .map(|athlete| athlete.id)
        .collect();
    let mut touched = BTreeSet::new();
    for (index, row) in rows
        .lines()
        .enumerate()
        .filter(|(_, row)| !row.trim().is_empty())
    {
        let error = |key| format!("secretary.errors.{key}:{}", index + 1);
        let fields: Vec<_> = row.split('\t').map(str::trim).collect();
        if !(3..=7).contains(&fields.len()) {
            return Err(error("rowColumns"));
        }
        let (id, weight, admitted) = (fields[0], fields[1], fields[2]);
        let id = id
            .parse::<i64>()
            .ok()
            .filter(|id| known.contains(id) && touched.insert(*id))
            .ok_or_else(|| error("rowAthlete"))?;
        let weight_grams = if weight.is_empty() {
            document
                .input
                .mandate_by_athlete
                .get(&id)
                .and_then(|row| row.weight_grams)
        } else {
            Some(
                parse_weight(weight)
                    .ok_or_else(|| error("rowWeight"))?
                    .as_grams(),
            )
        };
        let admitted = match admitted.to_lowercase().as_str() {
            "yes" | "да" | "1" => true,
            "no" | "нет" | "0" => false,
            _ => return Err(error("rowAdmission")),
        };
        let previous = document.input.mandate_by_athlete.get(&id);
        let qualification = match fields.get(3).copied().filter(|value| !value.is_empty()) {
            Some(value) => Some(parse_qualification(value).ok_or_else(|| error("rowQual"))?),
            None => previous.and_then(|row| row.qualification),
        };
        let document_note = if fields.len() > 4 {
            let value = fields[4];
            if value.is_empty() {
                None
            } else {
                Some(value.to_owned())
            }
        } else {
            previous.and_then(|row| row.document_note.clone())
        };
        if document_note
            .as_ref()
            .is_some_and(|note| note.chars().count() > 500)
        {
            return Err(error("rowRequired"));
        }
        let source = fields.get(5).copied().unwrap_or("mandate");
        if !matches!(source, "mandate" | "email") {
            return Err(error("rowRequired"));
        }
        let paid =
            match fields
                .get(6)
                .copied()
                .unwrap_or(if source == "mandate" { "yes" } else { "no" })
            {
                "yes" => true,
                "no" => false,
                _ => return Err(error("rowRequired")),
            };
        let athlete = document
            .preview
            .athletes
            .iter_mut()
            .find(|athlete| athlete.id == id)
            .ok_or(FAILED)?;
        let values = |athlete: &SecretaryAthlete| {
            vec![
                format!("{}", athlete.weight_grams as f64 / 1000.0),
                if athlete.admitted {
                    "yes".into()
                } else {
                    "no".into()
                },
                athlete.qualification.clone().unwrap_or_default(),
                athlete.document_note.clone().unwrap_or_default(),
            ]
        };
        let before = values(athlete);
        if let Some(weight) = weight_grams {
            athlete.weight_grams = weight;
        }
        athlete.admitted = admitted;
        if let Some(qual) = qualification {
            athlete.qualification = Some(match qual.kind() {
                champ_core::QualKind::Gup(n) => format!("{n} гуп"),
                champ_core::QualKind::Dan(n) => format!("{n} дан"),
            });
        }
        athlete.document_note = document_note.clone();
        let after = values(athlete);
        if before != after {
            document.input.correction_log.push(SecretaryCorrection {
                fields: vec![],
                athlete_id: id,
                name: athlete.name.clone(),
                at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(report_failure)?
                    .as_secs(),
                source: source.into(),
                paid,
                check_category: started && before[..3] != after[..3],
                before,
                after,
            });
        }
        if let Some(entry) = entries.iter_mut().find(|entry| entry.id.0 == id) {
            if let Some(weight) = weight_grams {
                entry.weight = Some(Weight::grams(weight));
                entry.weight_text = format!("{}.{:03}", weight / 1000, weight % 1000);
            }
            if let Some(qual) = qualification {
                entry.tech_qual = Some(qual);
            }
        }
        document.input.mandate_by_athlete.insert(
            id,
            MandateRow {
                weight_grams,
                admitted,
                qualification,
                document_note,
            },
        );
    }
    if touched.is_empty() {
        return Err("secretary.errors.noEntries".into());
    }
    if started {
        let settings = store.load_settings().map_err(report_failure)?;
        let scheme = store
            .load_scheme(settings.scheme_id)
            .map_err(report_failure)?;
        document.preview.weight_warnings =
            stored_weight_warnings(&document.input, &entries, &settings, &scheme)?;
        crate::commands::copy_tournament(source, target)?;
        let update = || -> Result<(), String> {
            let mut connection = rusqlite::Connection::open(target).map_err(report_failure)?;
            let transaction = connection.transaction().map_err(report_failure)?;
            for entry in entries.iter().filter(|entry| touched.contains(&entry.id.0)) {
                transaction
                    .execute(
                        "UPDATE athlete_entry SET weight_g = ?1, tech_qual = ?2, weight_text = ?4 WHERE id = ?3",
                        (
                            entry.weight.map(Weight::as_grams),
                            entry.tech_qual.map(Qualification::index),
                            entry.id.0,
                            &entry.weight_text,
                        ),
                    )
                    .map_err(report_failure)?;
            }
            write_document(&transaction, &document.input, &document.preview)?;
            transaction.commit().map_err(report_failure)
        };
        if let Err(error) = update() {
            let _ = fs::remove_file(target);
            return Err(error);
        }
    } else {
        document.preview = prepare(target, document.input.clone())?;
        copy_saved_metadata(source, target, &store)?;
    }
    Ok(document)
}

fn copy_saved_metadata(source: &Path, target: &Path, store: &Store) -> Result<(), String> {
    let officials = store.load_report_officials().map_err(report_failure)?;
    if officials != champ_store::ReportOfficials::default() {
        let saved = Store::open(target)
            .and_then(|mut target_store| target_store.save_report_officials(&officials));
        if let Err(error) = saved {
            let _ = fs::remove_file(target);
            return Err(report_failure(error));
        }
    }
    if let Ok(src_db) =
        rusqlite::Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    {
        if let Ok(Some(banner)) = crate::tournament_banner::changed(&src_db, None) {
            if banner.data_url.is_some() {
                let _ = crate::tournament_banner::save(
                    target,
                    banner.data_url.as_deref(),
                    banner.date.as_deref(),
                );
            }
        }
    }
    Ok(())
}

pub fn rename_group_in_place(
    path: &Path,
    div_key: &str,
    name: &str,
) -> Result<SecretaryDocument, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 200 {
        return Err("secretary.errors.groupEdit".into());
    }
    let mut connection = rusqlite::Connection::open(path).map_err(report_failure)?;
    let _ = connection.busy_timeout(std::time::Duration::from_secs(5));
    let transaction = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(report_failure)?;
    let mut document = read_document(&transaction)?;
    let found = document
        .preview
        .divisions
        .iter_mut()
        .find(|d| d.id == div_key)
        .ok_or_else(|| "secretary.errors.groupEdit".to_owned())?;
    found.name = trimmed.to_owned();
    document
        .input
        .group_edits
        .push(crate::secretary_groups::GroupEdit::Rename {
            source: div_key.to_owned(),
            name: trimmed.to_owned(),
        });
    transaction
        .execute(
            "UPDATE division SET name = ?1 WHERE COALESCE(CAST(source_category_id AS TEXT), 'manual-' || id) = ?2",
            (trimmed, div_key),
        )
        .map_err(report_failure)?;
    write_document(&transaction, &document.input, &document.preview)?;
    transaction.commit().map_err(report_failure)?;
    drop(connection);
    load_live_brackets(path)
}

pub fn edit_group_saved(
    source: &Path,
    target: &Path,
    edit: crate::secretary_groups::GroupEdit,
) -> Result<SecretaryDocument, String> {
    let mut document = load(source)?;
    let store = Store::open(source).map_err(report_failure)?;
    let mat_state = store.load_mat_state().map_err(report_failure)?;
    if mat_state.as_ref().is_some_and(|state| state.on_board) {
        return Err("secretary.errors.boutOnBoard".into());
    }
    if let crate::secretary_groups::GroupEdit::Rename {
        source: ref div_key,
        ref name,
    } = edit
    {
        let div_key = div_key.clone();
        let trimmed = name.trim().to_owned();
        if trimmed.is_empty() || trimmed.chars().count() > 200 {
            return Err("secretary.errors.groupEdit".into());
        }
        let found = document
            .preview
            .divisions
            .iter_mut()
            .find(|d| d.id == div_key)
            .ok_or_else(|| "secretary.errors.groupEdit".to_owned())?;
        found.name = trimmed.clone();
        document.input.group_edits.push(edit);
        crate::commands::copy_tournament(source, target)?;
        let update = || -> Result<(), String> {
            let mut connection = rusqlite::Connection::open(target).map_err(report_failure)?;
            let transaction = connection.transaction().map_err(report_failure)?;
            transaction
                .execute(
                    "UPDATE division SET name = ?1 WHERE COALESCE(CAST(source_category_id AS TEXT), 'manual-' || id) = ?2",
                    (&trimmed, &div_key),
                )
                .map_err(report_failure)?;
            write_document(&transaction, &document.input, &document.preview)?;
            transaction.commit().map_err(report_failure)
        };
        if let Err(error) = update() {
            let _ = fs::remove_file(target);
            return Err(error);
        }
        return Ok(document);
    }

    let has_results = !store.load_outbox().map_err(report_failure)?.is_empty()
        || document
            .preview
            .divisions
            .iter()
            .any(|d| d.scored_played > 0 || d.matches.iter().any(|m| m.winner.is_some()));
    if has_results {
        return Err("secretary.errors.alreadyStarted".into());
    }

    let affected: BTreeSet<String> = match &edit {
        crate::secretary_groups::GroupEdit::Place { target, .. } => {
            BTreeSet::from([target.clone()])
        }
        crate::secretary_groups::GroupEdit::Split { source, .. }
        | crate::secretary_groups::GroupEdit::Rename { source, .. } => {
            BTreeSet::from([source.clone()])
        }
        crate::secretary_groups::GroupEdit::Merge { source, target, .. }
        | crate::secretary_groups::GroupEdit::Move { source, target, .. }
        | crate::secretary_groups::GroupEdit::SwapBetween { source, target, .. } => {
            BTreeSet::from([source.clone(), target.clone()])
        }
    };
    document
        .input
        .bracket_edits
        .retain(|b| !affected.contains(b.group()));
    document
        .input
        .category_codes
        .retain(|id, _| !affected.contains(id));
    document.input.group_edits.push(edit);

    document.preview = prepare(target, document.input.clone())?;
    copy_saved_metadata(source, target, &store)?;
    Ok(document)
}

pub fn update_roster_saved(
    source: &Path,
    target: &Path,
    signup_rows: Vec<SignupRow>,
    ldj_files: Vec<champ_core::LdjFile>,
) -> Result<SecretaryDocument, String> {
    let mut document = load(source)?;
    let store = Store::open(source).map_err(report_failure)?;
    let mat_state = store.load_mat_state().map_err(report_failure)?;
    if mat_state.as_ref().is_some_and(|state| state.on_board) {
        return Err("secretary.errors.boutOnBoard".into());
    }
    let has_results = !store.load_outbox().map_err(report_failure)?.is_empty()
        || document
            .preview
            .divisions
            .iter()
            .any(|d| d.scored_played > 0 || d.matches.iter().any(|m| m.winner.is_some()));
    if has_results {
        return Err("secretary.errors.alreadyStarted".into());
    }
    let old_keys: Vec<(String, String, String)> = document
        .input
        .signup_rows
        .iter()
        .map(|r| {
            (
                r.full_name.trim().to_lowercase(),
                r.birth_date.trim().to_owned(),
                r.sex.trim().to_lowercase(),
            )
        })
        .collect();
    let new_keys: Vec<(String, String, String)> = signup_rows
        .iter()
        .map(|r| {
            (
                r.full_name.trim().to_lowercase(),
                r.birth_date.trim().to_owned(),
                r.sex.trim().to_lowercase(),
            )
        })
        .collect();
    let ordinal_shifted =
        old_keys.len() != new_keys.len() || old_keys.iter().zip(&new_keys).any(|(a, b)| a != b);
    document.input.signup_rows = signup_rows;
    document.input.ldj_files = ldj_files;
    if ordinal_shifted {
        // Sequential athlete/entrant IDs change when rows are inserted, deleted, or reordered.
        // Drop ID-keyed overrides so they never silently apply to the wrong athletes.
        document.input.entry_overrides.clear();
        document.input.entry_form_overrides.clear();
        document.input.mandate_by_athlete.clear();
        document.input.teams.clear();
        document.input.bracket_edits.clear();
        document
            .input
            .group_edits
            .retain(|edit| matches!(edit, crate::secretary_groups::GroupEdit::Rename { .. }));
    }
    if let Ok(next_preview) = preview(document.input.clone()) {
        let valid_ids: BTreeSet<String> = next_preview
            .divisions
            .iter()
            .map(|d| d.id.clone())
            .collect();
        document
            .input
            .category_codes
            .retain(|id, _| valid_ids.contains(id));
    } else if !document.input.group_edits.is_empty() {
        document
            .input
            .group_edits
            .retain(|edit| matches!(edit, crate::secretary_groups::GroupEdit::Rename { .. }));
        if let Ok(next_preview) = preview(document.input.clone()) {
            let valid_ids: BTreeSet<String> = next_preview
                .divisions
                .iter()
                .map(|d| d.id.clone())
                .collect();
            document
                .input
                .category_codes
                .retain(|id, _| valid_ids.contains(id));
        } else {
            document.input.group_edits.clear();
        }
    }
    document.preview = prepare(target, document.input.clone())?;
    copy_saved_metadata(source, target, &store)?;
    Ok(document)
}

/// Write only to a new file. The caller publishes the path after preparation succeeds.
pub fn prepare(path: &Path, mut input: SecretaryInput) -> Result<SecretaryPreview, String> {
    legacy_groups::apply_plan_defaults(&mut input)?;
    let draft = draft(input.clone())?;
    if !draft.preview.unassigned.is_empty() {
        return Err("secretary.errors.unassigned".into());
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            if error.kind() == ErrorKind::AlreadyExists {
                "secretary.errors.exists".to_owned()
            } else {
                report_failure(error)
            }
        })?;
    if let Err(error) = save(path, &input, &draft) {
        if let Err(cleanup) = fs::remove_file(path) {
            tracing::warn!(%cleanup, "could not remove an incomplete secretary demonstration file");
        }
        return Err(error);
    }
    Ok(draft.preview)
}

fn save(path: &Path, input: &SecretaryInput, draft: &Draft) -> Result<(), String> {
    let mut store = Store::open(path).map_err(report_failure)?;
    store.save_scheme(&draft.scheme).map_err(report_failure)?;
    store
        .save_settings(&draft.settings)
        .map_err(report_failure)?;
    store
        .save_delegations(&draft.delegations)
        .map_err(report_failure)?;
    store.save_entries(&draft.entries).map_err(report_failure)?;
    store.save_teams(&draft.teams).map_err(report_failure)?;
    store
        .save_ldj_files(&draft.ldj_files)
        .map_err(report_failure)?;
    let mats: BTreeSet<_> = draft
        .preview
        .divisions
        .iter()
        .map(|division| division.mat)
        .filter(|mat| *mat > 0)
        .collect();
    let mats: Vec<_> = mats
        .into_iter()
        .map(|num| Mat {
            id: MatId(i64::from(num)),
            name: input
                .legacy_mat_names
                .get(&num)
                .cloned()
                .unwrap_or_else(|| format!("Ковёр {num}")),
            seq: u32::from(num),
        })
        .collect();
    store.save_mats(&mats).map_err(report_failure)?;
    for (division, bracket, scored) in &draft.drawn {
        store
            .save_division(division, bracket.as_ref(), scored.as_ref())
            .map_err(report_failure)?;
    }
    drop(store);

    // `Division` omits the persisted assignment, so the store leaves it untouched on result edits.
    let mut connection = rusqlite::Connection::open(path).map_err(report_failure)?;
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(report_failure)?;
    let transaction = connection.transaction().map_err(report_failure)?;
    transaction.execute(
        "CREATE TABLE secretary_document (id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL)",
        [],
    ).map_err(report_failure)?;
    write_document(&transaction, input, &draft.preview)?;
    for ((division, _, _), projected) in draft.drawn.iter().zip(&draft.preview.divisions) {
        transaction
            .execute(
                "UPDATE division SET mat_id = ?1 WHERE id = ?2",
                ((projected.mat > 0).then_some(projected.mat), division.id.0),
            )
            .map_err(report_failure)?;
    }
    transaction.commit().map_err(report_failure)
}

fn draft(mut input: SecretaryInput) -> Result<Draft, String> {
    legacy_groups::apply_plan_defaults(&mut input)?;
    let imported = input.legacy_groups.is_some();
    let draw = !imported || input.legacy_draw;
    let name = input.name.trim();
    if name.is_empty() {
        return Err("secretary.errors.missingName".into());
    }
    if name.chars().count() > 160 || input.signups.len() > 800_000 {
        return Err("secretary.errors.tooLong".into());
    }
    validate_plan(&input)?;
    let date = input.date.unwrap_or(DEMO_DATE);
    if let Some(end) = input.end_date {
        Date::new(end.year, end.month, end.day)
            .filter(|_| (1900..=2200).contains(&end.year))
            .ok_or("secretary.errors.invalidDate")?;
    }
    Date::new(date.year, date.month, date.day)
        .filter(|_| (1900..=2200).contains(&date.year))
        .ok_or("secretary.errors.invalidDate")?;
    let (mut delegations, mut entries) = parse_signups(&input.signups, date.year)?;
    let disciplines = match input.discipline {
        SecretaryDiscipline::Sparring => BTreeSet::from([SPARRING]),
        SecretaryDiscipline::Tul => BTreeSet::from([Discipline::Tul]),
        SecretaryDiscipline::Both => BTreeSet::from([Discipline::Tul, SPARRING]),
        SecretaryDiscipline::Scored => BTreeSet::from([Discipline::SpecialTechnique]),
    };
    for entry in &mut entries {
        entry.disciplines = disciplines.clone();
    }
    let mut ldj_files = input.ldj_files.clone();
    let signup_start = entries.len();
    for (index, file) in ldj_files.iter_mut().enumerate() {
        file.id = champ_core::LdjFileId(index as i64 + 1);
    }
    import_workbooks(
        &input.signup_rows,
        &ldj_files,
        &disciplines,
        &mut delegations,
        &mut entries,
        imported,
    )?;
    let regular_entry_count = entries.len();
    import_workbooks(
        &input.late_signup_rows,
        &[],
        &disciplines,
        &mut delegations,
        &mut entries,
        false,
    )?;
    if entries.is_empty() {
        return Err("secretary.errors.noEntries".into());
    }
    if entries.len() > MAX_SIGNUPS {
        return Err(format!(
            "secretary.errors.tooManySignups:{}:{MAX_SIGNUPS}",
            entries.len()
        ));
    }
    let custom = (!imported && !input.category_rules.trim().is_empty())
        .then(|| custom_scheme(&input.category_rules))
        .transpose()?;
    // Keep the historical dan fallback only when the requested meter event
    // has no matching category in the tournament's custom scheme.
    for entry in &mut entries[signup_start..] {
        let Some(qual) = entry.tech_qual else {
            continue;
        };
        if matches!(qual.kind(), champ_core::QualKind::Dan(_))
            && entry.disciplines.contains(&Discipline::PowerMeter)
            && !entry.disciplines.contains(&Discipline::Breaking)
        {
            let age = entry
                .birth_date
                .and_then(|birth| champ_core::age_on(input.age_rule, birth, date));
            let meter = custom.as_ref().is_some_and(|scheme| {
                scheme.age_groups.iter().any(|group| {
                    group.mode == champ_core::Mode::Individual
                        && group.sex == entry.sex
                        && age.is_some_and(|a| group.age.contains(a))
                        && group.categories.iter().any(|category| {
                            category.discipline == Discipline::PowerMeter
                                && category.qual.contains(qual)
                        })
                })
            });
            if !meter {
                entry.disciplines.remove(&Discipline::PowerMeter);
                entry.disciplines.insert(Discipline::Breaking);
            }
        }
    }
    for entry in &mut entries {
        if let Some(corrected) = input.entry_overrides.get(&entry.id.0) {
            *entry = corrected.clone();
        }
    }
    if let Some(groups) = &input.legacy_groups {
        for group in groups {
            for entry in entries
                .iter_mut()
                .filter(|entry| group.athletes.contains(&entry.id.0))
            {
                entry.disciplines.insert(group.discipline);
            }
        }
    }
    let athletes = entries
        .iter_mut()
        .map(|entry| {
            let update = input.mandate_by_athlete.get(&entry.id.0);
            if update.is_some_and(|row| !row.admitted) {
                entry.disciplines.clear();
            }
            if let Some(grams) = update.and_then(|row| row.weight_grams) {
                entry.weight = Some(Weight::grams(grams));
                entry.weight_text = format!("{}.{:03}", grams / 1000, grams % 1000);
            }
            if let Some(qualification) = update.and_then(|row| row.qualification) {
                entry.tech_qual = Some(qualification);
            }
            SecretaryAthlete {
                id: entry.id.0,
                age: entry
                    .birth_date
                    .and_then(|birth| champ_core::age_on(input.age_rule, birth, date)),
                name: entry.full_name.clone(),
                club: entry.affiliation.club.clone(),
                region: entry.affiliation.region.clone(),
                coach: entry.affiliation.coach.clone(),
                applicant: entry.affiliation.department.clone(),
                weight_grams: entry.weight.map_or(0, Weight::as_grams),
                admitted: update.is_none_or(|row| row.admitted),
                qualification: entry.tech_qual.map(|qual| match qual.kind() {
                    champ_core::QualKind::Gup(number) => format!("{number} гуп"),
                    champ_core::QualKind::Dan(number) => format!("{number} дан"),
                }),
                document_note: update.and_then(|row| row.document_note.clone()),
            }
        })
        .collect();
    let teams = register_teams(
        &input.teams,
        &entries,
        date,
        &input.mandate_by_athlete,
        input.world_cup_teams,
        input.age_rule,
    )?;
    let imported_groups = input
        .legacy_groups
        .as_deref()
        .map(|groups| legacy_groups::build(groups, &entries))
        .transpose()?;
    let (mut scheme, imported_grouping) = if let Some((scheme, grouping)) = imported_groups {
        (scheme, Some(grouping))
    } else if let Some(scheme) = custom {
        (scheme, None)
    } else {
        match input.legacy_scheme_id {
            Some(id) => (custom_categories::legacy_scheme(id)?, None),
            None => (demo_scheme(&entries), None),
        }
    };
    let settings = TournamentSettings {
        name: name.to_owned(),
        place: input.legacy_place.clone().unwrap_or_default(),
        start_date: date,
        end_date: input.end_date.unwrap_or(date),
        scheme_id: scheme.id,
        separation: input.separation.unwrap_or(SeparationLevel::Hierarchy),
        draw_mode: input.draw_mode.unwrap_or(champ_core::DrawMode::Spread),
        age_rule: input.age_rule,
        tied_third: input
            .tied_third
            .unwrap_or(champ_core::TiedThird::ShareTwoBronzes),
        ..TournamentSettings::default()
    };
    settings
        .validate()
        .map_err(|_| "secretary.errors.invalidDate")?;
    let late_participants: BTreeSet<_> = entries.iter().skip(regular_entry_count).map(|entry| Participant::Athlete(entry.id)).filter(|participant| input.bracket_edits.iter().any(|edit| matches!(edit, BracketEdit::Add { participant: added, .. } if added == participant))).collect();
    let groupable_entries: Vec<_> = entries
        .iter()
        .filter(|entry| !late_participants.contains(&Participant::Athlete(entry.id)))
        .cloned()
        .collect();
    let mut grouping = imported_grouping.unwrap_or_else(|| {
        assign(
            &GroupingInput {
                settings: &settings,
                scheme: &scheme,
                entries: &groupable_entries,
                teams: &teams,
            },
            1,
            1,
        )
    });

    for division in &mut grouping.divisions {
        division
            .entrants
            .retain(|entry| !late_participants.contains(&entry.participant));
    }
    grouping
        .divisions
        .retain(|division| !division.entrants.is_empty());
    grouping
        .unassigned
        .retain(|entry| !late_participants.contains(&entry.participant));
    crate::secretary_groups::apply_groups(
        &mut grouping,
        &mut scheme,
        &input.group_edits,
        &settings,
        &groupable_entries,
        &teams,
    )?;
    let eligibility = GroupingInput {
        settings: &settings,
        scheme: &scheme,
        entries: &entries,
        teams: &teams,
    };
    // Preserve the previous default key for draws using the original layout.
    let key_level = if settings.draw_mode == champ_core::DrawMode::Legacy
        && settings.separation == SeparationLevel::Hierarchy
    {
        SeparationLevel::Club
    } else {
        settings.separation
    };
    let affiliations: BTreeMap<_, _> = entries
        .iter()
        .map(|entry| (Participant::Athlete(entry.id), &entry.affiliation))
        .chain(
            teams
                .iter()
                .map(|team| (Participant::Team(team.id), &team.affiliation)),
        )
        .collect();
    let names: BTreeMap<_, _> = entries
        .iter()
        .map(|entry| (Participant::Athlete(entry.id), entry.full_name.as_str()))
        .chain(
            teams
                .iter()
                .map(|team| (Participant::Team(team.id), team.name.as_str())),
        )
        .collect();
    let unassigned = grouping
        .unassigned
        .iter()
        .map(|item| SecretaryUnassigned {
            participant: item.participant,
            name: names
                .get(&item.participant)
                .copied()
                .unwrap_or("—")
                .to_owned(),
            reason: unassigned_reason(&item.reason),
            eligible_group_ids: grouping
                .divisions
                .iter()
                .filter(|division| {
                    division.mode == item.mode
                        && division.discipline == item.discipline
                        && crate::secretary_groups::eligible_for_division(
                            &eligibility,
                            division,
                            item.participant,
                        )
                })
                .map(crate::secretary_groups::key)
                .collect(),
        })
        .collect();
    let auto_placed = grouping
        .auto_placed
        .iter()
        .filter(|item| {
            grouping.divisions.iter().any(|division| {
                division.source_category == Some(item.chosen)
                    && division
                        .entrants
                        .iter()
                        .any(|entry| entry.participant == item.participant)
            })
        })
        .map(|item| SecretaryAutoPlacement {
            participant: item.participant,
            name: names
                .get(&item.participant)
                .copied()
                .unwrap_or("—")
                .to_owned(),
            chosen: item.chosen.0.to_string(),
            candidates: item
                .candidates
                .iter()
                .filter_map(|id| {
                    scheme
                        .category(*id)
                        .map(|(group, _)| SecretaryCategoryChoice {
                            id: id.0.to_string(),
                            name: group.name.clone(),
                        })
                })
                .collect(),
        })
        .collect();
    let mut grouping_warnings: Vec<_> = grouping
        .warnings
        .iter()
        .filter_map(|warning| {
            if let champ_core::DivisionWarning::PossibleDuplicate { a, b } = warning {
                Some(SecretaryGroupingWarning {
                    kind: "possibleDuplicate".into(),
                    names: [*a, *b]
                        .iter()
                        .map(|id| {
                            names
                                .get(&Participant::Athlete(*id))
                                .copied()
                                .unwrap_or("—")
                                .to_owned()
                        })
                        .collect(),
                    category: None,
                })
            } else {
                None
            }
        })
        .collect();
    let mut next_entry = grouping
        .divisions
        .iter()
        .flat_map(|d| &d.entrants)
        .map(|e| e.id.0)
        .max()
        .unwrap_or(0)
        + 1;
    let mut drawn = Vec::with_capacity(grouping.divisions.len());
    let mut divisions = Vec::with_capacity(grouping.divisions.len());
    let compatible_groups: BTreeMap<_, _> = grouping
        .divisions
        .iter()
        .map(|division| {
            (
                crate::secretary_groups::key(division),
                compatible_group_ids(division, &grouping.divisions),
            )
        })
        .collect();
    let mut grouped = grouping.divisions;
    grouped.sort_by_key(|division| {
        let order = division
            .source_category
            .and_then(|category| input.order_by_division.get(&category.0.to_string()));
        (order.copied().unwrap_or(u32::MAX), division.seq)
    });
    for (index, mut division) in grouped.into_iter().enumerate() {
        let order = index as u32 + 1;
        division.seq = if input.order_by_division.is_empty() {
            order
        } else {
            order | champ_mat::setup::EXPLICIT_ORDER
        };
        let category = division.source_category.ok_or(FAILED)?;
        let id = category.0.to_string();
        if let Some(&reporting) = input.reporting_by_division.get(&id) {
            division.reporting = if reporting {
                Reporting::Reporting
            } else {
                Reporting::NonReporting
            };
        }
        let black_belt = division
            .qual
            .and_then(|qual| qual.from)
            .is_some_and(|qual| Qualification::dan(1).is_some_and(|first_dan| qual >= first_dan));
        let mat = input.mat_by_division.get(&id).copied().unwrap_or(1);
        division.code = input
            .category_codes
            .get(&id)
            .filter(|code| !code.is_empty())
            .cloned();
        if let Some(format) = input.bout_formats.get(&id) {
            format.apply(&mut division)?;
        }
        let name = champ_mat::setup::category_title(&division, champ_mat::Lang::Ru);
        let entrants: Vec<_> = division
            .entrants
            .iter()
            .map(|entrant| DrawEntrant {
                id: entrant.id,
                key: affiliations
                    .get(&entrant.participant)
                    .and_then(|affiliation| separation_key(affiliation, key_level)),
                seed: None,
            })
            .collect();
        if let Some(format) = division.scored_format.clone() {
            let ids: Vec<_> = entrants.iter().map(|entry| entry.id).collect();
            let list = draw.then(|| {
                if imported {
                    champ_core::ScoredList::from_order(format, settings.tied_third, &ids)
                } else {
                    champ_core::ScoredList::new(
                        format,
                        settings.tied_third,
                        &ids,
                        category.0 as u64,
                    )
                }
            });
            let (scored_played, scored_closed) = list
                .as_ref()
                .map(|l| {
                    let board = l.leaderboard();
                    let played = if l.closed {
                        board.len().max(ids.len())
                    } else {
                        board
                            .iter()
                            .filter(|row| row.finished || row.withdrawn || row.eliminated)
                            .count()
                    };
                    (played, l.closed)
                })
                .unwrap_or((0, false));
            divisions.push(SecretaryDivision {
                compatible_group_ids: compatible_groups.get(&id).cloned().unwrap_or_default(),
                code: division.code.clone(),
                can_register: division.mode == Mode::Individual,
                third_place_match: division.third_place_match,
                late_entries: vec![],
                entrants: group_entrants(&division, &names),
                id,
                name,
                athlete_count: ids.len(),
                bout_count: 0,
                mat,
                order,
                discipline: SecretaryDiscipline::Scored,
                matches: vec![],
                has_bracket: false,
                last_swap: None,
                reporting: division.reporting == Reporting::Reporting,
                black_belt,
                performance_count: ids.len(),
                scored_played,
                scored_closed,
                format_lock: None,
                bout_format: SecretaryBoutFormat::of(&division),
                tul_timing: None,
                sparring_seconds: None,
                live_timing: None,
            });
            drawn.push((division, None, list));
            continue;
        }
        let bracket = if draw {
            let mut drawn = if settings.separation == SeparationLevel::Hierarchy {
                let by_entry = division
                    .entrants
                    .iter()
                    .filter_map(|entrant| {
                        affiliations
                            .get(&entrant.participant)
                            .map(|&affiliation| (entrant.id, affiliation))
                    })
                    .collect();
                draw_division_with_affiliations(
                    &division,
                    &entrants,
                    settings.draw_mode,
                    category.0 as u64,
                    None,
                    &by_entry,
                )
            } else {
                draw_division(
                    &division,
                    &entrants,
                    settings.draw_mode,
                    category.0 as u64,
                    None,
                )
            }
            .map_err(report_failure)?;
            let draw_numbers: BTreeMap<_, _> = drawn.numbers.into_iter().collect();
            for entrant in &mut division.entrants {
                entrant.draw_number = draw_numbers.get(&entrant.id).copied();
            }
            let allowed: Vec<_> = input
                .bracket_edits
                .iter()
                .filter_map(|edit| match edit {
                    BracketEdit::Add { group, participant } if *group == id => Some(*participant),
                    _ => None,
                })
                .filter(|&participant| {
                    crate::secretary_groups::eligible_for_division(
                        &eligibility,
                        &division,
                        participant,
                    )
                })
                .collect();
            crate::secretary_groups::apply_bracket(
                &mut division,
                &mut drawn.bracket,
                &input.bracket_edits,
                &allowed,
                &mut next_entry,
                false,
            )?;
            Some(drawn.bracket)
        } else {
            if input.bracket_edits.iter().any(|edit| edit.group() == id) {
                return Err("Сначала проведите жеребьёвку в новой копии турнира.".into());
            }
            None
        };
        let athlete_count = division.entrants.len();
        let matches = bracket
            .as_ref()
            .map_or_else(Vec::new, |bracket| match_lines(&division, bracket, &names));
        divisions.push(SecretaryDivision {
            compatible_group_ids: compatible_groups.get(&id).cloned().unwrap_or_default(),
            code: division.code.clone(),
            can_register: division.mode == Mode::Individual,
            third_place_match: division.third_place_match,
            late_entries: vec![],
            entrants: group_entrants(&division, &names),
            id,
            name,
            athlete_count,
            bout_count: athlete_count.saturating_sub(1)
                + usize::from(bracket.as_ref().is_some_and(|b| b.third_place.is_some())),
            mat,
            order,
            discipline: if division.discipline == Discipline::Tul {
                SecretaryDiscipline::Tul
            } else {
                SecretaryDiscipline::Sparring
            },
            matches,
            has_bracket: bracket.is_some(),
            last_swap: None,
            reporting: division.reporting == Reporting::Reporting,
            black_belt,
            performance_count: 0,
            scored_played: 0,
            scored_closed: false,
            format_lock: None,
            bout_format: SecretaryBoutFormat::of(&division),
            tul_timing: tul_timing::project(&division, bracket.as_ref(), &entries, &teams),
            sparring_seconds: staged_sparring_seconds(&division, bracket.as_ref()),
            live_timing: None,
        });
        drawn.push((division, bracket, None));
    }
    for displayed in &mut divisions {
        let (division, bracket, _) = drawn
            .iter()
            .find(|(d, _, _)| crate::secretary_groups::key(d) == displayed.id)
            .ok_or(FAILED)?;
        displayed.late_entries = late_entries(division, &drawn, &eligibility, &input, &names);
        if let Some(bracket) = bracket {
            displayed.last_swap = last_swap_info(displayed, bracket, &input.bracket_edits, false);
        }
    }
    let mut seen = BTreeSet::new();
    for (division, _, _) in &drawn {
        for entry in &division.entrants {
            if !seen.insert((division.mode, division.discipline, entry.participant)) {
                return Err("secretary.errors.groupEdit".into());
            }
        }
    }
    if input.bracket_edits.iter().any(|edit| {
        !drawn
            .iter()
            .any(|(d, _, _)| crate::secretary_groups::key(d) == edit.group())
    }) {
        return Err("secretary.errors.groupEdit".into());
    }
    let pair_warnings = input
        .pair_quota
        .map(|rule| {
            regional_pair_warnings(&teams, drawn.iter().map(|(division, _, _)| division), rule)
        })
        .unwrap_or_default();
    let preview = SecretaryPreview {
        paired_mats: false,
        weight_warnings: signup_weight_warnings(
            &input,
            &entries,
            &settings,
            &scheme,
            signup_start,
            regular_entry_count,
        ),
        auto_placed,
        grouping_warnings: {
            grouping_warnings.extend(
                drawn
                    .iter()
                    .filter(|(division, _, _)| division.entrants.len() == 1)
                    .map(|(division, _, _)| SecretaryGroupingWarning {
                        kind: "singleEntrant".into(),
                        names: division
                            .entrants
                            .iter()
                            .map(|entry| {
                                names
                                    .get(&entry.participant)
                                    .copied()
                                    .unwrap_or("—")
                                    .to_owned()
                            })
                            .collect(),
                        category: Some(champ_mat::category_label(division, champ_mat::Lang::Ru)),
                    }),
            );
            grouping_warnings
        },
        pair_warnings,
        unassigned,
        team_warnings: if input.regional_team_quota {
            regional_team_warnings(&teams)
        } else {
            vec![]
        },
        athlete_count: entries.len(),
        club_count: delegations.len(),
        division_count: divisions.len(),
        bout_count: divisions.iter().map(|division| division.bout_count).sum(),
        divisions,
        athletes,
    };
    Ok(Draft {
        settings,
        scheme,
        delegations,
        entries,
        ldj_files,
        teams,
        drawn,
        preview,
    })
}

/// Type compatibility shared by core merge/move; concrete participant conflicts remain
/// authoritative in those commands, since a target may accept only some selected entrants.
fn compatible_group_ids(source: &Division, divisions: &[Division]) -> Vec<String> {
    divisions
        .iter()
        .filter(|target| {
            target.id != source.id
                && target.mode == source.mode
                && crate::secretary_groups::compatible_override_discipline(
                    target.discipline,
                    source.discipline,
                )
        })
        .map(crate::secretary_groups::key)
        .collect()
}

fn validate_plan(input: &SecretaryInput) -> Result<(), String> {
    validate_plan_with_retained_codes(input, &BTreeMap::new())
}

fn validate_plan_with_retained_codes(
    input: &SecretaryInput,
    retained: &BTreeMap<String, (u8, String)>,
) -> Result<(), String> {
    let mut codes = BTreeSet::new();
    for (id, code) in &input.category_codes {
        if code.is_empty() {
            continue;
        }
        let bytes = code.as_bytes();
        let mat = input.mat_by_division.get(id).copied().unwrap_or(1);
        let unchanged = retained
            .get(id)
            .is_some_and(|(saved_mat, saved_code)| *saved_mat == mat && saved_code == code);
        if bytes.len() != 5
            || !bytes.iter().all(u8::is_ascii_digit)
            || bytes[0] == b'0'
            || &code[1..3] == "00"
            || &code[3..5] == "00"
            || (!unchanged && code[1..3].parse::<u8>().ok() != Some(mat))
        {
            return Err("secretary.errors.invalidCategoryCode".into());
        }
        if !codes.insert(code) {
            return Err("secretary.errors.duplicateCategoryCode".into());
        }
    }
    if input.mat_by_division.values().any(|&mat| mat > MAX_MATS) {
        return Err("secretary.errors.invalidMat".into());
    }
    if let Some(plan) = &input.day_plan {
        let minutes = |value: &str| {
            let (hour, minute) = value.split_once(':')?;
            let (hour, minute) = (hour.parse::<u16>().ok()?, minute.parse::<u16>().ok()?);
            (hour < 24 && minute < 60).then_some(hour * 60 + minute)
        };
        let duration = minutes(&plan.start)
            .zip(minutes(&plan.end))
            .and_then(|(start, end)| end.checked_sub(start));
        let invalid_break = plan.break_start.as_deref().is_some_and(|at| {
            let Some(at) = minutes(at) else {
                return true;
            };
            plan.break_minutes > 0
                && (at
                    < minutes(&plan.start)
                        .unwrap_or_default()
                        .saturating_add(plan.opening_minutes)
                    || at.saturating_add(plan.break_minutes)
                        > minutes(&plan.end).unwrap_or_default())
        });
        if duration.is_none_or(|duration| {
            duration == 0 || plan.opening_minutes.saturating_add(plan.break_minutes) > duration
        }) || invalid_break
            || plan.minutes_per_bout == 0
            || plan.minutes_per_tul == 0
            || plan
                .tul_overhead_seconds
                .is_some_and(|seconds| seconds > 3600)
        {
            return Err("secretary.errors.invalidPlan".into());
        }
    }
    Ok(())
}

fn parse_signups(
    signups: &str,
    event_year: i32,
) -> Result<(Vec<Delegation>, Vec<AthleteEntry>), String> {
    let mut club_ids = BTreeMap::new();
    let mut delegations = Vec::new();
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for (index, row) in signups.trim_start_matches('\u{feff}').lines().enumerate() {
        if row.trim().is_empty() {
            continue;
        }
        let fields: Vec<_> = row.split('\t').map(str::trim).collect();
        if entries.is_empty()
            && matches!(
                fields.as_slice(),
                ["Имя", "Клуб", "Год рождения", "Пол", "Вес, кг"]
                    | ["Name", "Club", "Birth year", "Sex", "Weight, kg"]
            )
        {
            continue;
        }
        let row_error = |key| format!("secretary.errors.{key}:{}", index + 1);
        let [name, club, year, sex, weight] = fields.as_slice() else {
            return Err(row_error("rowColumns"));
        };
        if name.is_empty()
            || club.is_empty()
            || name.chars().count() > 160
            || club.chars().count() > 160
        {
            return Err(row_error("rowRequired"));
        }
        if entries.len() >= MAX_SIGNUPS {
            return Err(format!(
                "secretary.errors.tooManySignups:{}:{MAX_SIGNUPS}",
                entries.len() + 1
            ));
        }
        let year: i32 = year.parse().map_err(|_| row_error("rowYear"))?;
        if !(event_year - 120..=event_year).contains(&year) {
            return Err(row_error("rowYear"));
        }
        let sex = match sex.to_lowercase().as_str() {
            "м" | "m" => Sex::Male,
            "ж" | "f" => Sex::Female,
            _ => return Err(row_error("rowSex")),
        };
        let measured = parse_weight(weight).ok_or_else(|| row_error("rowWeight"))?;
        let full_name = tidy_name(name);
        if !seen.insert((MatchKey::of(&full_name), year, sex)) {
            return Err(row_error("duplicateEntry"));
        }
        let delegation_id = *club_ids.entry(MatchKey::of(club)).or_insert_with(|| {
            let id = DelegationId(delegations.len() as i64 + 1);
            delegations.push(Delegation {
                id,
                name: (*club).to_owned(),
                affiliation: Affiliation {
                    club: (*club).to_owned(),
                    ..Affiliation::default()
                },
            });
            id
        });
        entries.push(AthleteEntry {
            id: EntryId(entries.len() as i64 + 1),
            delegation_id,
            full_name,
            sex,
            birth_date: Date::new(year, 1, 1),
            sport_rank: None,
            tech_qual: Qualification::gup(4),
            tul_qual: None,
            weight: Some(measured),
            weight_text: (*weight).to_owned(),
            affiliation: Affiliation {
                club: (*club).to_owned(),
                ..Affiliation::default()
            },
            is_judge: false,
            document: None,
            source_file: None,
            disciplines: BTreeSet::from([SPARRING]),
        });
    }
    Ok((delegations, entries))
}

fn import_workbooks(
    signups: &[SignupRow],
    files: &[champ_core::LdjFile],
    defaults: &BTreeSet<Discipline>,
    delegations: &mut Vec<Delegation>,
    entries: &mut Vec<AthleteEntry>,
    legacy_rows: bool,
) -> Result<(), String> {
    let add_delegation =
        |delegations: &mut Vec<Delegation>, label: &str, affiliation: Affiliation| {
            if let Some(item) = delegations.iter().find(|item| item.name == label) {
                return item.id;
            }
            let id = DelegationId(delegations.len() as i64 + 1);
            delegations.push(Delegation {
                id,
                name: label.to_owned(),
                affiliation,
            });
            id
        };
    let mut ids: BTreeSet<_> = entries.iter().map(|entry| entry.id.0).collect();
    let mut next_id = ids.last().copied().unwrap_or(0) + 1;
    for row in signups {
        let error = |key| format!("secretary.errors.{key}:{}", row.row_no);
        let full_name = tidy_name(&row.full_name);
        if full_name.is_empty() {
            return Err(error("rowRequired"));
        }
        let date = champ_core::parse_ldj_date(&row.birth_date)
            .or_else(|| {
                let (year, rest) = row.birth_date.split_once('-')?;
                let (month, day) = rest.split_once('-')?;
                Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
            })
            .ok_or_else(|| error("rowYear"))?;
        let sex = match row.sex.trim().to_lowercase().as_str() {
            "м" | "m" | "мужской" => Sex::Male,
            "ж" | "f" | "женский" => Sex::Female,
            _ => return Err(error("rowSex")),
        };
        let qual = parse_qualification(&row.tech_qual).ok_or_else(|| error("rowQual"))?;
        let tul_qual = if row.tul_qual.trim().is_empty() {
            None
        } else {
            Some(parse_qualification(&row.tul_qual).ok_or_else(|| error("rowQual"))?)
        };
        let programmes = if row.disciplines.trim().is_empty()
            && (row.programmes_specified || !row.legacy_team_flags.is_empty())
        {
            BTreeSet::new()
        } else if row.disciplines.trim().is_empty() {
            defaults.clone()
        } else {
            row.disciplines
                .split(',')
                .map(|name| discipline_named(name.trim()).ok_or_else(|| error("rowDiscipline")))
                .collect::<Result<BTreeSet<_>, _>>()?
        };
        let weight = if row.weight.trim().is_empty()
            && (legacy_rows
                || crate::secretary_excel::valid_weight_category(&row.weight_category)
                || !programmes
                    .iter()
                    .any(|discipline| matches!(discipline, Discipline::Sparring(_))))
        {
            None
        } else {
            Some(parse_weight(row.weight.trim()).ok_or_else(|| error("rowWeight"))?)
        };
        let affiliation = Affiliation {
            federation: row.federation.clone(),
            district: row.district.clone(),
            region: row.region.clone(),
            department: row.department.clone(),
            club: row.club.clone(),
            city: row.city.clone(),
            coach: row.coach.clone(),
        };
        let label = if row.club.is_empty() {
            &row.region
        } else {
            &row.club
        };
        let delegation_id = add_delegation(delegations, label, affiliation.clone());
        let id = if legacy_rows {
            let id = i64::from(row.row_no);
            if id == 0 || !ids.insert(id) {
                return Err(format!(
                    "Номер заявки ТВД {} должен быть уникальным и ненулевым.",
                    row.row_no
                ));
            }
            id
        } else {
            let id = next_id;
            next_id += 1;
            id
        };
        entries.push(AthleteEntry {
            id: EntryId(id),
            delegation_id,
            full_name,
            sex,
            birth_date: Some(date),
            sport_rank: Some(row.sport_qual.clone()).filter(|text| !text.is_empty()),
            tech_qual: Some(qual),
            tul_qual,
            weight,
            weight_text: if row.weight.is_empty() {
                row.weight_category.clone()
            } else {
                row.weight.clone()
            },
            affiliation,
            is_judge: false,
            document: None,
            source_file: None,
            disciplines: programmes,
        });
    }
    let file_delegations = files
        .iter()
        .map(|file| {
            let id = add_delegation(
                delegations,
                &file.region,
                Affiliation {
                    region: file.region.clone(),
                    district: crate::secretary_excel::district_for_region(&file.region).to_owned(),
                    ..Affiliation::default()
                },
            );
            (file.region.clone(), id)
        })
        .collect();
    if legacy_rows {
        next_id = ids.last().copied().unwrap_or(0) + 1;
    }
    let (imported, issues) = champ_core::ldj_to_entries(files, next_id, &file_delegations);
    if let Some(issue) = issues.first() {
        return Err(issue.row.map_or_else(
            || "secretary.errors.invalidLdj".to_owned(),
            |row| format!("secretary.errors.invalidLdj:{row}"),
        ));
    }
    let normalize_document = |doc: Option<&champ_core::AthleteDocument>| match doc {
        Some(champ_core::AthleteDocument::Numbered(number)) => number
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_uppercase(),
        _ => String::new(),
    };
    let identity =
        |entry: &AthleteEntry| (MatchKey::of(&entry.full_name), entry.birth_date, entry.sex);
    let mut identities = BTreeMap::new();
    let mut document_owners: BTreeMap<(String, Option<Date>), MatchKey> = BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if identities.insert(identity(entry), index).is_some() {
            return Err("secretary.errors.duplicateAthlete".into());
        }
        let doc = normalize_document(entry.document.as_ref());
        if !doc.is_empty() {
            let doc_key = (doc, entry.birth_date);
            let name_key = MatchKey::of(&entry.full_name);
            if let Some(existing) = document_owners.get(&doc_key) {
                if *existing != name_key {
                    return Err("secretary.errors.duplicateDocument".into());
                }
            } else {
                document_owners.insert(doc_key, name_key);
            }
        }
    }
    let mut ldj_identities = BTreeSet::new();
    for mut record in imported {
        if record.affiliation.district.is_empty() && !record.affiliation.region.is_empty() {
            record.affiliation.district =
                crate::secretary_excel::district_for_region(&record.affiliation.region).to_owned();
        }
        let key = identity(&record);
        if !ldj_identities.insert(key.clone()) {
            return Err("secretary.errors.duplicateAthlete".into());
        }
        let doc = normalize_document(record.document.as_ref());
        if !doc.is_empty() {
            let doc_key = (doc, record.birth_date);
            let name_key = MatchKey::of(&record.full_name);
            if let Some(existing) = document_owners.get(&doc_key) {
                if *existing != name_key {
                    return Err("secretary.errors.duplicateDocument".into());
                }
            } else {
                document_owners.insert(doc_key, name_key);
            }
        }
        if let Some(&index) = identities.get(&key) {
            let athlete = &mut entries[index];
            if matches!((athlete.tech_qual, record.tech_qual), (Some(left), Some(right)) if left != right)
                || matches!((athlete.weight, record.weight), (Some(left), Some(right)) if left != right)
            {
                return Err("secretary.errors.conflictingAthlete".into());
            }
            athlete.document = record.document;
            athlete.source_file = record.source_file;
            athlete.disciplines.extend(record.disciplines);
            athlete.tech_qual = athlete.tech_qual.or(record.tech_qual);
            if athlete.weight.is_none() {
                athlete.weight = record.weight;
                athlete.weight_text = record.weight_text;
            }
            for (destination, source) in [
                (&mut athlete.affiliation.region, record.affiliation.region),
                (
                    &mut athlete.affiliation.district,
                    record.affiliation.district,
                ),
                (
                    &mut athlete.affiliation.department,
                    record.affiliation.department,
                ),
                (&mut athlete.affiliation.club, record.affiliation.club),
                (&mut athlete.affiliation.coach, record.affiliation.coach),
            ] {
                if destination.is_empty() {
                    *destination = source;
                }
            }
        } else {
            let id = entries.iter().map(|e| e.id.0).max().unwrap_or(0) + 1;
            record.id = EntryId(id);
            entries.push(record);
        }
    }
    Ok(())
}

fn stored_weight_warnings(
    input: &SecretaryInput,
    entries: &[AthleteEntry],
    settings: &TournamentSettings,
    scheme: &CategoryScheme,
) -> Result<Vec<SecretaryWeightWarning>, String> {
    if input.signup_rows.is_empty()
        && input.late_signup_rows.is_empty()
        && input.entry_form_overrides.is_empty()
    {
        return Ok(Vec::new());
    }
    let (_, plain) = parse_signups(&input.signups, settings.start_date.year)?;
    Ok(signup_weight_warnings(
        input,
        entries,
        settings,
        scheme,
        plain.len(),
        entries.len().saturating_sub(input.late_signup_rows.len()),
    ))
}

fn signup_weight_warnings(
    input: &SecretaryInput,
    entries: &[AthleteEntry],
    settings: &TournamentSettings,
    scheme: &CategoryScheme,
    signup_start: usize,
    late_start: usize,
) -> Vec<SecretaryWeightWarning> {
    entries
        .iter()
        .filter_map(|entry| {
            if input
                .mandate_by_athlete
                .get(&entry.id.0)
                .is_some_and(|row| !row.admitted)
            {
                return None;
            }
            let index = usize::try_from(entry.id.0.checked_sub(1)?).ok()?;
            let row = input.entry_form_overrides.get(&entry.id.0).or_else(|| {
                if index >= late_start {
                    input.late_signup_rows.get(index - late_start)
                } else {
                    input.signup_rows.get(index.checked_sub(signup_start)?)
                }
            })?;
            weight_warning(row, entry, settings, scheme)
        })
        .collect()
}

fn weight_warning(
    row: &SignupRow,
    entry: &AthleteEntry,
    settings: &TournamentSettings,
    scheme: &CategoryScheme,
) -> Option<SecretaryWeightWarning> {
    let weight = entry.weight?;
    if !entry
        .disciplines
        .iter()
        .any(|discipline| matches!(discipline, Discipline::Sparring(_)))
        || !crate::secretary_excel::valid_weight_category(&row.weight_category)
    {
        return None;
    }
    let category = row.weight_category.to_lowercase();
    let (prefix, limit) = category.split_once(' ')?;
    let (limit, _) = limit.split_once(' ')?;
    let limit = Weight::kg(limit.parse().ok()?);
    let past_declared_limit = match prefix {
        "до" => weight > limit,
        "свыше" => weight <= limit,
        _ => false,
    };
    let age = entry
        .birth_date
        .and_then(|birth| champ_core::age_on(settings.age_rule, birth, settings.age_reference()));
    let mut declared_classes = scheme
        .age_groups
        .iter()
        .filter(|group| {
            group.mode == Mode::Individual
                && group.sex == entry.sex
                && age.is_some_and(|age| group.age.contains(age))
        })
        .flat_map(|group| &group.categories)
        .filter(|category| {
            matches!(category.discipline, Discipline::Sparring(_))
                && entry.disciplines.contains(&category.discipline)
                && category.runs_in(settings)
                && entry
                    .qual_for(category.discipline)
                    .is_some_and(|qual| category.qual.contains(qual))
        })
        .filter_map(|category| category.weight)
        .filter(|class| match prefix {
            "до" => class.upto == Some(limit),
            "свыше" => class.upto.is_none() && class.over == Some(limit),
            _ => false,
        })
        .peekable();
    let below_class =
        declared_classes.peek().is_some() && !declared_classes.any(|class| class.contains(weight));
    let mismatch = past_declared_limit || below_class;
    mismatch.then(|| SecretaryWeightWarning {
        full_name: entry.full_name.clone(),
        declared_category: row.weight_category.clone(),
        measured_kg: f64::from(weight.as_grams()) / 1000.0,
    })
}

fn parse_weight(text: &str) -> Option<Weight> {
    let (whole, fraction) = text.split_once([',', '.']).unwrap_or((text, "0"));
    if whole.is_empty()
        || !(1..=3).contains(&fraction.len())
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|digit| digit.is_ascii_digit())
    {
        return None;
    }
    let kg = whole.parse::<u32>().ok()?;
    let grams = kg
        .checked_mul(1000)?
        .checked_add(fraction.parse::<u32>().ok()? * 10_u32.pow(3 - fraction.len() as u32))?;
    (1..=300_000).contains(&grams).then(|| Weight::grams(grams))
}

fn parse_qualification(text: &str) -> Option<Qualification> {
    let text = text.to_lowercase().replace("гып", "гуп");
    let text = text
        .split_once(' ')
        .map(|(number, suffix)| {
            let roman = ["i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x"]
                .iter()
                .position(|roman| *roman == number);
            roman.map_or_else(|| text.clone(), |index| format!("{} {suffix}", index + 1))
        })
        .unwrap_or(text);
    champ_core::parse_tech_qual(&text)
}

fn register_teams(
    registrations: &[SecretaryTeam],
    entries: &[AthleteEntry],
    date: Date,
    mandate: &BTreeMap<i64, MandateRow>,
    world_cup: bool,
    age_rule: champ_core::AgeRule,
) -> Result<Vec<champ_core::Team>, String> {
    let invalid = "secretary.errors.invalidTeam";
    let by_id: BTreeMap<_, _> = entries.iter().map(|entry| (entry.id.0, entry)).collect();
    let mut registered = BTreeSet::new();
    let mut teams = Vec::new();
    for (index, registration) in registrations.iter().enumerate() {
        let (mode, discipline, expected) = match registration.discipline {
            TeamDiscipline::Sparring => (Mode::Team, SPARRING, (if world_cup { 3 } else { 5 })..=6),
            TeamDiscipline::Tul => (Mode::Team, Discipline::Tul, 5..=6),
            TeamDiscipline::Traditional => (Mode::Pair, Discipline::Traditional, 2..=2),
        };
        let name = tidy_name(&registration.name);
        if name.is_empty()
            || name.chars().count() > 160
            || !expected.contains(&registration.member_ids.len())
        {
            return Err(invalid.into());
        }
        let mut athletes = Vec::with_capacity(registration.member_ids.len());
        for id in &registration.member_ids {
            let athlete = *by_id.get(id).ok_or(invalid)?;
            if !registered.insert((discipline, *id)) {
                return Err(invalid.into());
            }
            athletes.push(athlete);
        }
        if athletes
            .iter()
            .any(|athlete| mandate.get(&athlete.id.0).is_some_and(|row| !row.admitted))
        {
            continue;
        }
        let captain = athletes[0];
        if mode == Mode::Team && athletes.iter().any(|athlete| athlete.sex != captain.sex) {
            return Err(invalid.into());
        }
        let ages: Vec<_> = athletes
            .iter()
            .map(|athlete| {
                athlete
                    .birth_date
                    .and_then(|born| champ_core::age_on(age_rule, born, date))
                    .ok_or(invalid)
            })
            .collect::<Result<_, _>>()?;
        let qualifications: Vec<_> = athletes
            .iter()
            .map(|athlete| athlete.qual_for(discipline).ok_or(invalid))
            .collect::<Result<_, _>>()?;
        let members = athletes
            .into_iter()
            .enumerate()
            .map(|(position, athlete)| champ_core::TeamMember {
                entry_id: athlete.id,
                is_captain: position == 0,
                is_reserve: position == 5,
            })
            .collect();
        teams.push(champ_core::Team {
            id: champ_core::TeamId(index as i64 + 1),
            delegation_id: captain.delegation_id,
            mode,
            name,
            sex: if mode == Mode::Pair {
                None
            } else {
                Some(captain.sex)
            },
            age: Some(AgeRange {
                from: *ages.iter().min().ok_or(invalid)?,
                to: ages.iter().max().copied(),
            }),
            qual: Some(QualRange {
                from: qualifications.iter().min().copied(),
                to: qualifications.iter().max().copied(),
            }),
            disciplines: BTreeSet::from([discipline]),
            members,
            affiliation: captain.affiliation.clone(),
        });
    }
    Ok(teams)
}

// ДР24 §3.1: warn about the regional limit; admission remains the secretary's decision.
fn regional_team_warnings(teams: &[champ_core::Team]) -> Vec<TeamWarning> {
    let mut counts = BTreeMap::new();
    for team in teams.iter().filter(|team| team.mode == Mode::Team) {
        for discipline in &team.disciplines {
            let name = if *discipline == Discipline::Tul {
                "tul"
            } else {
                "sparring"
            };
            *counts
                .entry((tidy_name(&team.affiliation.region).to_lowercase(), name))
                .or_insert(0usize) += 1;
        }
    }
    counts
        .into_iter()
        .filter(|((region, _), count)| region.is_empty() || *count > 1)
        .map(|((region, discipline), count)| TeamWarning {
            region: teams
                .iter()
                .find(|team| tidy_name(&team.affiliation.region).to_lowercase() == region)
                .map_or(region, |team| tidy_name(&team.affiliation.region)),
            discipline: discipline.into(),
            count,
        })
        .collect()
}

fn regional_pair_warnings<'a>(
    teams: &[champ_core::Team],
    divisions: impl Iterator<Item = &'a Division>,
    rule: PairQuota,
) -> Vec<PairWarning> {
    let by_id: BTreeMap<_, _> = teams.iter().map(|team| (team.id, team)).collect();
    let mut counts = BTreeMap::new();
    for division in divisions.filter(|division| division.mode == Mode::Pair) {
        let Some(age) = division.age else {
            continue;
        };
        for entrant in &division.entrants {
            let Participant::Team(id) = entrant.participant else {
                continue;
            };
            let Some(team) = by_id.get(&id) else {
                continue;
            };
            let region = tidy_name(&team.affiliation.region);
            let (display, ids) = counts
                .entry((age, MatchKey::of(&region)))
                .or_insert_with(|| (region, BTreeSet::new()));
            let _ = display;
            ids.insert(id);
        }
    }
    counts
        .into_iter()
        .filter_map(|((age, _), (region, ids))| {
            let limit = match rule {
                PairQuota::One => 1,
                PairQuota::Two => 2,
                PairQuota::RussianCup => {
                    if age.from >= 18 {
                        1
                    } else {
                        2
                    }
                }
            };
            (region.is_empty() || ids.len() > limit).then(|| PairWarning {
                region,
                category: age.to.map_or_else(
                    || format!("{}+", age.from),
                    |to| format!("{}–{to}", age.from),
                ),
                count: ids.len(),
                limit,
            })
        })
        .collect()
}

fn demo_scheme(entries: &[AthleteEntry]) -> CategoryScheme {
    let mut category_id = 0;
    let tables = weight_table_templates();
    let scored_disciplines: BTreeSet<_> = entries
        .iter()
        .flat_map(|entry| entry.disciplines.iter().copied())
        .filter(|discipline| discipline.is_scored())
        .collect();
    let mut age_groups: Vec<_> = tables
        .iter()
        .filter(|table| table.variant == SparringVariant::Standard)
        .enumerate()
        .map(|(index, table)| {
            let (from, to) = match table.group {
                WeightAgeGroup::Cadets => (12, Some(14)),
                WeightAgeGroup::Juniors => (15, Some(17)),
                WeightAgeGroup::Adults => (18, Some(35)),
                WeightAgeGroup::Seniors => (36, Some(45)),
                WeightAgeGroup::Veterans => (46, None),
            };
            let sex_name = if table.sex == Sex::Male { "М" } else { "Ж" };
            let name = to.map_or_else(
                || format!("{sex_name} · {from}+"),
                |to| format!("{sex_name} · {from}–{to}"),
            );
            let mut categories: Vec<_> = table
                .classes()
                .into_iter()
                .enumerate()
                .map(|(seq, weight)| {
                    category_id += 1;
                    let mut category = Category::new(
                        CategoryId(category_id),
                        SPARRING,
                        QualRange {
                            from: None,
                            to: None,
                        },
                        Some(weight),
                        seq as u32,
                    );
                    category.reporting = Reporting::NonReporting;
                    category
                })
                .collect();
            categories.push(Category::new(
                CategoryId(1_000 + index as i64),
                Discipline::Tul,
                QualRange {
                    from: None,
                    to: None,
                },
                None,
                categories.len() as u32,
            ));
            for (variant_position, extra) in tables
                .iter()
                .filter(|item| {
                    item.variant != SparringVariant::Standard
                        && item.sex == table.sex
                        && item.group == table.group
                })
                .enumerate()
            {
                for (weight_position, weight) in extra.classes().into_iter().enumerate() {
                    let id = 2_000 + (index * 100 + variant_position * 25 + weight_position) as i64;
                    let mut category = Category::new(
                        CategoryId(id),
                        Discipline::Sparring(extra.variant),
                        QualRange {
                            from: None,
                            to: None,
                        },
                        Some(weight),
                        categories.len() as u32,
                    );
                    category.reporting = Reporting::NonReporting;
                    categories.push(category);
                }
            }
            let senior_grade_start = Qualification::dan(1);
            let black_belts: Vec<_> = categories
                .iter_mut()
                .map(|category| {
                    let mut black = category.clone();
                    black.id = CategoryId(10_000 + category.id.0);
                    black.qual.from = senior_grade_start;
                    category.qual.to = Qualification::gup(1);
                    black
                })
                .collect();
            for mut category in black_belts {
                category.seq = categories.len() as u32;
                categories.push(category);
            }
            for (position, discipline) in [
                Discipline::Breaking,
                Discipline::PowerMeter,
                Discipline::ChildPower,
                Discipline::SpecialTechnique,
            ]
            .into_iter()
            .enumerate()
            .filter(|(_, discipline)| scored_disciplines.contains(discipline))
            {
                for (grade, qual) in [
                    QualRange {
                        from: None,
                        to: Qualification::gup(1),
                    },
                    QualRange {
                        from: Qualification::dan(1),
                        to: None,
                    },
                ]
                .into_iter()
                .enumerate()
                {
                    let id = 30_000 + (index * 20 + position * 2 + grade) as i64;
                    let mut category = Category::new(
                        CategoryId(id),
                        discipline,
                        qual,
                        None,
                        categories.len() as u32,
                    );
                    category.reporting = Reporting::NonReporting;
                    category.power_event = Some(discipline.is_power());
                    categories.push(category);
                }
            }
            AgeGroup {
                id: AgeGroupId(index as i64 + 1),
                mode: Mode::Individual,
                name,
                sex: table.sex,
                age: AgeRange { from, to },
                round_rules: None,
                seq: index as u32,
                categories,
            }
        })
        .collect();
    let team_groups: Vec<_> = age_groups
        .iter()
        .enumerate()
        .flat_map(|(index, group)| {
            [
                (Mode::Team, vec![SPARRING, Discipline::Tul]),
                (Mode::Pair, vec![Discipline::Traditional]),
            ]
            .into_iter()
            .enumerate()
            .filter(move |(_, (mode, _))| *mode == Mode::Team || group.sex == Sex::Male)
            .map(move |(offset, (mode, disciplines))| {
                let id = 100 + index as i64 * 2 + offset as i64;
                let categories = disciplines
                    .into_iter()
                    .flat_map(|discipline| {
                        (if mode == Mode::Pair {
                            vec![QualRange {
                                from: None,
                                to: None,
                            }]
                        } else {
                            vec![
                                QualRange {
                                    from: None,
                                    to: Qualification::gup(1),
                                },
                                QualRange {
                                    from: Qualification::dan(1),
                                    to: None,
                                },
                            ]
                        })
                        .into_iter()
                        .map(move |qual| (discipline, qual))
                    })
                    .enumerate()
                    .map(|(seq, (discipline, qual))| {
                        let mut category = Category::new(
                            CategoryId(40_000 + id * 10 + seq as i64),
                            discipline,
                            qual,
                            None,
                            seq as u32,
                        );
                        category.reporting = Reporting::NonReporting;
                        category
                    })
                    .collect();
                AgeGroup {
                    id: AgeGroupId(id),
                    mode,
                    name: if mode == Mode::Pair {
                        format!(
                            "Пары {}–{} лет",
                            group.age.from,
                            group.age.to.map_or("∞".into(), |to| to.to_string())
                        )
                    } else {
                        group.name.clone()
                    },
                    sex: group.sex,
                    age: group.age,
                    round_rules: None,
                    seq: id as u32,
                    categories,
                }
            })
        })
        .collect();
    age_groups.extend(team_groups);
    CategoryScheme {
        id: SchemeId(1),
        name: "Спарринг и туль".into(),
        age_groups,
    }
}

fn report_failure(error: impl std::fmt::Display) -> String {
    tracing::error!(%error, "secretary demonstration preparation failed");
    FAILED.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_quota_is_per_age_group_and_russian_cup_keeps_two_junior_pairs() {
        let rows = (0..8)
            .map(|i| {
                format!(
                    "Person {i}\tClub\t{}\tM\t60",
                    if i < 4 { 2000 } else { 2010 }
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut data = input(&rows);
        data.teams = (0..4)
            .map(|i| SecretaryTeam {
                name: format!("Pair {i}"),
                member_ids: vec![2 * i + 1, 2 * i + 2],
                discipline: TeamDiscipline::Traditional,
            })
            .collect();
        let mut prepared = draft(data).unwrap();
        for (index, team) in prepared.teams.iter_mut().enumerate() {
            team.affiliation.region = if index % 2 == 0 {
                "Москва"
            } else {
                "МОСКВА"
            }
            .into();
        }
        let warnings = regional_pair_warnings(
            &prepared.teams,
            prepared.drawn.iter().map(|(division, _, _)| division),
            PairQuota::RussianCup,
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].limit, 1);
        assert_eq!(warnings[0].count, 2);
        assert_eq!(warnings[0].category, "18–35");
        assert_eq!(
            regional_pair_warnings(
                &prepared.teams,
                prepared.drawn.iter().map(|(division, _, _)| division),
                PairQuota::One
            )
            .len(),
            2
        );
        assert!(regional_pair_warnings(
            &prepared.teams,
            prepared.drawn.iter().map(|(division, _, _)| division),
            PairQuota::Two
        )
        .is_empty());
    }

    #[test]
    fn dan_uses_meter_when_the_scheme_offers_it() {
        let mut data = input("");
        data.date = Date::new(2026, 12, 22);
        data.signup_rows = vec![SignupRow {
            row_no: 2,
            full_name: "Иван Учебный".into(),
            birth_date: "11.03.2010".into(),
            sex: "М".into(),
            tech_qual: "1 дан".into(),
            disciplines: "Силомер".into(),
            ..SignupRow::default()
        }];
        for (label, expected) in [
            ("Силомер", Discipline::PowerMeter),
            ("Разбивание досок", Discipline::Breaking),
        ] {
            data.category_rules =
                format!("Сила\tindividual\tM\t14\t17\t1 дан\t\t{label}\t\tstandard\t1\t2");
            let prepared = draft(data.clone()).unwrap();
            assert_eq!(prepared.entries[0].disciplines, BTreeSet::from([expected]));
        }
    }

    #[test]
    fn category_details_use_the_competition_age_rule() {
        let mut data = input("");
        data.date = Date::new(2026, 3, 10);
        data.signup_rows = vec![SignupRow {
            row_no: 2,
            full_name: "Иван Учебный".into(),
            birth_date: "11.03.2010".into(),
            sex: "М".into(),
            tech_qual: "4 гуп".into(),
            disciplines: "Туль".into(),
            ..SignupRow::default()
        }];
        for (rule, age) in [
            (champ_core::AgeRule::ByYear, 16),
            (champ_core::AgeRule::FullYearsOnDate, 15),
            (champ_core::AgeRule::ItfMinusOne, 15),
        ] {
            data.age_rule = rule;
            assert_eq!(preview(data.clone()).unwrap().athletes[0].age, Some(age));
        }
    }

    #[test]
    fn team_only_signup_does_not_gain_an_individual_programme() {
        let mut data = input("");
        data.signup_rows = vec![SignupRow {
            row_no: 2,
            full_name: "Иван Учебный".into(),
            birth_date: "01.01.2010".into(),
            sex: "М".into(),
            tech_qual: "I гып".into(),
            legacy_team_flags: vec!["Командный спарринг".into()],
            ..SignupRow::default()
        }];
        let prepared = draft(data.clone()).unwrap();
        assert!(prepared.entries[0].disciplines.is_empty());
        assert!(prepared.drawn.is_empty());
        assert_eq!(prepared.entries[0].tech_qual, Qualification::gup(1));
        data.signup_rows[0].legacy_team_flags.clear();
        data.signup_rows[0].programmes_specified = true;
        assert!(draft(data).unwrap().entries[0].disciplines.is_empty());
    }
    use champ_bout::{BoutSetup, Emulator, Ticks, UnixMillis, ROUND_PRESETS};
    use champ_mat::{BoardView, DeviceSlot, MatCommand, MatSession};

    const SIGNUPS: &str = "Имя\tКлуб\tГод рождения\tПол\tВес, кг\n\
        Леснов Егор\tСевер\t2010\tМ\t59,9\n\
        Кедров Степан\tВосход\t2009\tМ\t60\n\
        Сокольников Мирон\tСевер\t2010\tМ\t60,1\n\
        Журавлёв Илья\tВосход\t2009\tМ\t62,5";

    fn input(signups: &str) -> SecretaryInput {
        serde_json::from_value(serde_json::json!({ "name":"Учебный кубок", "signups":signups }))
            .unwrap()
    }

    #[test]
    fn live_pace_only_counts_current_results_and_last_timestamp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pace.champ");
        prepare(&path, input(SIGNUPS)).unwrap();
        let mut store = Store::open(&path).unwrap();
        let (division, bracket, _) = store
            .load_division(store.list_divisions().unwrap()[0])
            .unwrap();
        let mut played = bracket.unwrap();
        let unplayed = played.clone();
        let key = played.pending_bouts()[0];
        played
            .decide(
                key,
                champ_core::Side::Red,
                champ_core::WinMethod::ManualEntry,
            )
            .unwrap();
        let timing = || {
            serde_json::to_value(load_live_brackets(&path).unwrap().preview).unwrap()["divisions"]
                [0]["liveTiming"]["completedAt"]
                .clone()
        };
        let event = |position: i64, kind: &str| champ_store::OutboxItem {
            id: format!("sample-{position}"),
            at: UnixMillis(position * 60_000),
            division: division.id,
            bout: key,
            attempt_seq: 1,
            journal: String::new(),
            payload_json: serde_json::json!({"kind":kind}).to_string(),
        };
        assert_eq!(timing(), serde_json::json!([null]));
        store
            .save_bout_result(
                &division,
                &played,
                &[event(1, "attempt"), event(2, "decided")],
            )
            .unwrap();
        assert_eq!(timing(), serde_json::json!([120000]));
        store
            .save_bout_result(&division, &unplayed, &[event(3, "cancelled")])
            .unwrap();
        assert_eq!(timing(), serde_json::json!([null]));
        store
            .save_bout_result(&division, &played, &[event(4, "decided")])
            .unwrap();
        assert_eq!(timing(), serde_json::json!([240000]));

        // Administrative / protest decisions are treated as non-played (0).
        let admin = champ_store::OutboxItem {
            id: "sample-admin".into(),
            at: UnixMillis(300_000),
            division: division.id,
            bout: key,
            attempt_seq: 1,
            journal: String::new(),
            payload_json: serde_json::json!({
                "kind": "decided",
                "method": "ManualEntry"
            })
            .to_string(),
        };
        store
            .save_bout_result(&division, &played, &[admin])
            .unwrap();
        assert_eq!(timing(), serde_json::json!([0]));

        let protest = champ_store::OutboxItem {
            id: "sample-protest".into(),
            at: UnixMillis(360_000),
            division: division.id,
            bout: key,
            attempt_seq: 2,
            journal: String::new(),
            payload_json: serde_json::json!({
                "kind": "decided",
                "protest_id": 7
            })
            .to_string(),
        };
        store
            .save_bout_result(&division, &played, &[protest])
            .unwrap();
        assert_eq!(timing(), serde_json::json!([0]));
    }

    #[test]
    fn day_plan_validation_checks_opening_plus_break_and_break_start_format() {
        let mut plan_input = input(SIGNUPS);
        plan_input.day_plan = Some(DayPlan {
            start: "09:00".into(),
            end: "10:00".into(),
            opening_minutes: 40,
            break_minutes: 25,
            break_start: None,
            adjust_pace: None,
            minutes_per_bout: 5,
            minutes_per_tul: 4,
            tul_overhead_seconds: None,
        });
        assert_eq!(
            validate_plan(&plan_input).unwrap_err(),
            "secretary.errors.invalidPlan"
        );

        plan_input.day_plan = Some(DayPlan {
            start: "09:00".into(),
            end: "15:00".into(),
            opening_minutes: 15,
            break_minutes: 0,
            break_start: Some("invalid".into()),
            adjust_pace: None,
            minutes_per_bout: 5,
            minutes_per_tul: 4,
            tul_overhead_seconds: None,
        });
        assert_eq!(
            validate_plan(&plan_input).unwrap_err(),
            "secretary.errors.invalidPlan"
        );

        plan_input.day_plan = Some(DayPlan {
            start: "09:00".into(),
            end: "15:00".into(),
            opening_minutes: 15,
            break_minutes: 0,
            break_start: Some("12:00".into()),
            adjust_pace: None,
            minutes_per_bout: 5,
            minutes_per_tul: 4,
            tul_overhead_seconds: None,
        });
        assert!(validate_plan(&plan_input).is_ok());
    }

    #[test]
    fn power_meter_strikes_reopen_and_reject_invalid_counts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("power.champ");
        let mut data = input("");
        data.date = Date::new(2026, 12, 22);
        data.category_rules =
            "Сила\tindividual\tM\t14\t17\t1 дан\t\tСиломер\t\tstandard\t1\t2".into();
        data.signup_rows = (1..=2)
            .map(|row_no| SignupRow {
                row_no,
                full_name: format!("Учебный {row_no}"),
                birth_date: "11.03.2010".into(),
                sex: "М".into(),
                tech_qual: "1 дан".into(),
                disciplines: "Силомер".into(),
                ..SignupRow::default()
            })
            .collect();
        let preview = prepare(&path, data).unwrap();
        let group = &preview.divisions[0];
        let formats = |strikes| {
            BTreeMap::from([(
                group.id.clone(),
                SecretaryBoutFormat::PowerMeter { strikes },
            )])
        };
        assert_eq!(
            group.bout_format,
            Some(SecretaryBoutFormat::PowerMeter { strikes: 2 })
        );
        save_requested_formats(&path, formats(1)).unwrap();
        for invalid in [0, 3] {
            assert!(save_requested_formats(&path, formats(invalid)).is_err());
        }
        let doc = load_live_brackets(&path).unwrap();
        assert_eq!(doc.input.bout_formats, formats(1));
        let store = Store::open(&path).unwrap();
        let id = store.list_divisions().unwrap()[0];
        let (division, _, scored) = store.load_division(id).unwrap();
        assert_eq!(division.scored_format.unwrap().strikes, 1);
        assert_eq!(scored.unwrap().format.strikes, 1);
    }

    #[test]
    fn live_pace_counts_scored_turns_and_required_reround() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scored.champ");
        let mut data = input(SIGNUPS);
        data.discipline = SecretaryDiscipline::Scored;
        prepare(&path, data).unwrap();
        let mut store = Store::open(&path).unwrap();
        let id = store.list_divisions().unwrap()[0];
        let list = store.load_division(id).unwrap().2.unwrap();
        for (i, entrant) in list.entrants.iter().enumerate() {
            for n in 1..=list.format.strikes {
                let stamp = champ_store::OutboxItem {
                    id: format!("strike-{i}-{n}"),
                    at: UnixMillis(60000 * (i as i64 + 1)),
                    division: id,
                    bout: champ_core::BoutKey::Main { round: 0, pair: 0 },
                    attempt_seq: n,
                    journal: String::new(),
                    payload_json:
                        serde_json::json!({"kind":"strike","entrant":entrant.id,"round_no":1})
                            .to_string(),
                };
                store
                    .set_strike(
                        id,
                        entrant.id,
                        1,
                        n,
                        champ_core::StrikeResult::Points(1),
                        Some(&stamp),
                    )
                    .unwrap();
            }
        }
        let preview = load_live_brackets(&path).unwrap().preview;
        assert_eq!(preview.divisions[0].scored_played, 4);
        assert_eq!(preview.divisions[0].performance_count, 8);
        assert_eq!(
            serde_json::to_value(&preview.divisions[0]).unwrap()["liveTiming"]["completedAt"],
            serde_json::json!([60000, 120000, 180000, 240000, null, null, null, null])
        );
    }

    #[test]
    fn tul_timing_uses_real_meetings_confirmation_and_round_overrides() {
        let mut data = input("");
        data.signup_rows = (1..=3)
            .map(|i| SignupRow {
                row_no: i,
                full_name: format!("Участник Номер{i}"),
                birth_date: "01.01.2010".into(),
                sex: "М".into(),
                tech_qual: "II гып".into(),
                tul_qual: "VIII гып".into(),
                disciplines: "туль".into(),
                ..SignupRow::default()
            })
            .collect();
        data.legacy_groups = Some(vec![LegacyGroup {
            id: 42,
            name: "Подробная подпись из старой базы".into(),
            discipline: Discipline::Tul,
            mat: 1,
            code: Some("10101".into()),
            order: 1,
            athletes: vec![1, 2, 3],
            sex: None,
            age: None,
            qualification: None,
            weight_grams: None,
            reporting: None,
            strikes: None,
        }]);
        let undrawn = draft(data.clone()).unwrap();
        let draft_meetings = &undrawn.preview.divisions[0]
            .tul_timing
            .as_ref()
            .unwrap()
            .meetings;
        assert_eq!(draft_meetings.len(), 2);
        assert_eq!(
            draft_meetings[0].programs,
            vec![vec![champ_core::TulName("Чон-Джи".into())]]
        );

        data.legacy_draw = true;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("timing.champ");
        let preview = prepare(&path, data).unwrap();
        let drawn_meetings = &preview.divisions[0].tul_timing.as_ref().unwrap().meetings;
        assert_eq!(drawn_meetings.len(), 2, "one semifinal and the final");
        let mut store = Store::open(&path).unwrap();
        let (division, bracket, _) = store
            .load_division(store.list_divisions().unwrap()[0])
            .unwrap();
        let mut bracket = bracket.unwrap();
        let semifinal = bracket.pending_bouts()[0];
        bracket
            .plan_tul(
                semifinal,
                champ_core::PlannedTul {
                    pass_no: 1,
                    tul: champ_core::TulName("Доб-профиль".into()),
                    selection: champ_core::TulSelection::Assigned,
                },
            )
            .unwrap();
        bracket
            .change_tul_count(
                champ_core::TulCountScope::Round(1),
                champ_core::TulsPerMeeting::Two,
                champ_core::Timestamp {
                    date: DEMO_DATE,
                    time: champ_core::TimeOfDay::new(10, 0).unwrap(),
                },
                "Секретарь".into(),
                String::new(),
            )
            .unwrap();
        store
            .save_division(&division, Some(&bracket), None)
            .unwrap();
        let document = load_live_brackets(&path).unwrap();
        let timing = document.preview.divisions[0].tul_timing.as_ref().unwrap();
        assert_eq!(timing.meetings.len(), 2);
        assert_eq!(timing.meetings[0].tuls, 1);
        assert_eq!(timing.meetings[0].programs[0][0].0, "Доб-профиль");
        assert_eq!(timing.meetings[1].tuls, 2);
        assert_eq!(
            timing.meetings[1].programs,
            vec![vec![champ_core::TulName("Чон-Джи".into())]; 2]
        );
    }

    #[test]
    fn print_brackets_reads_selected_live_brackets_in_order_without_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("print.champ");
        let rows = SIGNUPS.rsplit_once('\n').unwrap().0;
        let preview = prepare(&path, input(rows)).unwrap();
        assert_eq!(preview.divisions.len(), 2);
        assert!(preview
            .divisions
            .iter()
            .all(|division| division.has_bracket));
        let first = &preview.divisions[0];
        let second = &preview.divisions[1];
        let legacy = rusqlite::Connection::open(&path).unwrap();
        let payload: String = legacy
            .query_row("SELECT json FROM secretary_document", [], |row| row.get(0))
            .unwrap();
        let mut payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        for category in payload[1]["divisions"].as_array_mut().unwrap() {
            category.as_object_mut().unwrap().remove("hasBracket");
        }
        legacy
            .execute(
                "UPDATE secretary_document SET json = ?1",
                [payload.to_string()],
            )
            .unwrap();
        drop(legacy);
        assert!(load(&path)
            .unwrap()
            .preview
            .divisions
            .iter()
            .all(|division| division.has_bracket));
        let mut store = Store::open(&path).unwrap();
        let (division, bracket, _) = store
            .load_division(store.list_divisions().unwrap()[0])
            .unwrap();
        assert_eq!(crate::secretary_groups::key(&division), first.id);
        let key = bracket.unwrap().pending_bouts()[0];
        store
            .record_attempt(
                division.id,
                key,
                champ_core::Attempt {
                    seq: 1,
                    scores: champ_core::AttemptScores::None,
                    outcome: champ_core::AttemptOutcome::Winner {
                        side: champ_core::Side::Red,
                        method: champ_core::WinMethod::ManualEntry,
                    },
                    duration_seconds: None,
                },
            )
            .unwrap();
        drop(store);
        let before = fs::read(&path).unwrap();
        let lang = champ_mat::Lang::Ru;
        let printed =
            print_brackets(&path, vec![second.id.clone(), first.id.clone()], lang).unwrap();
        assert_eq!((&printed[0].id, &printed[1].id), (&second.id, &first.id));
        assert!(printed[0].bracket.rounds.is_empty());
        let played = &printed[1].bracket.rounds[0][0];
        assert_eq!(played.winner, Some(champ_bout::Side::Red));
        assert!(!played.red.as_ref().unwrap().club.is_empty());
        assert_eq!(
            print_brackets(&path, vec![first.id.clone()], lang)
                .unwrap()
                .len(),
            1
        );
        for ids in [
            vec![],
            vec![first.id.clone(), "missing".into()],
            vec![first.id.clone(), first.id.clone()],
        ] {
            assert_eq!(
                print_brackets(&path, ids, lang).unwrap_err(),
                "print.bracket.selectionChanged"
            );
        }
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn preview_warns_when_measured_weight_does_not_match_the_declared_class() {
        let mut data = input("");
        data.signup_rows.push(SignupRow {
            row_no: 7,
            full_name: "Учебный Спортсмен".into(),
            birth_date: "01.01.2010".into(),
            sex: "М".into(),
            tech_qual: "4 гуп".into(),
            disciplines: "Спарринг".into(),
            weight_category: "до 60 кг".into(),
            weight: "60,1".into(),
            ..SignupRow::default()
        });
        let result = preview(data.clone()).unwrap();
        let warning = &result.weight_warnings[0];
        assert_eq!(warning.full_name, "Учебный Спортсмен");
        assert_eq!(warning.declared_category, "до 60 кг");
        assert_eq!(warning.measured_kg, 60.1);
        data.signup_rows[0].weight = "60".into();
        assert!(preview(data.clone()).unwrap().weight_warnings.is_empty());
        data.signup_rows[0].weight_category = "свыше 60 кг".into();
        assert_eq!(preview(data).unwrap().weight_warnings.len(), 1);
    }

    #[test]
    fn public_codes_roundtrip_and_plan_renumber_without_changing_internal_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("codes.champ");
        let mut data = input(SIGNUPS);
        let plan = preview(data.clone()).unwrap();
        assert_eq!(plan.divisions.len(), 2);
        for (i, division) in plan.divisions.iter().enumerate() {
            data.category_codes
                .insert(division.id.clone(), format!("101{:02}", i + 1));
        }
        prepare(&path, data).unwrap();
        let before = Store::open(&path).unwrap().load_results_snapshot().unwrap();
        assert_eq!(before.divisions[0].division.code.as_deref(), Some("10101"));
        let initial = load(&path).unwrap();
        let exchanged = BTreeMap::from([
            (plan.divisions[0].id.clone(), "10102".to_owned()),
            (plan.divisions[1].id.clone(), "10101".to_owned()),
        ]);
        let updated = save_plan(
            &path,
            SecretaryPlan {
                bout_formats: None,
                category_codes: exchanged,
                mat_by_division: initial.input.mat_by_division,
                extra_mats: Vec::new(),
                order_by_division: initial.input.order_by_division,
                reporting_by_division: initial.input.reporting_by_division,
                day_plan: initial.input.day_plan,
            },
        )
        .unwrap();
        assert_eq!(updated.preview.divisions[0].code.as_deref(), Some("10102"));
        let after = Store::open(&path).unwrap().load_results_snapshot().unwrap();
        assert_eq!(
            before.divisions[0].division.id,
            after.divisions[0].division.id
        );
        assert_eq!(before.divisions[0].bracket, after.divisions[0].bracket);
        assert_eq!(after.divisions[0].division.code.as_deref(), Some("10102"));
        assert_eq!(
            load(&path).unwrap().input.category_codes[&plan.divisions[0].id],
            "10102"
        );
        let report = crate::secretary_reports::load(&path, champ_mat::Lang::En).unwrap();
        assert_eq!(report.divisions[0].code.as_deref(), Some("10102"));
        assert_eq!(report.divisions[1].code.as_deref(), Some("10101"));
        assert!(report.provisional);
    }

    #[test]
    fn integration_audit_clear_codes_persists_without_redraw() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clear.champ");
        let mut data = input(SIGNUPS);
        let preview = preview(data.clone()).unwrap();
        data.category_codes
            .insert(preview.divisions[0].id.clone(), "10101".into());
        prepare(&path, data).unwrap();
        let before = Store::open(&path).unwrap().load_results_snapshot().unwrap();
        let document = load(&path).unwrap();
        save_plan(
            &path,
            SecretaryPlan {
                bout_formats: None,
                category_codes: BTreeMap::new(),
                mat_by_division: document.input.mat_by_division,
                extra_mats: Vec::new(),
                order_by_division: document.input.order_by_division,
                reporting_by_division: document.input.reporting_by_division,
                day_plan: document.input.day_plan,
            },
        )
        .unwrap();
        assert!(load(&path).unwrap().input.category_codes.is_empty());
        let after = Store::open(&path).unwrap().load_results_snapshot().unwrap();
        for (before, after) in before.divisions.iter().zip(&after.divisions) {
            assert_eq!(before.bracket, after.bracket);
            assert_eq!(before.division.id, after.division.id);
            assert!(after.division.code.is_none());
        }
    }

    #[test]
    fn custom_sparring_labels_preserve_fractional_weights() {
        let mut data = input("Audit Light\tClub\t2016\tM\t45\nAudit Heavy\tClub\t2016\tM\t46");
        data.date = Date::new(2026, 11, 16);
        data.discipline = SecretaryDiscipline::Sparring;
        for (limit, displayed) in [("45.5", "45,5"), ("45", "45")] {
            data.category_rules = format!("Audit\tindividual\tM\t10\t10\t\t\tСпарринг\t{limit}");
            let summary = preview(data.clone()).unwrap();
            assert_eq!(summary.divisions.len(), 2);
            assert!(summary.divisions[0]
                .name
                .ends_with(&format!("до {displayed} кг")));
            assert!(summary.divisions[1]
                .name
                .ends_with(&format!("свыше {displayed} кг")));
        }
    }

    #[test]
    fn ambiguous_categories_and_grouping_warnings_survive_save_and_reopen() {
        let mut data = input("Audit Athlete\tClub\t2016\tM\t30");
        data.date = Date::new(2026, 11, 16);
        data.category_rules = "First\tindividual\tM\t8\t10\t\t\tСпарринг\t\nSecond\tindividual\tM\t10\t12\t\t\tСпарринг\t".into();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("warnings.champ");
        prepare(&path, data.clone()).unwrap();
        let document = load(&path).unwrap();
        assert_eq!(document.preview.auto_placed.len(), 1);
        let placement = &document.preview.auto_placed[0];
        assert_eq!(placement.name, "Audit Athlete");
        assert_eq!(placement.chosen, "1");
        assert_eq!(
            placement
                .candidates
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["First", "Second"]
        );
        assert_eq!(document.preview.grouping_warnings[0].kind, "singleEntrant");
        let mut legacy = serde_json::to_value(&document.preview).unwrap();
        legacy.as_object_mut().unwrap().remove("autoPlaced");
        legacy.as_object_mut().unwrap().remove("groupingWarnings");
        let old: SecretaryPreview = serde_json::from_value(legacy).unwrap();
        assert!(old.auto_placed.is_empty() && old.grouping_warnings.is_empty());
        let crate::secretary_excel::WorkbookImport::Signup(mut rows) =
            registered_workbooks(&path, crate::secretary_excel::WorkbookKind::Signup)
                .unwrap()
                .remove(0)
        else {
            panic!("signup expected")
        };
        let mut duplicate = rows[0].clone();
        duplicate.row_no = 2;
        duplicate.sex = "Ж".into();
        rows.push(duplicate);
        data.signups.clear();
        data.signup_rows = rows;
        data.category_rules
            .push_str("\nFemale\tindividual\tF\t8\t12\t\t\tСпарринг\t");
        let duplicates = preview(data).unwrap();
        assert!(duplicates
            .grouping_warnings
            .iter()
            .any(|w| w.kind == "possibleDuplicate" && w.names.len() == 2));
        assert_eq!(
            duplicates
                .grouping_warnings
                .iter()
                .filter(|w| w.kind == "singleEntrant")
                .count(),
            2
        );
    }

    #[test]
    fn compatible_group_destinations_use_exact_mode_and_discipline() {
        let data = draft(input(SIGNUPS)).unwrap();
        let mut groups: Vec<_> = data
            .drawn
            .into_iter()
            .map(|(division, _, _)| division)
            .collect();
        assert_eq!(
            data.preview.divisions[0].compatible_group_ids,
            [data.preview.divisions[1].id.clone()]
        );
        for (number, mode, discipline) in [
            (3, Mode::Team, SPARRING),
            (4, Mode::Individual, Discipline::Tul),
            (
                5,
                Mode::Individual,
                Discipline::Sparring(SparringVariant::FullLight),
            ),
        ] {
            let mut other = groups[0].clone();
            other.id = champ_core::DivisionId(number);
            other.source_category = Some(CategoryId(number));
            other.mode = mode;
            other.discipline = discipline;
            groups.push(other);
        }
        assert_eq!(
            compatible_group_ids(&groups[0], &groups),
            [crate::secretary_groups::key(&groups[1])]
        );
        assert!(compatible_group_ids(&groups[2], &groups).is_empty());
    }

    #[test]
    fn integration_audit_invalid_plan_is_atomic_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atomic.champ");
        prepare(&path, input(SIGNUPS)).unwrap();
        let initial = load(&path).unwrap();
        let before = serde_json::to_value(&initial).unwrap();
        let report = serde_json::to_value(
            crate::secretary_reports::load(&path, champ_mat::Lang::En).unwrap(),
        )
        .unwrap();
        for codes in [
            BTreeMap::from([(initial.preview.divisions[0].id.clone(), "10201".into())]),
            initial
                .preview
                .divisions
                .iter()
                .map(|d| (d.id.clone(), "10101".into()))
                .collect(),
        ] {
            assert!(save_plan(
                &path,
                SecretaryPlan {
                    bout_formats: None,
                    category_codes: codes,
                    mat_by_division: initial.input.mat_by_division.clone(),
                    extra_mats: Vec::new(),
                    order_by_division: initial.input.order_by_division.clone(),
                    reporting_by_division: initial.input.reporting_by_division.clone(),
                    day_plan: initial.input.day_plan.clone(),
                }
            )
            .is_err());
            assert_eq!(serde_json::to_value(load(&path).unwrap()).unwrap(), before);
            assert_eq!(
                serde_json::to_value(
                    crate::secretary_reports::load(&path, champ_mat::Lang::En).unwrap()
                )
                .unwrap(),
                report
            );
        }
    }

    #[test]
    fn integration_audit_registered_excel_reimport_preserves_results_roster() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.champ");
        let target = dir.path().join("target.champ");
        prepare(&source, input(SIGNUPS)).unwrap();
        let workbook = registered_workbooks(&source, crate::secretary_excel::WorkbookKind::Signup)
            .unwrap()
            .remove(0);
        let excel = dir.path().join("entries.xlsx");
        crate::secretary_excel::export(&excel, &workbook).unwrap();
        let crate::secretary_excel::WorkbookImport::Signup(rows) =
            crate::secretary_excel::import(&excel, crate::secretary_excel::WorkbookKind::Signup, 1)
                .unwrap()
        else {
            panic!("signup expected")
        };
        let mut imported = input("");
        imported.signup_rows = rows;
        prepare(&target, imported).unwrap();
        let names = |path: &Path| {
            let mut names: Vec<_> = crate::secretary_reports::load(path, champ_mat::Lang::En)
                .unwrap()
                .divisions
                .into_iter()
                .flat_map(|d| d.rows)
                .map(|r| (r.name, r.club, r.region))
                .collect();
            names.sort();
            names
        };
        assert_eq!(names(&source), names(&target));
        assert!(!names(&target).is_empty());
    }

    #[test]
    fn category_codes_reject_invalid_duplicate_and_wrong_mat_codes() {
        for code in [
            "1011",
            "101001",
            "00101",
            "10001",
            "10100",
            "1a101",
            "10201",
            "１０１０１",
        ] {
            let mut data = input(SIGNUPS);
            data.category_codes.insert("1".into(), code.into());
            assert_eq!(
                preview(data).unwrap_err(),
                "secretary.errors.invalidCategoryCode",
                "{code}"
            );
        }
        let mut data = input(SIGNUPS);
        data.category_codes =
            BTreeMap::from([("1".into(), "10101".into()), ("2".into(), "10101".into())]);
        assert_eq!(
            preview(data).unwrap_err(),
            "secretary.errors.duplicateCategoryCode"
        );
        let mut data = input(SIGNUPS);
        data.category_codes.insert("1".into(), "20201".into());
        data.mat_by_division.insert("1".into(), 2);
        assert!(preview(data).is_ok());
    }

    #[test]
    fn live_transfer_retains_historical_code_but_changed_codes_and_assignments_are_validated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("historical-code.champ");
        let mut data = input(SIGNUPS);
        let key = preview(data.clone()).unwrap().divisions[0].id.clone();
        data.category_codes.insert(key.clone(), "10101".into());
        prepare(&path, data).unwrap();
        let id = Store::open(&path).unwrap().list_divisions().unwrap()[0];
        crate::category_assignment::assign(&path, id, Some(2), true).unwrap();
        let plan = |document: SecretaryDocument| {
            serde_json::from_value::<SecretaryPlan>(serde_json::to_value(document.input).unwrap())
                .unwrap()
        };
        let saved = save_plan(&path, plan(load(&path).unwrap())).unwrap();
        assert_eq!(saved.input.category_codes[&key], "10101");
        let mut changed = plan(load(&path).unwrap());
        changed.category_codes.insert(key.clone(), "10102".into());
        assert_eq!(
            save_plan(&path, changed).unwrap_err(),
            "secretary.errors.invalidCategoryCode"
        );
        let mut moved = plan(load(&path).unwrap());
        moved.mat_by_division.insert(key.clone(), 3);
        assert_eq!(
            save_plan(&path, moved).unwrap_err(),
            "secretary.errors.invalidCategoryCode"
        );
        let mut valid = plan(load(&path).unwrap());
        valid.category_codes.insert(key.clone(), "10202".into());
        save_plan(&path, valid).unwrap();
        crate::category_assignment::assign(&path, id, None, true).unwrap();
        let saved = save_plan(&path, plan(load(&path).unwrap())).unwrap();
        assert_eq!(saved.input.category_codes[&key], "10202");
        assert_eq!(saved.input.mat_by_division[&key], 0);
    }

    #[test]
    fn save_plan_resolves_manual_divisions_and_retains_their_historical_codes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manual-category.champ");
        let data = input(SIGNUPS);
        prepare(&path, data).unwrap();
        let store = Store::open(&path).unwrap();
        let id = store.list_divisions().unwrap()[0];
        let before = store.load_results_snapshot().unwrap();
        drop(store);
        let mut document = load(&path).unwrap();
        let manual_key = format!("manual-{}", id.0);
        let old_key = document.preview.divisions[0].id.clone();
        document.preview.divisions[0].id = manual_key.clone();
        document.input.mat_by_division.remove(&old_key);
        document.input.mat_by_division.insert(manual_key.clone(), 2);
        document
            .input
            .category_codes
            .insert(manual_key.clone(), "10101".into());
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection
            .execute("INSERT INTO mat(id,name,seq) VALUES (2,'Ковёр 2',2)", [])
            .unwrap();
        connection
            .execute(
                "UPDATE division SET source_category_id=NULL,mat_id=2,code='10101' WHERE id=?1",
                [id.0],
            )
            .unwrap();
        write_document(&connection, &document.input, &document.preview).unwrap();
        drop(connection);
        let plan = |input: SecretaryInput| {
            serde_json::from_value::<SecretaryPlan>(serde_json::to_value(input).unwrap()).unwrap()
        };
        let unchanged = save_plan(&path, plan(document.input)).unwrap();
        assert_eq!(unchanged.input.category_codes[&manual_key], "10101");
        let mut changed = plan(unchanged.input);
        changed.mat_by_division.insert(manual_key.clone(), 3);
        changed
            .category_codes
            .insert(manual_key.clone(), "10301".into());
        save_plan(&path, changed).unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.list_divisions_on_mat(3).unwrap(), vec![id]);
        let after = store.load_results_snapshot().unwrap();
        assert_eq!(before.divisions.len(), after.divisions.len());
        for (before, after) in before.divisions.iter().zip(&after.divisions) {
            assert_eq!(before.division.id, after.division.id);
            assert_eq!(before.bracket, after.bracket);
        }
        assert_eq!(after.divisions[0].division.code.as_deref(), Some("10301"));
    }

    #[test]
    fn creates_a_different_tournament_with_drawn_groups_and_playable_bouts() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("demo.db");
        let plan = preview(input(SIGNUPS)).unwrap();
        assert_eq!(
            (plan.athlete_count, plan.club_count, plan.bout_count),
            (4, 2, 2)
        );
        assert_eq!(plan.division_count, 2);
        assert_ne!(plan.divisions[0].id, plan.divisions[1].id);
        let mut data = input(SIGNUPS);
        data.mat_by_division.insert(plan.divisions[0].id.clone(), 2);
        let saved = prepare(&db, data).unwrap();
        assert_eq!(saved.divisions[0].mat, 2);

        let connection = rusqlite::Connection::open(&db).unwrap();
        let mat: u8 = connection
            .query_row("SELECT mat_id FROM division WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(mat, 2);
        drop(connection);

        let store = Store::open(&db).unwrap();
        assert_eq!(store.load_settings().unwrap().name, "Учебный кубок");
        let (division, bracket, _) = store.load_division(champ_core::DivisionId(1)).unwrap();
        assert!(division
            .entrants
            .iter()
            .all(|entrant| entrant.draw_number.is_some()));
        assert_eq!(bracket.unwrap().pending_bouts().len(), 1);
        let mut emulator = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        emulator.power_on(Ticks(0));
        let first =
            MatSession::tournament_call_sheet(&store, champ_mat::Lang::Ru, Some(1), None).unwrap();
        let second =
            MatSession::tournament_call_sheet(&store, champ_mat::Lang::Ru, Some(2), None).unwrap();
        assert_eq!(first.categories.len(), 1);
        assert_eq!(second.categories.len(), 1);
        assert_ne!(first.categories, second.categories);
        let mut session = MatSession::open_on_mat(
            store,
            dir.path().join("journals"),
            DeviceSlot::Emulator(emulator),
            Box::new(|_| unreachable!("the demo uses the emulator")),
            UnixMillis(1),
            Some(2),
        )
        .unwrap();
        session
            .handle(MatCommand::ShowOnBoard, UnixMillis(2))
            .unwrap();
        session.pump(UnixMillis(2));
        assert!(matches!(session.board_view(), BoardView::Sparring { .. }));
        assert!(session.journal().is_some());
    }

    #[test]
    fn plan_changes_persist_without_redrawing_and_mandate_keeps_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("original.db");
        prepare(&source, input(SIGNUPS)).unwrap();
        let plan = load(&source).unwrap();
        let first = plan.preview.divisions[0].id.clone();
        let second = plan.preview.divisions[1].id.clone();
        let bracket_before = Store::open(&source)
            .unwrap()
            .load_division(champ_core::DivisionId(1))
            .unwrap()
            .1;
        let plan = save_plan(
            &source,
            SecretaryPlan {
                bout_formats: None,
                category_codes: BTreeMap::new(),
                mat_by_division: BTreeMap::from([(first.clone(), 2)]),
                extra_mats: Vec::new(),
                order_by_division: BTreeMap::from([(second.clone(), 1), (first.clone(), 2)]),
                reporting_by_division: BTreeMap::from([(first.clone(), true)]),
                day_plan: Some(DayPlan {
                    start: "09:00".into(),
                    end: "15:00".into(),
                    opening_minutes: 15,
                    break_minutes: 45,
                    break_start: None,
                    adjust_pace: None,
                    minutes_per_bout: 5,
                    minutes_per_tul: 4,
                    tul_overhead_seconds: None,
                }),
            },
        )
        .unwrap();
        assert_eq!(plan.preview.divisions[0].id, second);
        assert_eq!(plan.preview.divisions[1].mat, 2);
        assert_eq!(
            Store::open(&source)
                .unwrap()
                .load_division(champ_core::DivisionId(1))
                .unwrap()
                .1,
            bracket_before
        );

        let target = dir.path().join("after-mandate.db");
        let result = mandate(&source, &target, "1\t59.8\tда\t1 дан\tПроверено\n4\t\tнет").unwrap();
        assert_eq!(result.preview.athletes[0].weight_grams, 59_800);
        assert_eq!(
            result.preview.athletes[0].qualification.as_deref(),
            Some("1 дан")
        );
        assert_eq!(
            result.preview.athletes[0].document_note.as_deref(),
            Some("Проверено")
        );
        assert!(!result.preview.athletes[3].admitted);
        assert_eq!(load(&target).unwrap().preview.bout_count, 0);
        assert_eq!(load(&source).unwrap().preview.bout_count, 2);
    }

    #[test]
    fn invalid_input_reports_its_row_and_never_overwrites_a_tournament() {
        let missing = "Имя\tКлуб\tГод рождения\tПол\tВес, кг\nИванов\tСевер\t2010\tМ\t60,4,5";
        assert_eq!(
            preview(input(missing)).unwrap_err(),
            "secretary.errors.rowWeight:2"
        );

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("demo.db");
        fs::write(&db, b"keep this file").unwrap();
        assert_eq!(
            prepare(&db, input(SIGNUPS)).unwrap_err(),
            "secretary.errors.exists"
        );
        assert_eq!(fs::read(&db).unwrap(), b"keep this file");
    }

    #[test]
    fn corrections_after_mat_open_preserve_draw_and_record_the_change() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.champ");
        let target = dir.path().join("corrected.champ");
        prepare(&source, input(SIGNUPS)).unwrap();
        let store = Store::open(&source).unwrap();
        let mut emulator = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        emulator.power_on(Ticks(0));
        let mut session = MatSession::open_on_mat(
            store,
            dir.path().join("journals"),
            DeviceSlot::Emulator(emulator),
            Box::new(|_| unreachable!()),
            UnixMillis(1),
            Some(1),
        )
        .unwrap();
        session
            .handle(MatCommand::ShowOnBoard, UnixMillis(2))
            .unwrap();
        session.pump(UnixMillis(2));
        drop(session);
        let mut stopped = Store::open(&source).unwrap();
        let mut state = stopped.load_mat_state().unwrap().unwrap();
        state.on_board = false;
        stopped.save_mat_state(Some(&state)).unwrap();
        drop(stopped);
        let before = Store::open(&source)
            .unwrap()
            .load_division(champ_core::DivisionId(1))
            .unwrap();
        let result = mandate(&source, &target, "1\t80\tyes\t1 дан\tПроверено\temail\tno").unwrap();
        let after = Store::open(&target)
            .unwrap()
            .load_division(champ_core::DivisionId(1))
            .unwrap();
        assert_eq!(before, after);
        assert_eq!(
            Store::open(&target).unwrap().load_entries().unwrap()[0].weight,
            Some(Weight::grams(80_000))
        );
        assert_eq!(
            load(&source).unwrap().preview.athletes[0].weight_grams,
            59_900
        );
        let record = &result.input.correction_log[0];
        assert_eq!(record.source, "email");
        assert!(!record.paid);
        assert!(record.check_category);
        assert_eq!(record.before[0], "59.9");
        assert_eq!(record.after[0], "80");
        assert!(record.at > 0);
        assert_eq!(load(&target).unwrap().input.correction_log.len(), 1);
    }

    #[test]
    fn traditional_pairs_share_an_age_category_regardless_of_sex_or_belt() {
        let mut data = input(&SIGNUPS.replace(
            "Кедров Степан\tВосход\t2009\tМ",
            "Кедрова Анна\tВосход\t2009\tЖ",
        ));
        data.teams = vec![
            SecretaryTeam {
                name: "Смешанная".into(),
                member_ids: vec![1, 2],
                discipline: TeamDiscipline::Traditional,
            },
            SecretaryTeam {
                name: "Мужская".into(),
                member_ids: vec![3, 4],
                discipline: TeamDiscipline::Traditional,
            },
        ];
        let draft = draft(data).unwrap();
        let pairs: Vec<_> = draft
            .drawn
            .iter()
            .filter(|(division, _, _)| division.mode == Mode::Pair)
            .collect();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0.entrants.len(), 2);
        assert_eq!(pairs[0].0.sex, None);
        assert_eq!(draft.teams[0].sex, None);
    }

    #[test]
    fn secretary_prepare_guard_checks_teams_mats_and_unassigned_entries() {
        use crate::commands::validate_draw;
        let mut data = input(SIGNUPS);
        let ready = preview(data.clone()).unwrap();
        validate_draw(&ready).unwrap();
        let id = ready.divisions[0].id.clone();
        data.mat_by_division.insert(id.clone(), 0);
        assert_eq!(
            validate_draw(&preview(data.clone()).unwrap()).unwrap_err(),
            "secretary.errors.invalidMat"
        );
        data.mat_by_division.insert(id, 1);
        data.world_cup_teams = true;
        data.teams = vec![SecretaryTeam {
            name: "Сборная".into(),
            member_ids: vec![1, 2, 3],
            discipline: TeamDiscipline::Sparring,
        }];
        assert_eq!(
            validate_draw(&preview(data).unwrap()).unwrap_err(),
            "secretary.errors.soloDivision"
        );
        let mut unassigned = input(SIGNUPS);
        unassigned.signups.push_str("\nРебёнок\tКлуб\t2025\tМ\t20");
        assert_eq!(
            validate_draw(&preview(unassigned).unwrap()).unwrap_err(),
            "secretary.errors.unassigned"
        );
    }

    #[test]
    fn world_cup_team_size_is_explicit_and_does_not_relax_tul() {
        let mut data = input(SIGNUPS);
        data.teams = vec![SecretaryTeam {
            name: "Сборная".into(),
            member_ids: vec![1, 2, 3],
            discipline: TeamDiscipline::Sparring,
        }];
        assert_eq!(
            preview(data.clone()).unwrap_err(),
            "secretary.errors.invalidTeam"
        );
        data.world_cup_teams = true;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cup.champ");
        prepare(&path, data.clone()).unwrap();
        assert!(load(&path).unwrap().input.world_cup_teams);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.load_teams().unwrap()[0].members.len(), 3);
        data.teams[0].discipline = TeamDiscipline::Tul;
        assert_eq!(preview(data).unwrap_err(), "secretary.errors.invalidTeam");
    }

    #[test]
    fn regional_quota_warns_without_rejecting_and_ignores_pairs() {
        let mut data = input(SIGNUPS);
        data.world_cup_teams = true;
        data.teams = vec![SecretaryTeam {
            name: "Сборная".into(),
            member_ids: vec![1, 2, 3],
            discipline: TeamDiscipline::Sparring,
        }];
        let mut teams = draft(data.clone()).unwrap().teams;
        teams[0].affiliation.region = "Регион".into();
        assert!(regional_team_warnings(&teams).is_empty());
        teams.push(teams[0].clone());
        teams[1].affiliation.region = "РЕГИОН".into();
        let warnings = regional_team_warnings(&teams);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].count, 2);
        assert_eq!(warnings[0].region, "Регион");
        teams[1].mode = Mode::Pair;
        assert!(regional_team_warnings(&teams).is_empty());
        assert!(preview(data.clone()).unwrap().team_warnings.is_empty());
        data.regional_team_quota = true;
        assert_eq!(preview(data).unwrap().team_warnings.len(), 1);
    }

    #[test]
    fn teams_and_scored_events_are_materialized_for_the_mat() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("team-scored.db");
        let mut data = input(SIGNUPS);
        data.teams = vec![
            SecretaryTeam {
                name: "Первая пара".into(),
                member_ids: vec![1, 2],
                discipline: TeamDiscipline::Traditional,
            },
            SecretaryTeam {
                name: "Вторая пара".into(),
                member_ids: vec![3, 4],
                discipline: TeamDiscipline::Traditional,
            },
        ];
        data.discipline = SecretaryDiscipline::Scored;
        let prepared = prepare(&db, data).unwrap();
        assert_eq!(prepared.division_count, 2);
        assert_eq!(prepared.bout_count, 1);
        assert_eq!(prepared.divisions[0].performance_count, 4);
        assert!(prepared.divisions[1].matches[0].red.is_some());
        let store = Store::open(&db).unwrap();
        assert_eq!(store.load_teams().unwrap().len(), 2);
        let (scored, bracket, list) = store.load_division(champ_core::DivisionId(1)).unwrap();
        assert_eq!(scored.discipline, Discipline::SpecialTechnique);
        assert!(bracket.is_none());
        assert_eq!(
            list.unwrap().format,
            champ_core::ScoredFormat::default_for(Discipline::SpecialTechnique).unwrap()
        );
        let (team, bracket, _) = store.load_division(champ_core::DivisionId(2)).unwrap();
        assert_eq!(team.mode, Mode::Pair);
        assert_eq!(bracket.unwrap().pending_bouts().len(), 1);
    }

    #[test]
    fn matching_signup_and_ldj_preserve_both_sources() {
        let plan = serde_json::json!({
            "name": "Открытый кубок", "signups": "",
            "signupRows": [{
                "rowNo":1, "fullName":"Леснов Егор", "birthDate":"01.01.2010", "sex":"М",
                "sportQual":"", "techQual":"4 гуп", "weight":"60", "disciplines":"Спарринг",
                "city":"Томск", "region":"Томская область", "district":"СФО", "department":"",
                "club":"Север", "coach":"", "medical":""
            }],
            "ldjFiles": [{
                "id":3,"source_name":"ldj.xlsx","region":"Томская область","rows":[{
                    "row_no":1, "document":"RU-00-000000", "full_name":"леснов егОр", "birth_date":"01.01.2010",
                    "sex":"М", "sport_qual":"", "tech_qual":"4 гуп", "weight":"60",
                    "disciplines":[[{"Sparring":"Standard"},true]], "department":"",
                    "club":"Север", "coach":"Тренер"
                }]
            }]
        });
        let draft = draft(serde_json::from_value(plan).unwrap()).unwrap();
        assert_eq!(draft.entries.len(), 1);
        assert_eq!(draft.entries[0].affiliation.city, "Томск");
        assert_eq!(draft.entries[0].affiliation.coach, "Тренер");
        assert!(draft.entries[0].document.is_some());
        assert_eq!(draft.entries[0].source_file, Some(champ_core::LdjFileId(1)));
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryUnassigned {
    pub participant: Participant,
    pub name: String,
    pub reason: String,
    #[serde(default)]
    pub eligible_group_ids: Vec<String>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryGroupEntrant {
    pub id: i64,
    pub participant: Participant,
    pub name: String,
}
fn group_entrants(
    division: &Division,
    names: &BTreeMap<Participant, &str>,
) -> Vec<SecretaryGroupEntrant> {
    division
        .entrants
        .iter()
        .map(|e| SecretaryGroupEntrant {
            id: e.id.0,
            participant: e.participant,
            name: names.get(&e.participant).copied().unwrap_or("—").to_owned(),
        })
        .collect()
}
fn unassigned_reason(reason: &champ_core::UnassignedReason) -> String {
    use champ_core::UnassignedReason::*;
    match reason {
        MissingBirthDate => "Не указана дата рождения",
        BirthDateInFuture => "Дата рождения позже даты турнира",
        MissingQualification => "Не указана квалификация",
        MissingWeight => "Не указан вес",
        NoAgeGroupForSex => "Нет группы для этого пола",
        NoAgeGroupForAge { .. } => "Нет группы для этого возраста",
        NoCategoryForQualification { .. } => "Нет категории для этой квалификации",
        NoCategoryForDiscipline => "Нет категории для этой дисциплины",
        NoWeightClass { .. } => "Нет весовой категории",
        TeamMissingAttributes => "Не заполнены данные команды",
        TeamAttributesNotContained => "Состав команды не подходит под категорию",
    }
    .to_owned()
}

/// The caller serializes this with mat actions and prevents editing the currently loaded mat.
pub fn edit_bracket(
    path: &Path,
    edit: crate::secretary_groups::BracketEdit,
    confirmed: bool,
) -> Result<SecretaryDocument, String> {
    edit_bracket_with_signup(path, edit, confirmed, None)
}

pub fn register_late_entry(
    path: &Path,
    group: String,
    row: SignupRow,
    confirmed: bool,
) -> Result<SecretaryDocument, String> {
    edit_bracket_with_signup(
        path,
        BracketEdit::Add {
            group,
            participant: Participant::Athlete(EntryId(0)),
        },
        confirmed,
        Some(row),
    )
}

fn edit_bracket_with_signup(
    path: &Path,
    mut edit: BracketEdit,
    confirmed: bool,
    new_signup: Option<SignupRow>,
) -> Result<SecretaryDocument, String> {
    let mut document = load(path)?;
    let mut store = Store::open(path).map_err(report_failure)?;
    let mut all = store
        .list_divisions()
        .map_err(report_failure)?
        .into_iter()
        .map(|id| store.load_division(id))
        .collect::<Result<Vec<_>, _>>()
        .map_err(report_failure)?;
    let (mut division, bracket, _) = all
        .iter()
        .find(|(d, _, _)| crate::secretary_groups::key(d) == edit.group())
        .cloned()
        .ok_or("secretary.errors.groupEdit")?;
    let mut bracket = bracket.ok_or("secretary.errors.groupEdit")?;
    if store
        .load_mat_state()
        .map_err(report_failure)?
        .is_some_and(|state| state.on_board && state.division == division.id)
    {
        return Err("secretary.errors.boutOnBoard".into());
    }
    let original_division = division.clone();
    let original_bracket = bracket.clone();
    let settings = store.load_settings().map_err(report_failure)?;
    let scheme = store
        .load_scheme(settings.scheme_id)
        .map_err(report_failure)?;
    let mut entries = store.load_entries().map_err(report_failure)?;
    let mut delegations = store.load_delegations().map_err(report_failure)?;
    let roster_changed = new_signup.is_some();
    if let Some(mut row) = new_signup {
        if division.mode != Mode::Individual {
            return Err("secretary.errors.groupEdit".into());
        }
        if entries.len() >= MAX_SIGNUPS {
            return Err(format!(
                "secretary.errors.tooManySignups:{}:{MAX_SIGNUPS}",
                entries.len() + 1
            ));
        }
        let programme = match division.discipline {
            Discipline::Tul => "туль",
            Discipline::Sparring(SparringVariant::Standard) => "спарринг",
            Discipline::Sparring(SparringVariant::FullLight) => "Фул-лайт",
            Discipline::Sparring(SparringVariant::LightLow) => "лайт-лоу",
            _ => return Err("secretary.errors.groupEdit".into()),
        };
        row.disciplines = programme.into();
        import_workbooks(
            std::slice::from_ref(&row),
            &[],
            &BTreeSet::from([division.discipline]),
            &mut delegations,
            &mut entries,
            false,
        )?;
        let new_entry = entries.last().ok_or(FAILED)?;
        if new_entry
            .birth_date
            .is_none_or(|date| date > settings.start_date)
        {
            return Err("secretary.errors.rowYear:1".into());
        }
        edit = BracketEdit::Add {
            group: edit.group().to_owned(),
            participant: Participant::Athlete(new_entry.id),
        };
        document.input.late_signup_rows.push(row);
        document.preview.athletes.push(SecretaryAthlete {
            id: new_entry.id.0,
            age: new_entry.birth_date.and_then(|birth| {
                champ_core::age_on(settings.age_rule, birth, settings.age_reference())
            }),
            name: new_entry.full_name.clone(),
            club: new_entry.affiliation.club.clone(),
            region: new_entry.affiliation.region.clone(),
            coach: new_entry.affiliation.coach.clone(),
            applicant: new_entry.affiliation.department.clone(),
            weight_grams: new_entry.weight.map_or(0, Weight::as_grams),
            admitted: true,
            qualification: new_entry.tech_qual.map(|q| match q.kind() {
                champ_core::QualKind::Gup(n) => format!("{n} гуп"),
                champ_core::QualKind::Dan(n) => format!("{n} дан"),
            }),
            document_note: None,
        });
        document.preview.athlete_count = entries.len();
        document.preview.club_count = delegations.len();
    }
    let teams = store.load_teams().map_err(report_failure)?;
    let eligibility = GroupingInput {
        settings: &settings,
        scheme: &scheme,
        entries: &entries,
        teams: &teams,
    };
    let names: BTreeMap<_, _> = entries
        .iter()
        .map(|e| (Participant::Athlete(e.id), e.full_name.as_str()))
        .chain(
            teams
                .iter()
                .map(|t| (Participant::Team(t.id), t.name.as_str())),
        )
        .collect();
    let allowed: Vec<_> = late_entries(&division, &all, &eligibility, &document.input, &names)
        .into_iter()
        .map(|entry| entry.participant)
        .collect();
    let mut next_entry = all
        .iter()
        .flat_map(|(d, _, _)| &d.entrants)
        .map(|e| e.id.0)
        .max()
        .unwrap_or(0)
        + 1;
    let effective =
        crate::secretary_groups::resolve_bracket_edit(&document.input.bracket_edits, &edit)?;
    let applied = crate::secretary_groups::apply_bracket(
        &mut division,
        &mut bracket,
        std::slice::from_ref(effective),
        &allowed,
        &mut next_entry,
        confirmed,
    );
    if matches!(edit, BracketEdit::UndoSwap { .. }) {
        applied.map_err(|_| crate::secretary_groups::UNDO_UNAVAILABLE.to_owned())?;
    } else {
        applied?;
    }
    let displayed = document
        .preview
        .divisions
        .iter_mut()
        .find(|d| d.id == edit.group())
        .ok_or("secretary.errors.groupEdit")?;
    displayed.entrants = group_entrants(&division, &names);
    displayed.athlete_count = division.entrants.len();
    displayed.bout_count =
        division.entrants.len().saturating_sub(1) + usize::from(bracket.third_place.is_some());
    displayed.third_place_match = division.third_place_match;
    if let Some(old) = all.iter_mut().find(|(d, _, _)| d.id == division.id) {
        *old = (division.clone(), Some(bracket.clone()), None);
    }
    document.input.bracket_edits.push(edit);
    for displayed in &mut document.preview.divisions {
        let (current, bracket, _) = all
            .iter()
            .find(|(d, _, _)| crate::secretary_groups::key(d) == displayed.id)
            .ok_or(FAILED)?;
        displayed.late_entries = late_entries(current, &all, &eligibility, &document.input, &names);
        displayed.tul_timing = tul_timing::project(current, bracket.as_ref(), &entries, &teams);
        displayed.sparring_seconds = staged_sparring_seconds(current, bracket.as_ref());
        if let Some(bracket) = bracket {
            displayed.matches = match_lines(current, bracket, &names);
            displayed.last_swap =
                last_swap_info(displayed, bracket, &document.input.bracket_edits, false);
        }
    }
    document.preview.bout_count = document
        .preview
        .divisions
        .iter()
        .map(|d| d.bout_count)
        .sum();
    let json =
        serde_json::to_string(&(&document.input, &document.preview)).map_err(report_failure)?;
    store
        .save_division_with_secretary_document(
            &division,
            &bracket,
            &json,
            roster_changed.then_some((&entries, &delegations)),
            (&original_division, &original_bracket),
        )
        .map_err(report_failure)?;
    load_live_brackets(path)
}

#[cfg(test)]
mod group_edit_tests {
    use super::*;
    use crate::secretary_groups::{BracketEdit, GroupEdit};
    fn data(count: usize) -> SecretaryInput {
        let signups = (0..count)
            .map(|i| format!("Участник {i}\tКлуб {i}\t2010\tМ\t60"))
            .collect::<Vec<_>>()
            .join("\n");
        serde_json::from_value(serde_json::json!({"name":"Правки", "signups":signups})).unwrap()
    }

    #[test]
    fn live_other_category_edits_and_late_signup_preserve_the_running_board() {
        use champ_bout::{BoutSetup, Emulator, Ticks, UnixMillis, ROUND_PRESETS};
        use champ_mat::{DeviceSlot, MatCommand, MatSession};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live-edits.champ");
        let mut input = data(6);
        input.signups = (0..6)
            .map(|i| {
                format!(
                    "Athlete {i}\tClub\t2010\t{}\t60",
                    if i < 3 { "М" } else { "Ж" }
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        prepare(&path, input).unwrap();
        let mut emulator = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        emulator.power_on(Ticks(0));
        let mut session = MatSession::open_on_mat(
            Store::open(&path).unwrap(),
            dir.path().join("journals"),
            DeviceSlot::Emulator(emulator),
            Box::new(|_| unreachable!()),
            UnixMillis(1),
            Some(1),
        )
        .unwrap();
        session
            .handle(MatCommand::ShowOnBoard, UnixMillis(2))
            .unwrap();
        session.pump(UnixMillis(2));
        let selected = session.selected().unwrap();
        let board = serde_json::to_value(session.board_view()).unwrap();
        let store = Store::open(&path).unwrap();
        let running = store.load_division(selected.0).unwrap();
        let other = store
            .list_divisions()
            .unwrap()
            .into_iter()
            .find(|id| *id != selected.0)
            .unwrap();
        let (division, _, _) = store.load_division(other).unwrap();
        let group = crate::secretary_groups::key(&division);
        let live = load_live_brackets(&path).unwrap();
        let category = live
            .preview
            .divisions
            .iter()
            .find(|d| d.id == group)
            .unwrap();
        let number = category.matches.iter().find(|m| m.can_swap).unwrap().number;
        edit_bracket(
            &path,
            BracketEdit::SwapColors {
                group: group.clone(),
                number,
            },
            true,
        )
        .unwrap();
        let crate::secretary_excel::WorkbookImport::Signup(rows) =
            registered_workbooks(&path, crate::secretary_excel::WorkbookKind::Signup)
                .unwrap()
                .remove(0)
        else {
            panic!("signup")
        };
        let mut added = rows.iter().find(|r| r.sex == "Ж").unwrap().clone();
        added.full_name = "New athlete".into();
        register_late_entry(&path, group, added, true).unwrap();
        session.handle(MatCommand::Refresh, UnixMillis(3)).unwrap();
        assert_eq!(session.selected(), Some(selected));
        assert_eq!(serde_json::to_value(session.board_view()).unwrap(), board);
        assert_eq!(store.load_division(selected.0).unwrap(), running);
        assert!(store.load_mat_state().unwrap().unwrap().on_board);
        assert_eq!(store.load_entries().unwrap().len(), 7);
        let current_group = crate::secretary_groups::key(&running.0);
        assert_eq!(
            edit_bracket(
                &path,
                BracketEdit::ThirdPlace {
                    group: current_group,
                    enabled: true
                },
                true
            )
            .unwrap_err(),
            "secretary.errors.boutOnBoard"
        );
        assert!(mandate(&path, &dir.path().join("copy.champ"), "1\t61\tда").is_err());
    }

    #[test]
    fn secretary_edit_transaction_rechecks_active_and_changed_target() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("guard.champ");
        prepare(&path, data(4)).unwrap();
        let mut store = Store::open(&path).unwrap();
        let id = store.list_divisions().unwrap()[0];
        let (division, bracket, _) = store.load_division(id).unwrap();
        let original = bracket.unwrap();
        let bout = original.pending_bouts()[0];
        store
            .save_mat_state(Some(&champ_store::MatState {
                division: id,
                bout,
                journal_path: "active.jnl".into(),
                on_board: true,
            }))
            .unwrap();
        assert!(matches!(
            store.save_division_with_secretary_document(
                &division,
                &original,
                "invalid",
                None,
                (&division, &original)
            ),
            Err(champ_store::StoreError::DivisionAlreadyStarted)
        ));
        store.save_mat_state(None).unwrap();
        let mut changed = original.clone();
        changed
            .decide(
                bout,
                champ_core::Side::Red,
                champ_core::WinMethod::ManualEntry,
            )
            .unwrap();
        store
            .save_division(&division, Some(&changed), None)
            .unwrap();
        assert!(store
            .save_division_with_secretary_document(
                &division,
                &original,
                "invalid",
                None,
                (&division, &original)
            )
            .is_err());
        assert_eq!(store.load_division(id).unwrap().1, Some(changed));
        assert!(load(&path).is_ok());
    }

    #[test]
    fn staged_formats_survive_reopen_and_follow_the_draw_to_the_final() {
        verify_stage_draws(
            serde_json::json!({"kind":"tul","tuls":1,
                "later":{"from":"lastRounds","count":2,"tuls":2}}),
            serde_json::json!({"kind":"sparring","rounds":1,"roundSeconds":90,
                "later":{"from":"afterRounds","count":2,"rounds":2,"roundSeconds":120}}),
            |round| if round <= 2 { 2 } else { 1 },
            // Both sizes start in the round of 64.
            |round| if round <= 4 { (2, 120) } else { (1, 90) },
        );
    }

    #[test]
    fn multiple_stages_match_the_mat_and_the_day_plan_after_reopen() {
        verify_stage_draws(
            serde_json::json!({"kind":"tul","tuls":1,"later":[
                {"from":"lastRounds","count":3,"tuls":2},
                {"from":"lastRounds","count":1,"tuls":1}]}),
            serde_json::json!({"kind":"sparring","rounds":1,"roundSeconds":60,"later":[
                {"from":"lastRounds","count":3,"rounds":2,"roundSeconds":60},
                {"from":"lastRounds","count":1,"rounds":2,"roundSeconds":120}]}),
            |round| if matches!(round, 2 | 3) { 2 } else { 1 },
            |round| match round {
                1 => (2, 120),
                2 | 3 => (2, 60),
                _ => (1, 60),
            },
        );
    }

    fn verify_stage_draws(
        tul: serde_json::Value,
        sparring: serde_json::Value,
        tuls_at: impl Fn(u8) -> u8,
        rounds_at: impl Fn(u8) -> (u8, u16),
    ) {
        use champ_core::{BoutKey, Side, WinMethod};
        for athletes in [40, 50] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("stages.champ");
            let mut input = data(athletes);
            input.discipline = SecretaryDiscipline::Both;
            prepare(&path, input).unwrap();
            let original = Store::open(&path).unwrap().load_results_snapshot().unwrap();
            assert_eq!(original.divisions.len(), 2);

            // Exercise the same JSON as the single-category and bulk editors.
            let mut formats = BTreeMap::new();
            for entry in &original.divisions {
                let value = match entry.division.discipline {
                    Discipline::Tul => tul.clone(),
                    Discipline::Sparring(_) => sparring.clone(),
                    _ => unreachable!(),
                };
                formats.insert(
                    crate::secretary_groups::key(&entry.division),
                    serde_json::from_value(value).unwrap(),
                );
            }
            save_bout_formats(&path, formats.clone()).unwrap();
            let doc = load_live_brackets(&path).unwrap();
            assert_eq!(doc.input.bout_formats, formats);
            let store = Store::open(&path).unwrap();
            for entry in &original.divisions {
                let (d, bracket, _) = store.load_division(entry.division.id).unwrap();
                assert_eq!(bracket, entry.bracket);
                let mut bracket = bracket.unwrap();
                let id = crate::secretary_groups::key(&d);
                assert_eq!(SecretaryBoutFormat::of(&d), Some(formats[&id].clone()));
                let view = doc
                    .preview
                    .divisions
                    .iter()
                    .find(|row| row.id == id)
                    .unwrap();
                assert_eq!(view.bout_format, Some(formats[&id].clone()));
                let json = serde_json::to_value(&view.bout_format).unwrap();
                assert_eq!(
                    &json,
                    if d.discipline == Discipline::Tul {
                        &tul
                    } else {
                        &sparring
                    }
                );
                let planned = bracket.scheduled_bouts();
                for (i, key) in planned.iter().enumerate() {
                    let BoutKey::Main { round, .. } = *key else {
                        panic!("unexpected bronze")
                    };
                    if d.discipline == Discipline::Tul {
                        assert_eq!(
                            view.tul_timing.as_ref().unwrap().meetings[i].tuls,
                            tuls_at(round)
                        );
                    } else {
                        let (rounds, seconds) = rounds_at(round);
                        let duration =
                            u32::from(rounds) * u32::from(seconds) + u32::from(rounds - 1) * 60;
                        assert_eq!(view.sparring_seconds.as_ref().unwrap()[i], duration);
                    }
                }
                let roster = champ_mat::Roster::build(&d, &original.entries, &[], &[]);
                let mut starts = 0;
                while let Some(key) = bracket.pending_bouts().first().copied() {
                    let BoutKey::Main { round, .. } = key else {
                        panic!("unexpected bronze")
                    };
                    let setup =
                        champ_mat::bout_setup(&d, &bracket, key, &roster, champ_mat::Lang::Ru)
                            .unwrap();
                    match d.discipline {
                        Discipline::Tul => {
                            assert_eq!(setup.tuls_per_meeting, tuls_at(round))
                        }
                        Discipline::Sparring(_) => {
                            assert_eq!((setup.rounds, setup.round_seconds), rounds_at(round));
                        }
                        _ => unreachable!(),
                    }
                    bracket
                        .decide(key, Side::Red, WinMethod::ManualEntry)
                        .unwrap();
                    starts += 1;
                    assert!(starts < athletes);
                }
                assert_eq!(starts, athletes - 1);
                let count = if d.discipline == Discipline::Tul {
                    view.tul_timing.as_ref().unwrap().meetings.len()
                } else {
                    view.sparring_seconds.as_ref().unwrap().len()
                };
                assert_eq!(count, starts);
            }
        }
    }

    #[test]
    fn invalid_stage_in_a_batch_never_changes_a_draw_or_the_other_category() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad-stages.champ");
        let mut input = data(8);
        input.discipline = SecretaryDiscipline::Both;
        prepare(&path, input).unwrap();
        let store = Store::open(&path).unwrap();
        let original = store.load_results_snapshot().unwrap();
        for (tuls, count, rounds, seconds) in [
            (0, 2, 2, 90),
            (3, 2, 2, 90),
            (2, 0, 2, 90),
            (2, 32, 2, 90),
            (2, 1, 2, 90), // Duplicate the first boundary.
            (2, 2, 0, 90),
            (2, 2, 10, 90),
            (2, 2, 2, 0),
            (2, 2, 2, 6000),
        ] {
            let formats = original.divisions.iter().map(|e| {
                let value = match e.division.discipline {
                    Discipline::Tul => serde_json::json!({"kind":"tul","tuls":1,
                        "later":[{"from":"lastRounds","count":3,"tuls":1},{"from":"lastRounds","count":2,"tuls":tuls}]}),
                    Discipline::Sparring(_) => serde_json::json!({"kind":"sparring","rounds":1,"roundSeconds":60,
                        "later":[{"from":"afterRounds","count":1,"rounds":1,"roundSeconds":90},{"from":"afterRounds","count":count,"rounds":rounds,"roundSeconds":seconds}]}),
                    _ => unreachable!(),
                };
                (crate::secretary_groups::key(&e.division), serde_json::from_value(value).unwrap())
            }).collect();
            assert_eq!(
                save_bout_formats(&path, formats).unwrap_err(),
                INVALID_BOUT_FORMAT
            );
            assert!(load(&path).unwrap().input.bout_formats.is_empty());
            for entry in &original.divisions {
                let (d, b, _) = store.load_division(entry.division.id).unwrap();
                assert_eq!(d, entry.division);
                assert_eq!(b, entry.bracket);
                assert_eq!(store.bracket_revision(d.id).unwrap().0, 0);
            }
        }
    }

    #[test]
    fn bout_formats_reach_the_mat_without_redrawing_and_block_started_categories_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bout-formats.champ");
        let mut input = data(4);
        input.discipline = SecretaryDiscipline::Both;
        prepare(&path, input).unwrap();

        let mut store = Store::open(&path).unwrap();
        let snapshot = store.load_results_snapshot().unwrap();
        let formats: BTreeMap<_, _> = snapshot
            .divisions
            .iter()
            .filter_map(|entry| {
                let format = match entry.division.discipline {
                    Discipline::Tul => SecretaryBoutFormat::Tul {
                        tuls: 2,
                        later: None,
                    },
                    Discipline::Sparring(_) => SecretaryBoutFormat::Sparring {
                        later: None,
                        rounds: 1,
                        round_seconds: 90,
                        fixed_rounds: false,
                    },
                    _ => return None,
                };
                Some((crate::secretary_groups::key(&entry.division), format))
            })
            .collect();
        assert_eq!(formats.len(), 2);
        let (active, _) = formats.last_key_value().unwrap();
        let active = snapshot
            .divisions
            .iter()
            .find(|entry| &crate::secretary_groups::key(&entry.division) == active)
            .unwrap();
        let active_id = active.division.id;
        let bout = active.bracket.as_ref().unwrap().pending_bouts()[0];
        store
            .save_mat_state(Some(&champ_store::MatState {
                division: active_id,
                bout,
                journal_path: "active.jsonl".into(),
                on_board: true,
            }))
            .unwrap();
        assert_eq!(
            save_bout_formats(&path, formats.clone()).unwrap_err(),
            "secretary.errors.alreadyStarted"
        );
        assert!(load(&path).unwrap().input.bout_formats.is_empty());
        for entry in &snapshot.divisions {
            assert_eq!(store.bracket_revision(entry.division.id).unwrap().0, 0);
        }
        store.save_mat_state(None).unwrap();

        assert_eq!(
            save_bout_formats(&path, formats.clone())
                .unwrap()
                .input
                .bout_formats,
            formats
        );
        for entry in snapshot.divisions {
            let id = entry.division.id;
            let (division, bracket, _) = store.load_division(id).unwrap();
            assert_eq!(bracket, entry.bracket);
            assert_eq!(store.bracket_revision(id).unwrap().0, 1);
            let bracket = bracket.unwrap();
            let roster = champ_mat::Roster::build(&division, &snapshot.entries, &[], &[]);
            let setup = champ_mat::bout_setup(
                &division,
                &bracket,
                bracket.pending_bouts()[0],
                &roster,
                champ_mat::Lang::Ru,
            )
            .unwrap();
            match division.discipline {
                Discipline::Tul => assert_eq!(setup.tuls_per_meeting, 2),
                Discipline::Sparring(_) => assert_eq!(
                    (setup.rounds, setup.round_seconds, setup.break_seconds),
                    (1, 90, 60)
                ),
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn saved_pair_and_color_swaps_refresh_match_ids_without_erasing_a_winner() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pairs.champ");
        prepare(&path, data(8)).unwrap();
        let mut store = Store::open(&path).unwrap();
        let id = store.list_divisions().unwrap()[0];
        let (division, bracket, _) = store.load_division(id).unwrap();
        let mut bracket = bracket.unwrap();
        let played = champ_core::BoutKey::Main { round: 3, pair: 0 };
        let winner_id = bracket.bout_entrants(played).unwrap().0.unwrap().0;
        let played_number = bracket.bout(played).unwrap().number;
        bracket
            .decide(
                played,
                champ_core::Side::Red,
                champ_core::WinMethod::ManualEntry,
            )
            .unwrap();
        store
            .save_division(&division, Some(&bracket), None)
            .unwrap();
        let first = bracket_editor(&path, id).unwrap();
        let untouched = first
            .matches
            .iter()
            .find(|row| row.number == played_number)
            .unwrap();
        assert_eq!(untouched.red_id, Some(winner_id));
        assert!(!untouched.can_swap);
        let winner = untouched.winner.clone().unwrap();
        let next: Vec<_> = first.matches.iter().filter(|row| row.can_swap).collect();
        let (a, b) = (next[0], next[1]);
        let pair = BracketEdit::SwapPairs {
            group: first.id.clone(),
            first: a.number,
            second: b.number,
        };
        assert_eq!(
            edit_bracket(&path, pair.clone(), false).unwrap_err(),
            "secretary.errors.alreadyStarted"
        );
        edit_bracket(&path, pair, true).unwrap();
        let moved = bracket_editor(&path, id).unwrap();
        let at = moved
            .matches
            .iter()
            .find(|row| row.number == a.number)
            .unwrap();
        assert_eq!((at.red_id, at.blue_id), (b.red_id, b.blue_id));
        edit_bracket(
            &path,
            BracketEdit::SwapColors {
                group: first.id,
                number: a.number,
            },
            true,
        )
        .unwrap();
        let saved = load(&path).unwrap();
        let final_rows = &saved.preview.divisions[0].matches;
        let at = final_rows
            .iter()
            .find(|row| row.number == a.number)
            .unwrap();
        assert_eq!((at.red_id, at.blue_id), (b.blue_id, b.red_id));
        assert_eq!(
            final_rows
                .iter()
                .find(|row| row.number == played_number)
                .unwrap()
                .winner
                .as_deref(),
            Some(winner.as_str())
        );

        let current = bracket_editor(&path, id).unwrap();
        let last_swap = current.last_swap.as_ref().unwrap();
        assert!(last_swap.can_undo);
        assert_eq!(
            serde_json::to_value(last_swap).unwrap(),
            serde_json::json!({"revision":2, "canUndo":true, "kind":"colors", "bouts":[a.number]})
        );
        let undo = BracketEdit::UndoSwap {
            group: current.id.clone(),
            revision: last_swap.revision,
        };
        assert_eq!(
            edit_bracket(
                &path,
                BracketEdit::UndoSwap {
                    group: current.id,
                    revision: 1
                },
                true
            )
            .unwrap_err(),
            crate::secretary_groups::UNDO_UNAVAILABLE
        );
        let restored = edit_bracket(&path, undo.clone(), true).unwrap();
        assert!(restored.preview.divisions[0].last_swap.is_none());
        let reloaded = bracket_editor(&path, id).unwrap();
        assert!(reloaded.last_swap.is_none());
        let restored_pair = reloaded
            .matches
            .iter()
            .find(|row| row.number == a.number)
            .unwrap();
        assert_eq!(
            (restored_pair.red_id, restored_pair.blue_id),
            (b.red_id, b.blue_id)
        );
        assert_eq!(
            reloaded
                .matches
                .iter()
                .find(|row| row.number == played_number)
                .unwrap()
                .winner
                .as_deref(),
            Some(winner.as_str())
        );
        assert_eq!(
            edit_bracket(&path, undo, true).unwrap_err(),
            crate::secretary_groups::UNDO_UNAVAILABLE
        );

        let other = dir.path().join("history-replay.champ");
        prepare(&other, restored.input).unwrap();
        let from_history = bracket_editor(&other, id).unwrap();
        let replayed_pair = from_history
            .matches
            .iter()
            .find(|row| row.number == a.number)
            .unwrap();
        assert_eq!(
            (replayed_pair.red_id, replayed_pair.blue_id),
            (b.red_id, b.blue_id)
        );
        assert!(from_history.last_swap.is_none());
    }

    #[test]
    fn undo_cannot_change_the_participants_of_a_finished_bout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("played-pair.champ");
        prepare(&path, data(2)).unwrap();
        let mut store = Store::open(&path).unwrap();
        let id = store.list_divisions().unwrap()[0];
        let category = bracket_editor(&path, id).unwrap();
        let pair = category.matches.iter().find(|row| row.can_swap).unwrap();
        edit_bracket(
            &path,
            BracketEdit::SwapColors {
                group: category.id.clone(),
                number: pair.number,
            },
            true,
        )
        .unwrap();
        let (division, bracket, _) = store.load_division(id).unwrap();
        let mut bracket = bracket.unwrap();
        let key = *bracket.bouts.keys().next().unwrap();
        bracket
            .decide(
                key,
                champ_core::Side::Red,
                champ_core::WinMethod::ManualEntry,
            )
            .unwrap();
        store
            .save_division(&division, Some(&bracket), None)
            .unwrap();

        let latest = bracket_editor(&path, id).unwrap().last_swap.unwrap();
        assert!(!latest.can_undo);
        let undo = BracketEdit::UndoSwap {
            group: category.id,
            revision: latest.revision,
        };
        assert_eq!(
            edit_bracket(&path, undo, true).unwrap_err(),
            crate::secretary_groups::UNDO_UNAVAILABLE
        );
        let (_, saved, _) = store.load_division(id).unwrap();
        assert_eq!(saved.unwrap(), bracket);
    }

    #[test]
    fn an_old_saved_preview_gets_current_pairs_on_load_and_after_saving_a_plan() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old-preview.champ");
        prepare(&path, data(4)).unwrap();
        let saved = load(&path).unwrap();
        let mut legacy = serde_json::to_value(&saved.preview).unwrap();
        for row in legacy["divisions"][0]["matches"].as_array_mut().unwrap() {
            let row = row.as_object_mut().unwrap();
            row.remove("redId");
            row.remove("blueId");
            row.remove("canSwap");
        }
        let database = rusqlite::Connection::open(&path).unwrap();
        database
            .execute(
                "UPDATE secretary_document SET json=?1",
                [serde_json::to_string(&(&saved.input, legacy)).unwrap()],
            )
            .unwrap();
        drop(database);
        assert!(load(&path).unwrap().preview.divisions[0]
            .matches
            .iter()
            .all(|row| !row.can_swap && row.red_id.is_none()));
        let ready = |document: SecretaryDocument| {
            document.preview.divisions[0]
                .matches
                .iter()
                .filter(|row| row.can_swap && row.red_id.is_some() && row.blue_id.is_some())
                .count()
        };
        assert_eq!(ready(load_live_brackets(&path).unwrap()), 2);
        let plan = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(ready(save_plan(&path, plan).unwrap()), 2);
    }

    #[test]
    fn festival_subgroup_can_be_planned_on_its_own_mat() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("before.champ");
        let target = dir.path().join("after.champ");
        let mut input = data(0);
        input.category_rules = "Фестиваль Юноши\tindividual\tM\t6\t20\t\t\tТуль\t\tfestival\t1\nФестиваль Девушки\tindividual\tF\t6\t20\t\t\tТуль\t\tfestival\t1".into();
        input.signup_rows = (1..=11)
            .map(|i| SignupRow {
                row_no: i,
                full_name: format!("Участник Номер{i}"),
                birth_date: "01.01.2014".into(),
                sex: if i <= 7 { "М" } else { "Ж" }.into(),
                tech_qual: "VIII гып".into(),
                disciplines: "туль".into(),
                ..SignupRow::default()
            })
            .collect();
        let initial = preview(input.clone()).unwrap();
        let original = initial
            .divisions
            .iter()
            .find(|d| d.athlete_count == 7)
            .unwrap();
        let unaffected = initial
            .divisions
            .iter()
            .find(|d| d.athlete_count == 4)
            .unwrap();
        input.mat_by_division.insert(original.id.clone(), 1);
        input.mat_by_division.insert(unaffected.id.clone(), 2);
        prepare(&source, input).unwrap();
        let snapshot = |path: &Path| Store::open(path).unwrap().load_results_snapshot().unwrap();
        let before = snapshot(&source);
        let unrelated = |snap: &champ_store::ResultsSnapshot| {
            snap.divisions
                .iter()
                .find(|item| crate::secretary_groups::key(&item.division) == unaffected.id)
                .map(|item| (item.division.clone(), item.bracket.clone()))
                .unwrap()
        };
        let selected: Vec<_> = original.entrants[..3].iter().map(|e| e.id).collect();
        let split = edit_group_saved(
            &source,
            &target,
            GroupEdit::Split {
                source: original.id.clone(),
                entrants: selected.clone(),
            },
        )
        .unwrap();
        let added = split
            .preview
            .divisions
            .iter()
            .find(|d| d.id != original.id && d.id != unaffected.id)
            .unwrap();
        assert_eq!(added.athlete_count, 3);
        let mut members: Vec<_> = added.entrants.iter().map(|e| e.id).collect();
        members.sort_unstable();
        let mut selected = selected;
        selected.sort_unstable();
        assert_eq!(members, selected);
        let mut plan: SecretaryPlan =
            serde_json::from_value(serde_json::to_value(split.input).unwrap()).unwrap();
        plan.mat_by_division.insert(added.id.clone(), 3);
        save_plan(&target, plan).unwrap();
        let after = snapshot(&target);
        let reopened = load(&target).unwrap();
        assert_eq!(reopened.preview.division_count, 3);
        assert_eq!(
            reopened
                .preview
                .divisions
                .iter()
                .find(|d| d.id == added.id)
                .unwrap()
                .mat,
            3
        );
        assert_eq!(
            reopened
                .preview
                .divisions
                .iter()
                .find(|d| d.id == original.id)
                .unwrap()
                .mat,
            1
        );
        assert_eq!(
            reopened
                .preview
                .divisions
                .iter()
                .find(|d| d.id == unaffected.id)
                .unwrap()
                .mat,
            2
        );
        assert_eq!(unrelated(&before).1, unrelated(&after).1);
        assert_eq!(load(&source).unwrap().preview.division_count, 2);
    }

    #[test]
    fn manual_split_merge_and_move_save_and_reopen() {
        let mut input = data(6);
        let first = preview(input.clone()).unwrap();
        let id = first.divisions[0].id.clone();
        input.group_edits.push(GroupEdit::Split {
            source: id.clone(),
            entrants: first.divisions[0].entrants[..2]
                .iter()
                .map(|e| e.id)
                .collect(),
        });
        let split = preview(input.clone()).unwrap();
        assert_eq!(split.division_count, 2);
        let new_id = split
            .divisions
            .iter()
            .find(|d| d.id != id)
            .unwrap()
            .id
            .clone();
        input.group_edits.push(GroupEdit::Move {
            source: id.clone(),
            target: new_id.clone(),
            entrant: split
                .divisions
                .iter()
                .find(|d| d.id == id)
                .unwrap()
                .entrants[0]
                .id,
            allow_override: false,
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("groups.champ");
        let saved = prepare(&path, input.clone()).unwrap();
        assert!(saved.divisions.iter().all(|d| d.athlete_count == 3));
        assert_eq!(load(&path).unwrap().preview.division_count, 2);
        input.group_edits.push(GroupEdit::Merge {
            source: new_id,
            target: id,
            allow_override: false,
        });
        let merged = preview(input).unwrap();
        assert_eq!(merged.division_count, 1);
        assert_eq!(merged.divisions[0].athlete_count, 6);
    }
    #[test]
    fn unassigned_is_visible_and_manual_placement_cannot_bypass_age() {
        let mut input = data(2);
        input.signups.push_str("\nРебёнок\tКлуб\t2025\tМ\t20");
        let summary = preview(input.clone()).unwrap();
        assert_eq!(summary.unassigned.len(), 1);
        assert!(summary.unassigned[0].eligible_group_ids.is_empty());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("incomplete.champ");
        assert!(prepare(&path, input.clone()).is_err());
        assert!(!path.exists());
        input.group_edits.push(GroupEdit::Place {
            participant: summary.unassigned[0].participant,
            target: summary.divisions[0].id.clone(),
        });
        assert_eq!(
            preview(input).unwrap_err(),
            crate::secretary_groups::INELIGIBLE
        );
    }

    #[test]
    fn manual_move_merge_and_late_registration_enforce_target_category() {
        let mut input = data(4);
        input.date = Date::new(2026, 11, 22);
        input.category_rules =
            "Категория\tindividual\tМ\t16\t16\t4 гуп\t4 гуп\tСпарринг\t65".into();
        input
            .signups
            .push_str("\nТяжёлый участник\tКлуб\t2010\tМ\t75");
        let before = preview(input.clone()).unwrap();
        let light = &before.divisions[0];
        let heavy = &before.divisions[1];
        for edit in [
            GroupEdit::Move {
                source: heavy.id.clone(),
                target: light.id.clone(),
                entrant: heavy.entrants[0].id,
                allow_override: false,
            },
            GroupEdit::Merge {
                source: heavy.id.clone(),
                target: light.id.clone(),
                allow_override: false,
            },
        ] {
            let mut edited = input.clone();
            edited.group_edits.push(edit);
            assert_eq!(
                preview(edited).unwrap_err(),
                crate::secretary_groups::INELIGIBLE
            );
        }
        // Explicit Chief Secretary override allows moving/merging across weight or belt classes within the same discipline.
        let mut overridden_move = input.clone();
        overridden_move.group_edits.push(GroupEdit::Move {
            source: heavy.id.clone(),
            target: light.id.clone(),
            entrant: heavy.entrants[0].id,
            allow_override: true,
        });
        let after_move = preview(overridden_move.clone()).unwrap();
        assert_eq!(after_move.divisions.len(), 1);
        assert_eq!(
            after_move
                .divisions
                .iter()
                .find(|d| d.id == light.id)
                .unwrap()
                .entrants
                .len(),
            light.entrants.len() + 1
        );
        // Preparing after moving the sole entrant out of a 1-person division must succeed cleanly.
        let move_dir = tempfile::tempdir().unwrap();
        let move_path = move_dir.path().join("moved_sole_entrant.champ");
        let prepared_after_move = prepare(&move_path, overridden_move).unwrap();
        assert_eq!(prepared_after_move.divisions.len(), 1);
        let mut overridden_merge = input.clone();
        overridden_merge.group_edits.push(GroupEdit::Merge {
            source: heavy.id.clone(),
            target: light.id.clone(),
            allow_override: true,
        });
        let after_merge = preview(overridden_merge).unwrap();
        assert_eq!(after_merge.divisions.len(), 1);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("restricted.champ");
        prepare(&path, input).unwrap();
        for (sex, rank, weight) in [
            ("Ж", "4 гуп", "60"),
            ("М", "3 гуп", "60"),
            ("М", "4 гуп", "75"),
        ] {
            let row = SignupRow {
                full_name: "Новый участник".into(),
                birth_date: "2010-01-01".into(),
                sex: sex.into(),
                tech_qual: rank.into(),
                weight: weight.into(),
                club: "Клуб".into(),
                ..SignupRow::default()
            };
            assert_eq!(
                register_late_entry(&path, light.id.clone(), row, true).unwrap_err(),
                crate::secretary_groups::INELIGIBLE,
            );
        }
        assert_eq!(Store::open(&path).unwrap().load_entries().unwrap().len(), 5);
    }

    #[test]
    fn new_late_registration_is_atomic_and_replays_without_redrawing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("late.champ");
        let first = prepare(&path, data(8)).unwrap();
        let group = first.divisions[0].id.clone();
        let row = SignupRow {
            full_name: "Новый участник".into(),
            birth_date: "2010-02-03".into(),
            sex: "М".into(),
            tech_qual: "4 гуп".into(),
            weight: "60".into(),
            club: "Новый клуб".into(),
            ..SignupRow::default()
        };
        let added = register_late_entry(&path, group.clone(), row.clone(), true).unwrap();
        assert_eq!(added.preview.athlete_count, 9);
        assert_eq!(added.preview.divisions[0].athlete_count, 9);
        assert_eq!(Store::open(&path).unwrap().load_entries().unwrap().len(), 9);
        assert_eq!(
            preview(added.input.clone()).unwrap().divisions[0].athlete_count,
            9
        );
        let before = serde_json::to_value(load(&path).unwrap()).unwrap();
        assert!(register_late_entry(&path, group, row, true).is_err());
        assert_eq!(serde_json::to_value(load(&path).unwrap()).unwrap(), before);
        assert_eq!(Store::open(&path).unwrap().load_entries().unwrap().len(), 9);
    }

    #[test]
    fn imported_on_board_state_refuses_secretary_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("active.champ");
        let first = prepare(&path, data(4)).unwrap();
        let category = &first.divisions[0];
        let number = category
            .matches
            .iter()
            .find(|row| row.can_swap)
            .unwrap()
            .number;
        edit_bracket(
            &path,
            BracketEdit::SwapColors {
                group: category.id.clone(),
                number,
            },
            true,
        )
        .unwrap();
        let mut store = Store::open(&path).unwrap();
        let division = store.list_divisions().unwrap()[0];
        let bout = store
            .load_division(division)
            .unwrap()
            .1
            .unwrap()
            .pending_bouts()[0];
        store
            .save_mat_state(Some(&champ_store::MatState {
                division,
                bout,
                journal_path: "active.jsonl".into(),
                on_board: true,
            }))
            .unwrap();
        let live = load_live_brackets(&path).unwrap();
        assert!(live.preview.divisions[0]
            .matches
            .iter()
            .all(|row| !row.can_swap));
        assert_eq!(
            edit_bracket(
                &path,
                BracketEdit::ThirdPlace {
                    group: first.divisions[0].id.clone(),
                    enabled: true
                },
                true
            )
            .unwrap_err(),
            "secretary.errors.boutOnBoard"
        );
        assert!(!load(&path).unwrap().preview.divisions[0].third_place_match);
        let latest = live.preview.divisions[0].last_swap.as_ref().unwrap();
        assert!(!latest.can_undo);
        assert_eq!(
            edit_bracket(
                &path,
                BracketEdit::UndoSwap {
                    group: category.id.clone(),
                    revision: latest.revision
                },
                true
            )
            .unwrap_err(),
            "secretary.errors.boutOnBoard"
        );
    }

    #[test]
    fn third_place_bout_is_saved_and_counted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bronze.champ");
        let first = prepare(&path, data(4)).unwrap();
        let changed = edit_bracket(
            &path,
            BracketEdit::ThirdPlace {
                group: first.divisions[0].id.clone(),
                enabled: true,
            },
            false,
        )
        .unwrap();
        assert_eq!(changed.preview.bout_count, 4);
        assert!(changed.preview.divisions[0].third_place_match);
        assert!(Store::open(&path)
            .unwrap()
            .load_division(champ_core::DivisionId(1))
            .unwrap()
            .1
            .unwrap()
            .third_place
            .is_some());
    }

    #[test]
    fn saved_late_add_preserves_played_result_and_failed_remove_is_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("played.champ");
        let summary = prepare(&path, data(8)).unwrap();
        let group = summary.divisions[0].id.clone();
        let removed = &summary.divisions[0].entrants[0];
        edit_bracket(
            &path,
            BracketEdit::Remove {
                group: group.clone(),
                entrant: removed.id,
            },
            false,
        )
        .unwrap();
        let mut store = Store::open(&path).unwrap();
        let id = store.list_divisions().unwrap()[0];
        let (division, bracket, _) = store.load_division(id).unwrap();
        let bracket = bracket.unwrap();
        let key = bracket.pending_bouts()[0];
        store
            .record_attempt(
                id,
                key,
                champ_core::Attempt {
                    seq: 1,
                    scores: champ_core::AttemptScores::None,
                    outcome: champ_core::AttemptOutcome::Winner {
                        side: champ_core::Side::Red,
                        method: champ_core::WinMethod::ManualEntry,
                    },
                    duration_seconds: None,
                },
            )
            .unwrap();
        let played = store.load_division(id).unwrap().1.unwrap();
        let decided = played.bouts[&key].clone();
        drop(store);
        let add = BracketEdit::Add {
            group: group.clone(),
            participant: removed.participant,
        };
        assert_eq!(
            edit_bracket(&path, add.clone(), false).unwrap_err(),
            "secretary.errors.alreadyStarted"
        );
        edit_bracket(&path, add, true).unwrap();
        let store = Store::open(&path).unwrap();
        let changed = store.load_division(id).unwrap().1.unwrap();
        assert_eq!(changed.bouts[&key], decided);
        let played_id = played.bout_entrants(key).unwrap().0.unwrap().0;
        let before = load(&path).unwrap();
        assert!(edit_bracket(
            &path,
            BracketEdit::Remove {
                group,
                entrant: played_id
            },
            true
        )
        .is_err());
        assert_eq!(
            serde_json::to_value(load(&path).unwrap()).unwrap(),
            serde_json::to_value(before).unwrap()
        );
        assert_eq!(
            store.load_division(id).unwrap().0.entrants.len(),
            division.entrants.len() + 1
        );
    }

    #[test]
    fn sec09_mandate_clears_document_note_and_persists_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path0 = dir.path().join("mandate_note_0.champ");
        let path1 = dir.path().join("mandate_note_1.champ");
        let path2 = dir.path().join("mandate_note_2.champ");
        let path3 = dir.path().join("mandate_note_3.champ");
        prepare(&path0, data(2)).unwrap();
        let initial = load(&path0).unwrap();
        let id = initial.preview.athletes[0].id;

        mandate(
            &path0,
            &path1,
            &format!("{id}\t\tyes\t\tMissing certificate\tmandate\tyes"),
        )
        .unwrap();
        assert_eq!(
            load(&path1).unwrap().preview.athletes[0]
                .document_note
                .as_deref(),
            Some("Missing certificate")
        );

        // Legacy 3-column TSV omits column 5 -> must preserve existing note.
        mandate(&path1, &path2, &format!("{id}\t\tyes")).unwrap();
        assert_eq!(
            load(&path2).unwrap().preview.athletes[0]
                .document_note
                .as_deref(),
            Some("Missing certificate")
        );

        // Explicit empty column 5 -> must clear note in SQLite.
        mandate(&path2, &path3, &format!("{id}\t\tyes\t\t\tmandate\tyes")).unwrap();
        assert_eq!(
            load(&path3).unwrap().preview.athletes[0].document_note,
            None
        );
    }

    #[test]
    fn sec10_ldj_duplicate_document_and_dob_with_different_name_is_rejected() {
        let mut input = data(1);
        input.signups.clear();
        input.ldj_files = vec![
            champ_core::LdjFile {
                id: champ_core::LdjFileId(1),
                source_name: "a.xlsx".into(),
                region: "Region A".into(),
                rows: vec![champ_core::LdjRow {
                    row_no: 1,
                    document: "RU-01-123456".into(),
                    full_name: "Иванов Иван".into(),
                    sex: "М".into(),
                    birth_date: "10.05.2010".into(),
                    sport_qual: "".into(),
                    tech_qual: "4 гуп".into(),
                    weight: "55".into(),
                    disciplines: vec![(Discipline::Sparring(SparringVariant::Standard), true)],
                    department: "".into(),
                    club: "Club A".into(),
                    coach: "".into(),
                }],
            },
            champ_core::LdjFile {
                id: champ_core::LdjFileId(2),
                source_name: "b.xlsx".into(),
                region: "Region B".into(),
                rows: vec![champ_core::LdjRow {
                    row_no: 1,
                    document: "RU-01-123456 ".into(),
                    full_name: "Петров Пётр".into(),
                    sex: "М".into(),
                    birth_date: "10.05.2010".into(),
                    sport_qual: "".into(),
                    tech_qual: "4 гуп".into(),
                    weight: "55".into(),
                    disciplines: vec![(Discipline::Sparring(SparringVariant::Standard), true)],
                    department: "".into(),
                    club: "Club B".into(),
                    coach: "".into(),
                }],
            },
        ];
        let err = preview(input).unwrap_err();
        assert_eq!(err, "secretary.errors.duplicateDocument");
    }

    #[test]
    fn sec11_supports_3500_signups_and_rejects_above_max_without_creating_file() {
        let make_rows = |count: usize| -> String {
            let mut out = String::with_capacity(count * 36);
            for i in 0..count {
                let sex = if i % 2 == 0 { "М" } else { "Ж" };
                let weight = 45 + (i % 35);
                out.push_str(&format!(
                    "Athlete {i}\tClub {}\t2010\t{sex}\t{weight}\n",
                    i % 50
                ));
            }
            out
        };

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("scale_3500.champ");
        let general_xlsx = dir.path().join("scale_3500_general.xlsx");
        let final_xlsx = dir.path().join("scale_3500_final.xlsx");

        let mut ok_input = data(1);
        ok_input.signups = make_rows(3_500);
        let ok_preview = preview(ok_input.clone()).unwrap();
        assert_eq!(ok_preview.athlete_count, 3_500);
        prepare(&db_path, ok_input).unwrap();
        crate::secretary_protocol::export(&db_path, &general_xlsx, false).unwrap();
        crate::secretary_protocol::export(&db_path, &final_xlsx, true).unwrap();

        let count_protocol_rows = |path: &Path| -> usize {
            use calamine::{open_workbook, Data, Reader, Xlsx};
            let mut book: Xlsx<_> = open_workbook(path).unwrap();
            let range = book.worksheet_range("Протокол").unwrap();
            range
                .rows()
                .filter(|row| match row.first() {
                    Some(Data::Int(n)) => *n >= 1,
                    Some(Data::Float(f)) => *f >= 1.0 && f.fract() == 0.0,
                    Some(Data::String(s)) => s.trim().parse::<u64>().is_ok_and(|n| n >= 1),
                    _ => false,
                })
                .count()
        };
        assert!(count_protocol_rows(&general_xlsx) >= 3_500);
        assert!(count_protocol_rows(&final_xlsx) >= 3_500);

        let mut over_input = data(1);
        over_input.signups = make_rows(MAX_SIGNUPS + 1);
        let target = dir.path().join("over_limit.champ");
        let err = prepare(&target, over_input).unwrap_err();
        assert_eq!(
            err,
            format!(
                "secretary.errors.tooManySignups:{}:{MAX_SIGNUPS}",
                MAX_SIGNUPS + 1
            )
        );
        assert!(!target.exists());
    }
}

fn late_entries(
    division: &Division,
    all: &[(Division, Option<Bracket>, Option<champ_core::ScoredList>)],
    eligibility: &GroupingInput<'_>,
    input: &SecretaryInput,
    names: &BTreeMap<Participant, &str>,
) -> Vec<SecretaryGroupEntrant> {
    names
        .iter()
        .filter_map(|(&participant, &name)| {
            let admitted = match participant {
                Participant::Athlete(id) => input
                    .mandate_by_athlete
                    .get(&id.0)
                    .is_none_or(|m| m.admitted),
                Participant::Team(_) => true,
            };
            let present = all.iter().any(|(d, _, _)| {
                d.mode == division.mode
                    && d.discipline == division.discipline
                    && d.entrants.iter().any(|e| e.participant == participant)
            });
            (!present
                && admitted
                && crate::secretary_groups::eligible_for_division(
                    eligibility,
                    division,
                    participant,
                ))
            .then(|| SecretaryGroupEntrant {
                id: match participant {
                    Participant::Athlete(id) => id.0,
                    Participant::Team(id) => id.0,
                },
                participant,
                name: name.to_owned(),
            })
        })
        .collect()
}
