//! Rows to aggregates and back, and the enum-to-text tables. Nothing here decides anything: every
//! value read is checked by the core's own constructors or reported as `StoreError::Corrupt`.

use std::collections::{BTreeMap, BTreeSet};

use champ_core::{
    Affiliation, AgeGroup, AgeGroupId, AgeRange, AgeRule, AthleteDocument, AthleteEntry, Attempt,
    AttemptOutcome, AutoPlacement, Bout, BoutKey, Bracket, Brigade, BrigadeId, BrigadeMember,
    Category, CategoryId, CategoryScheme, Correction, CorrectionId, CorrectionSource, Date,
    Delegation, DelegationId, Discipline, DisciplineRole, Disqualification, DisqualificationId,
    Division, DivisionEntry, DivisionEntryId, DivisionFormat, DivisionId, DqReason, DqScope,
    DrawMode, EntryField, EntryId, FieldChange, FlRemarkDeduction, Judge, JudgeCategory, JudgeId,
    JudgeRole, LdjFile, LdjFileId, LdjRow, Mat, MatId, MedicalAdmission, MedicalDocType, MedicalId,
    Mode, Outcome, Participant, PlacePoints, Protest, ProtestAthlete, ProtestId, QualRange,
    Qualification, Reporting, RevertedResult, RoundRules, SchemeId, ScoredEntrant, ScoredFormat,
    ScoredList, ScoredRound, ScoredRow, SeparationLevel, Sex, Side, Slot, SparringTieBreak,
    SparringVariant, StandingsOrder, StandingsSettings, StrikeResult, Team, TeamBout,
    TeamExtraBout, TeamId, TeamMatch, TeamMember, TiedThird, TimeOfDay, Timestamp,
    TournamentSettings, TournamentStatus, TulCountChange, TulFormat, TulsPerMeeting, WeighIn,
    WeighInAttempt, WeighInId, Weight, WeightClass, WeightTransferRule, WinMethod,
    MAX_BRACKET_DEPTH,
};
use rusqlite::{params, Connection, OptionalExtension, Params, Row};
use serde_json::{from_str, to_string};

use crate::store::StoreError;

/// `bracket_slot.round` of the third-place slots.
const THIRD_PLACE_ROUND: i64 = -1;

// --- Enum tables ---

pub(crate) trait TextEnum: Sized + 'static {
    /// Every variant: `to_text` matches on the same list, so the compiler keeps it complete.
    #[cfg(test)]
    const ALL: &'static [Self];
    fn to_text(&self) -> &'static str;
    fn from_text(text: &str) -> Option<Self>;
}

macro_rules! text_enum {
    ($ty:ty { $([$($variant:tt)+] => $text:literal,)+ }) => {
        impl TextEnum for $ty {
            #[cfg(test)]
            const ALL: &'static [Self] = &[$($($variant)+,)+];

            fn to_text(&self) -> &'static str {
                match self {
                    $($($variant)+ => $text,)+
                }
            }

            fn from_text(text: &str) -> Option<Self> {
                match text {
                    $($text => Some($($variant)+),)+
                    _ => None,
                }
            }
        }
    };
}

text_enum!(Discipline {
    [Discipline::Sparring(SparringVariant::Standard)] => "sparring_standard",
    [Discipline::Sparring(SparringVariant::FullLight)] => "sparring_full_light",
    [Discipline::Sparring(SparringVariant::LightLow)] => "sparring_light_low",
    [Discipline::Tul] => "tul",
    [Discipline::Traditional] => "traditional",
    [Discipline::Breaking] => "breaking",
    [Discipline::PowerMeter] => "power_meter",
    [Discipline::ChildPower] => "child_power",
    [Discipline::SpecialTechnique] => "special_technique",
});
text_enum!(Sex {
    [Sex::Male] => "male",
    [Sex::Female] => "female",
});
text_enum!(Mode {
    [Mode::Individual] => "individual",
    [Mode::Team] => "team",
    [Mode::Pair] => "pair",
});
text_enum!(AgeRule {
    [AgeRule::ByYear] => "by_year",
    [AgeRule::FullYearsOnDate] => "full_years_on_date",
    [AgeRule::ItfMinusOne] => "itf_minus_one",
});
text_enum!(TournamentStatus {
    [TournamentStatus::AllRussian] => "all_russian",
    [TournamentStatus::Championship] => "championship",
    [TournamentStatus::YouthChampionship] => "youth_championship",
    [TournamentStatus::Interregional] => "interregional",
    [TournamentStatus::Other] => "other",
});
text_enum!(SeparationLevel {
    [SeparationLevel::None] => "none",
    [SeparationLevel::Hierarchy] => "hierarchy",
    [SeparationLevel::Club] => "club",
    [SeparationLevel::Region] => "region",
    [SeparationLevel::ClubAndRegion] => "club_and_region",
    [SeparationLevel::Department] => "department",
    [SeparationLevel::District] => "district",
    [SeparationLevel::Coach] => "coach",
});
text_enum!(DrawMode {
    [DrawMode::Spread] => "spread",
    [DrawMode::Legacy] => "legacy",
});
text_enum!(StandingsOrder {
    [StandingsOrder::Medals] => "medals",
    [StandingsOrder::Points] => "points",
});
text_enum!(WeightTransferRule {
    [WeightTransferRule::ByCorrection] => "by_correction",
    [WeightTransferRule::Forbidden] => "forbidden",
});
text_enum!(FlRemarkDeduction {
    [FlRemarkDeduction::EachTime] => "each_time",
    [FlRemarkDeduction::Once] => "once",
});
text_enum!(TiedThird {
    [TiedThird::ShareTwoBronzes] => "share_two_bronzes",
    [TiedThird::Reround] => "reround",
});
text_enum!(SparringTieBreak {
    [SparringTieBreak::ExtraRoundThenFirstTechnique] => "extra_round_then_first_technique",
    [SparringTieBreak::FirstTechniqueOnly] => "first_technique_only",
});
text_enum!(Reporting {
    [Reporting::Reporting] => "reporting",
    [Reporting::NonReporting] => "non_reporting",
});
text_enum!(TulsPerMeeting {
    [TulsPerMeeting::One] => "one",
    [TulsPerMeeting::Two] => "two",
});
text_enum!(TulFormat {
    [TulFormat::Standard] => "standard",
    [TulFormat::Festival] => "festival",
});
text_enum!(DivisionFormat {
    [DivisionFormat::Bracket] => "bracket",
    [DivisionFormat::ScoredList] => "scored_list",
});
text_enum!(Outcome {
    [Outcome::None] => "none",
    [Outcome::Win] => "win",
    [Outcome::Loss] => "loss",
    [Outcome::Walkover] => "walkover",
    [Outcome::Withdrawn] => "withdrawn",
    [Outcome::Vacant] => "vacant",
});
text_enum!(Side {
    [Side::Red] => "red",
    [Side::Blue] => "blue",
});
text_enum!(WinMethod {
    [WinMethod::JudgesVotes] => "judges_votes",
    [WinMethod::ExtraRound] => "extra_round",
    [WinMethod::FirstTechnique] => "first_technique",
    [WinMethod::OpponentAccumulatedPenalties] => "opponent_accumulated_penalties",
    [WinMethod::OpponentDisqualified] => "opponent_disqualified",
    [WinMethod::OpponentNoShow] => "opponent_no_show",
    [WinMethod::OpponentEquipmentNotReplaced] => "opponent_equipment_not_replaced",
    [WinMethod::OpponentCoachNotReplaced] => "opponent_coach_not_replaced",
    [WinMethod::OpponentMedicalTimeExceeded] => "opponent_medical_time_exceeded",
    [WinMethod::OpponentUnableToContinue] => "opponent_unable_to_continue",
    [WinMethod::InjuredByOpponentFault] => "injured_by_opponent_fault",
    [WinMethod::BothInjuredPointsAtStop] => "both_injured_points_at_stop",
    [WinMethod::BothInjuredBrigadeDecision] => "both_injured_brigade_decision",
    [WinMethod::OpponentRefusedMedicalOrders] => "opponent_refused_medical_orders",
    [WinMethod::OpponentWithdrew] => "opponent_withdrew",
    [WinMethod::OpponentRemovedAtWeighIn] => "opponent_removed_at_weigh_in",
    [WinMethod::TeamVotes] => "team_votes",
    [WinMethod::TeamExtraBout] => "team_extra_bout",
    [WinMethod::ProtestDecision] => "protest_decision",
    [WinMethod::ManualEntry] => "manual_entry",
});
text_enum!(MedicalDocType {
    [MedicalDocType::EntryVisa] => "entry_visa",
    [MedicalDocType::Conclusion1144n] => "conclusion_1144n",
    [MedicalDocType::Form73Certificate] => "form_73_certificate",
});
text_enum!(CorrectionSource {
    [CorrectionSource::MandateCommission] => "mandate_commission",
    [CorrectionSource::Email] => "email",
});
text_enum!(EntryField {
    [EntryField::FullName] => "full_name",
    [EntryField::Sex] => "sex",
    [EntryField::BirthDate] => "birth_date",
    [EntryField::SportRank] => "sport_rank",
    [EntryField::TechQual] => "tech_qual",
    [EntryField::TulQual] => "tul_qual",
    [EntryField::Weight] => "weight",
    [EntryField::WeightText] => "weight_text",
    [EntryField::District] => "district",
    [EntryField::Region] => "region",
    [EntryField::Department] => "department",
    [EntryField::Club] => "club",
    [EntryField::Federation] => "federation",
    [EntryField::City] => "city",
    [EntryField::Coach] => "coach",
    [EntryField::Disciplines] => "disciplines",
    [EntryField::Document] => "document",
});
text_enum!(DqReason {
    [DqReason::AccumulatedPenalties] => "accumulated_penalties",
    [DqReason::OtherT38] => "other_t38",
    [DqReason::NoShow] => "no_show",
    [DqReason::EquipmentNotReplaced] => "equipment_not_replaced",
    [DqReason::CoachNotReplaced] => "coach_not_replaced",
    [DqReason::RefusedMedicalOrders] => "refused_medical_orders",
    [DqReason::InsultedOfficials] => "insulted_officials",
    [DqReason::ConcussionOrUnconscious] => "concussion_or_unconscious",
    [DqReason::WithdrewInProtest] => "withdrew_in_protest",
    [DqReason::ProtestDecision] => "protest_decision",
});
text_enum!(DqScope {
    [DqScope::Bout] => "bout",
    [DqScope::Discipline] => "discipline",
    [DqScope::Tournament] => "tournament",
});
text_enum!(JudgeRole {
    [JudgeRole::Chair] => "chair",
    [JudgeRole::ChairAssistant] => "chair_assistant",
    [JudgeRole::CentralReferee] => "central_referee",
    [JudgeRole::SideJudge] => "side_judge",
    [JudgeRole::FormChecker] => "form_checker",
    [JudgeRole::ItSpecialist] => "it_specialist",
});

// --- Column helpers ---

fn corrupt(column: &str) -> StoreError {
    StoreError::Corrupt(format!("bad value in column {column}"))
}

fn enum_col<T: TextEnum>(row: &Row, column: &str) -> Result<T, StoreError> {
    let text: String = row.get(column)?;
    T::from_text(&text).ok_or_else(|| corrupt(column))
}

fn opt_enum_col<T: TextEnum>(row: &Row, column: &str) -> Result<Option<T>, StoreError> {
    row.get::<_, Option<String>>(column)?
        .map(|text| T::from_text(&text).ok_or_else(|| corrupt(column)))
        .transpose()
}

/// The parser's message can quote the value, which may be personal data, so it is dropped.
fn parse_json<T: serde::de::DeserializeOwned>(text: &str, column: &str) -> Result<T, StoreError> {
    from_str(text).map_err(|_| corrupt(column))
}

fn json_col<T: serde::de::DeserializeOwned>(row: &Row, column: &str) -> Result<T, StoreError> {
    let text: String = row.get(column)?;
    parse_json(&text, column)
}

fn opt_json_col<T: serde::de::DeserializeOwned>(
    row: &Row,
    column: &str,
) -> Result<Option<T>, StoreError> {
    row.get::<_, Option<String>>(column)?
        .map(|text| parse_json(&text, column))
        .transpose()
}

fn opt_json<T: serde::Serialize>(value: Option<&T>) -> Result<Option<String>, StoreError> {
    value.map(|v| Ok(to_string(v)?)).transpose()
}

fn format_date(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year, d.month, d.day)
}

fn parse_two_digits(text: &str) -> Option<u8> {
    (text.len() == 2).then(|| text.parse().ok()).flatten()
}

fn parse_date(text: &str) -> Option<Date> {
    let mut parts = text.rsplitn(3, '-');
    let day = parse_two_digits(parts.next()?)?;
    let month = parse_two_digits(parts.next()?)?;
    let year = parts.next()?.parse().ok()?;
    Date::new(year, month, day)
}

fn date_col(row: &Row, column: &str) -> Result<Date, StoreError> {
    let text: String = row.get(column)?;
    parse_date(&text).ok_or_else(|| corrupt(column))
}

fn opt_date_col(row: &Row, column: &str) -> Result<Option<Date>, StoreError> {
    row.get::<_, Option<String>>(column)?
        .map(|text| parse_date(&text).ok_or_else(|| corrupt(column)))
        .transpose()
}

fn format_timestamp(t: Timestamp) -> String {
    format!(
        "{}T{:02}:{:02}",
        format_date(t.date),
        t.time.hour,
        t.time.minute
    )
}

fn parse_timestamp(text: &str) -> Option<Timestamp> {
    let (date, time) = text.split_once('T')?;
    let (hour, minute) = time.split_once(':')?;
    Some(Timestamp {
        date: parse_date(date)?,
        time: TimeOfDay::new(parse_two_digits(hour)?, parse_two_digits(minute)?)?,
    })
}

fn timestamp_col(row: &Row, column: &str) -> Result<Timestamp, StoreError> {
    let text: String = row.get(column)?;
    parse_timestamp(&text).ok_or_else(|| corrupt(column))
}

fn opt_timestamp_col(row: &Row, column: &str) -> Result<Option<Timestamp>, StoreError> {
    row.get::<_, Option<String>>(column)?
        .map(|text| parse_timestamp(&text).ok_or_else(|| corrupt(column)))
        .transpose()
}

fn qual_col(row: &Row, column: &str) -> Result<Option<Qualification>, StoreError> {
    row.get::<_, Option<u8>>(column)?
        .map(|index| Qualification::from_index(index).ok_or_else(|| corrupt(column)))
        .transpose()
}

fn weight_col(row: &Row, column: &str) -> Result<Option<Weight>, StoreError> {
    Ok(row.get::<_, Option<u32>>(column)?.map(Weight::grams))
}

fn qual_index(q: Option<Qualification>) -> Option<u8> {
    q.map(Qualification::index)
}

fn grams(w: Option<Weight>) -> Option<u32> {
    w.map(Weight::as_grams)
}

fn qual_range_col(row: &Row) -> Result<QualRange, StoreError> {
    Ok(QualRange {
        from: qual_col(row, "qual_from")?,
        to: qual_col(row, "qual_to")?,
    })
}

fn opt_qual_range_col(row: &Row) -> Result<Option<QualRange>, StoreError> {
    if row.get("has_qual")? {
        qual_range_col(row).map(Some)
    } else {
        Ok(None)
    }
}

fn opt_weight_class_col(row: &Row) -> Result<Option<WeightClass>, StoreError> {
    if row.get("has_weight")? {
        Ok(Some(WeightClass {
            over: weight_col(row, "weight_over_g")?,
            upto: weight_col(row, "weight_upto_g")?,
        }))
    } else {
        Ok(None)
    }
}

fn opt_age_col(row: &Row) -> Result<Option<AgeRange>, StoreError> {
    let Some(from) = row.get("age_from")? else {
        return Ok(None);
    };
    Ok(Some(AgeRange {
        from,
        to: row.get("age_to")?,
    }))
}

fn round_rules_col(row: &Row) -> Result<Option<RoundRules>, StoreError> {
    let Some(tie_break) = opt_enum_col(row, "tie_break")? else {
        return Ok(None);
    };
    Ok(Some(RoundRules {
        round_seconds: row.get("round_seconds")?,
        break_seconds: row.get("break_seconds")?,
        rounds: row.get("rounds")?,
        tie_break,
    }))
}

fn affiliation_col(row: &Row) -> Result<Affiliation, StoreError> {
    Ok(Affiliation {
        federation: row.get("federation")?,
        district: row.get("district")?,
        region: row.get("region")?,
        department: row.get("department")?,
        club: row.get("club")?,
        city: row.get("city")?,
        coach: row.get("coach")?,
    })
}

pub(crate) fn format_bout_key(key: BoutKey) -> String {
    match key {
        BoutKey::Main { round, pair } => format!("{round}:{pair}"),
        BoutKey::ThirdPlace => "third".to_string(),
    }
}

pub(crate) fn bout_key_col(row: &Row, column: &str) -> Result<BoutKey, StoreError> {
    let text: String = row.get(column)?;
    if text == "third" {
        return Ok(BoutKey::ThirdPlace);
    }
    text.split_once(':')
        .and_then(|(round, pair)| {
            Some(BoutKey::Main {
                round: round.parse().ok()?,
                pair: pair.parse().ok()?,
            })
        })
        .ok_or_else(|| corrupt(column))
}

fn opt_bout_key_col(row: &Row, column: &str) -> Result<Option<BoutKey>, StoreError> {
    if row.get::<_, Option<String>>(column)?.is_none() {
        return Ok(None);
    }
    bout_key_col(row, column).map(Some)
}

/// Runs a query and maps every row; the mapper may run further queries.
fn collect<T>(
    c: &Connection,
    sql: &str,
    params: impl Params,
    mut from_row: impl FnMut(&Row) -> Result<T, StoreError>,
) -> Result<Vec<T>, StoreError> {
    let mut statement = c.prepare_cached(sql)?;
    let mut rows = statement.query(params)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(from_row(row)?);
    }
    Ok(out)
}

fn disciplines_col(
    c: &Connection,
    sql: &str,
    owner: i64,
) -> Result<BTreeSet<Discipline>, StoreError> {
    Ok(collect(c, sql, [owner], |row| enum_col(row, "discipline"))?
        .into_iter()
        .collect())
}

// --- Settings ---

pub(crate) fn write_settings(c: &Connection, s: &TournamentSettings) -> Result<(), StoreError> {
    c.execute_batch("DELETE FROM tournament_power_event; DELETE FROM standings_points;")?;
    c.execute(
        "INSERT OR REPLACE INTO tournament (id, name, place, start_date, end_date, status,
             age_rule, scheme_id, separation, draw_mode, standings_order, standings_level,
             medal_min_entrants, count_festival_medals, team_absent_penalty, weigh_in_tolerance_g,
             weight_transfer, fl_remark_deduction, tied_third, power_format_json)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
             ?19)",
        params![
            s.name,
            s.place,
            format_date(s.start_date),
            format_date(s.end_date),
            s.status.to_text(),
            s.age_rule.to_text(),
            s.scheme_id.0,
            s.separation.to_text(),
            s.draw_mode.to_text(),
            s.standings.order.to_text(),
            s.standings.level.to_text(),
            s.standings.medal_min_entrants,
            s.standings.count_festival_medals,
            s.team_absent_penalty,
            s.weigh_in_tolerance.as_grams(),
            s.weight_transfer.to_text(),
            s.fl_remark_deduction.to_text(),
            s.tied_third.to_text(),
            to_string(&s.power_format)?,
        ],
    )?;
    for (pos, discipline) in (0i64..).zip(s.power_events.iter()) {
        c.execute(
            "INSERT INTO tournament_power_event (discipline, pos) VALUES (?1, ?2)",
            params![discipline.to_text(), pos],
        )?;
    }
    for (pos, entry) in (0i64..).zip(s.standings.points.iter()) {
        c.execute(
            "INSERT INTO standings_points (place, points, pos) VALUES (?1, ?2, ?3)",
            params![entry.place, entry.points, pos],
        )?;
    }
    Ok(())
}

pub(crate) fn read_settings(c: &Connection) -> Result<TournamentSettings, StoreError> {
    let points = collect(
        c,
        "SELECT place, points FROM standings_points ORDER BY pos",
        [],
        |row| {
            Ok(PlacePoints {
                place: row.get("place")?,
                points: row.get("points")?,
            })
        },
    )?;
    let power_events = collect(
        c,
        "SELECT discipline FROM tournament_power_event ORDER BY pos",
        [],
        |row| enum_col(row, "discipline"),
    )?;
    let mut settings = collect(c, "SELECT * FROM tournament WHERE id = 1", [], |row| {
        Ok(TournamentSettings {
            name: row.get("name")?,
            place: row.get("place")?,
            start_date: date_col(row, "start_date")?,
            end_date: date_col(row, "end_date")?,
            status: enum_col(row, "status")?,
            age_rule: enum_col(row, "age_rule")?,
            scheme_id: SchemeId(row.get("scheme_id")?),
            separation: enum_col(row, "separation")?,
            draw_mode: enum_col(row, "draw_mode")?,
            standings: StandingsSettings {
                order: enum_col(row, "standings_order")?,
                points: points.clone(),
                medal_min_entrants: row.get("medal_min_entrants")?,
                level: enum_col(row, "standings_level")?,
                count_festival_medals: row.get("count_festival_medals")?,
            },
            team_absent_penalty: row.get("team_absent_penalty")?,
            weigh_in_tolerance: Weight::grams(row.get("weigh_in_tolerance_g")?),
            weight_transfer: enum_col(row, "weight_transfer")?,
            fl_remark_deduction: enum_col(row, "fl_remark_deduction")?,
            tied_third: enum_col(row, "tied_third")?,
            power_events: power_events.clone(),
            power_format: json_col(row, "power_format_json")?,
        })
    })?;
    settings
        .pop()
        .ok_or_else(|| StoreError::NotFound("tournament settings".to_string()))
}

// --- Scheme ---

pub(crate) fn write_scheme(c: &Connection, s: &CategoryScheme) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO category_scheme (id, name) VALUES (?1, ?2)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name",
        params![s.id.0, s.name],
    )?;
    c.execute("DELETE FROM age_group WHERE scheme_id = ?1", [s.id.0])?;
    for (pos, g) in (0i64..).zip(s.age_groups.iter()) {
        let rules = g.round_rules.as_ref();
        c.execute(
            "INSERT INTO age_group (id, scheme_id, mode, name, sex, age_from, age_to,
                 round_seconds, break_seconds, rounds, tie_break, seq, pos)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                g.id.0,
                s.id.0,
                g.mode.to_text(),
                g.name,
                g.sex.to_text(),
                g.age.from,
                g.age.to,
                rules.map(|r| r.round_seconds),
                rules.map(|r| r.break_seconds),
                rules.map(|r| r.rounds),
                rules.map(|r| r.tie_break.to_text()),
                g.seq,
                pos,
            ],
        )?;
        for (pos, category) in (0i64..).zip(g.categories.iter()) {
            write_category(c, g.id, category, pos)?;
        }
    }
    Ok(())
}

fn write_category(
    c: &Connection,
    group: AgeGroupId,
    category: &Category,
    pos: i64,
) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO category (id, age_group_id, discipline, qual_from, qual_to, has_weight,
             weight_over_g, weight_upto_g, reporting, tuls_per_meeting, tul_format,
             scored_format_json, power_event, seq, pos)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            category.id.0,
            group.0,
            category.discipline.to_text(),
            qual_index(category.qual.from),
            qual_index(category.qual.to),
            category.weight.is_some(),
            grams(category.weight.and_then(|w| w.over)),
            grams(category.weight.and_then(|w| w.upto)),
            category.reporting.to_text(),
            category.tuls_per_meeting.to_text(),
            category.tul_format.to_text(),
            opt_json(category.scored_format.as_ref())?,
            category.power_event,
            category.seq,
            pos,
        ],
    )?;
    Ok(())
}

pub(crate) fn read_scheme(c: &Connection, id: SchemeId) -> Result<CategoryScheme, StoreError> {
    let mut names = collect(
        c,
        "SELECT name FROM category_scheme WHERE id = ?1",
        [id.0],
        |row| Ok(row.get::<_, String>("name")?),
    )?;
    let name = names
        .pop()
        .ok_or_else(|| StoreError::NotFound(format!("scheme {}", id.0)))?;
    let age_groups = collect(
        c,
        "SELECT * FROM age_group WHERE scheme_id = ?1 ORDER BY pos",
        [id.0],
        |row| {
            let group = AgeGroupId(row.get("id")?);
            Ok(AgeGroup {
                id: group,
                mode: enum_col(row, "mode")?,
                name: row.get("name")?,
                sex: enum_col(row, "sex")?,
                age: AgeRange {
                    from: row.get("age_from")?,
                    to: row.get("age_to")?,
                },
                round_rules: round_rules_col(row)?,
                seq: row.get("seq")?,
                categories: read_categories(c, group)?,
            })
        },
    )?;
    Ok(CategoryScheme {
        id,
        name,
        age_groups,
    })
}

fn read_categories(c: &Connection, group: AgeGroupId) -> Result<Vec<Category>, StoreError> {
    collect(
        c,
        "SELECT * FROM category WHERE age_group_id = ?1 ORDER BY pos",
        [group.0],
        |row| {
            Ok(Category {
                id: CategoryId(row.get("id")?),
                discipline: enum_col(row, "discipline")?,
                qual: qual_range_col(row)?,
                weight: opt_weight_class_col(row)?,
                seq: row.get("seq")?,
                reporting: enum_col(row, "reporting")?,
                tuls_per_meeting: enum_col(row, "tuls_per_meeting")?,
                tul_format: enum_col(row, "tul_format")?,
                scored_format: opt_json_col(row, "scored_format_json")?,
                power_event: row.get("power_event")?,
            })
        },
    )
}

// --- Delegations, entries, teams ---

pub(crate) fn write_delegations(c: &Connection, list: &[Delegation]) -> Result<(), StoreError> {
    c.execute("DELETE FROM delegation", [])?;
    for (pos, d) in (0i64..).zip(list.iter()) {
        let a = &d.affiliation;
        c.execute(
            "INSERT INTO delegation (id, name, district, region, department, club, city, coach, pos, federation)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                d.id.0,
                d.name,
                a.district,
                a.region,
                a.department,
                a.club,
                a.city,
                a.coach,
                pos,
                a.federation
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn read_delegations(c: &Connection) -> Result<Vec<Delegation>, StoreError> {
    collect(c, "SELECT * FROM delegation ORDER BY pos", [], |row| {
        Ok(Delegation {
            id: DelegationId(row.get("id")?),
            name: row.get("name")?,
            affiliation: affiliation_col(row)?,
        })
    })
}

pub(crate) fn write_entries(c: &Connection, list: &[AthleteEntry]) -> Result<(), StoreError> {
    c.execute("DELETE FROM athlete_entry", [])?;
    for (pos, e) in (0i64..).zip(list.iter()) {
        let a = &e.affiliation;
        let (document_kind, document_number) = match &e.document {
            None => (None, None),
            Some(AthleteDocument::Pending) => (Some("pending"), None),
            Some(AthleteDocument::Numbered(number)) => (Some("numbered"), Some(number.as_str())),
        };
        c.execute(
            "INSERT INTO athlete_entry (id, delegation_id, full_name, sex, birth_date, sport_rank,
                 tech_qual, tul_qual, weight_g, weight_text, district, region, department, club,
                 city, coach, is_judge, document_kind, document_number, source_file_id, pos, federation)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                 ?18, ?19, ?20, ?21, ?22)",
            params![
                e.id.0,
                e.delegation_id.0,
                e.full_name,
                e.sex.to_text(),
                e.birth_date.map(format_date),
                e.sport_rank,
                qual_index(e.tech_qual),
                qual_index(e.tul_qual),
                grams(e.weight),
                e.weight_text,
                a.district,
                a.region,
                a.department,
                a.club,
                a.city,
                a.coach,
                e.is_judge,
                document_kind,
                document_number,
                e.source_file.map(|f| f.0),
                pos,
                a.federation,
            ],
        )?;
        for discipline in &e.disciplines {
            c.execute(
                "INSERT INTO entry_discipline (entry_id, discipline) VALUES (?1, ?2)",
                params![e.id.0, discipline.to_text()],
            )?;
        }
    }
    Ok(())
}

fn document_col(row: &Row) -> Result<Option<AthleteDocument>, StoreError> {
    let kind: Option<String> = row.get("document_kind")?;
    match kind.as_deref() {
        None => Ok(None),
        Some("pending") => Ok(Some(AthleteDocument::Pending)),
        Some("numbered") => row
            .get::<_, Option<String>>("document_number")?
            .map(|number| Some(AthleteDocument::Numbered(number)))
            .ok_or_else(|| corrupt("document_number")),
        Some(_) => Err(corrupt("document_kind")),
    }
}

pub(crate) fn read_entries(c: &Connection) -> Result<Vec<AthleteEntry>, StoreError> {
    collect(c, "SELECT * FROM athlete_entry ORDER BY pos", [], |row| {
        let id: i64 = row.get("id")?;
        Ok(AthleteEntry {
            id: EntryId(id),
            delegation_id: DelegationId(row.get("delegation_id")?),
            full_name: row.get("full_name")?,
            sex: enum_col(row, "sex")?,
            birth_date: opt_date_col(row, "birth_date")?,
            sport_rank: row.get("sport_rank")?,
            tech_qual: qual_col(row, "tech_qual")?,
            tul_qual: qual_col(row, "tul_qual")?,
            weight: weight_col(row, "weight_g")?,
            weight_text: row.get("weight_text")?,
            affiliation: affiliation_col(row)?,
            is_judge: row.get("is_judge")?,
            document: document_col(row)?,
            source_file: row.get::<_, Option<i64>>("source_file_id")?.map(LdjFileId),
            disciplines: disciplines_col(
                c,
                "SELECT discipline FROM entry_discipline WHERE entry_id = ?1",
                id,
            )?,
        })
    })
}

pub(crate) fn write_teams(c: &Connection, list: &[Team]) -> Result<(), StoreError> {
    c.execute("DELETE FROM team", [])?;
    for (pos, t) in (0i64..).zip(list.iter()) {
        let a = &t.affiliation;
        c.execute(
            "INSERT INTO team (id, delegation_id, mode, name, sex, age_from, age_to, has_qual,
                 qual_from, qual_to, district, region, department, club, city, coach, pos, federation)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                t.id.0,
                t.delegation_id.0,
                t.mode.to_text(),
                t.name,
                t.sex.map(|s| s.to_text()),
                t.age.map(|r| r.from),
                t.age.and_then(|r| r.to),
                t.qual.is_some(),
                qual_index(t.qual.and_then(|q| q.from)),
                qual_index(t.qual.and_then(|q| q.to)),
                a.district,
                a.region,
                a.department,
                a.club,
                a.city,
                a.coach,
                pos,
                a.federation,
            ],
        )?;
        for discipline in &t.disciplines {
            c.execute(
                "INSERT INTO team_discipline (team_id, discipline) VALUES (?1, ?2)",
                params![t.id.0, discipline.to_text()],
            )?;
        }
        for (seq, m) in (0i64..).zip(t.members.iter()) {
            c.execute(
                "INSERT INTO team_member (team_id, entry_id, is_captain, is_reserve, seq)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![t.id.0, m.entry_id.0, m.is_captain, m.is_reserve, seq],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn read_teams(c: &Connection) -> Result<Vec<Team>, StoreError> {
    collect(c, "SELECT * FROM team ORDER BY pos", [], |row| {
        let id: i64 = row.get("id")?;
        Ok(Team {
            id: TeamId(id),
            delegation_id: DelegationId(row.get("delegation_id")?),
            mode: enum_col(row, "mode")?,
            name: row.get("name")?,
            sex: opt_enum_col(row, "sex")?,
            age: opt_age_col(row)?,
            qual: opt_qual_range_col(row)?,
            disciplines: disciplines_col(
                c,
                "SELECT discipline FROM team_discipline WHERE team_id = ?1",
                id,
            )?,
            members: collect(
                c,
                "SELECT * FROM team_member WHERE team_id = ?1 ORDER BY seq",
                [id],
                |row| {
                    Ok(TeamMember {
                        entry_id: EntryId(row.get("entry_id")?),
                        is_captain: row.get("is_captain")?,
                        is_reserve: row.get("is_reserve")?,
                    })
                },
            )?,
            affiliation: affiliation_col(row)?,
        })
    })
}

// --- Division ---

pub(crate) fn write_bout_format(c: &Connection, d: &Division) -> Result<(), StoreError> {
    if d.discipline == Discipline::PowerMeter {
        let format = d
            .scored_format
            .as_ref()
            .filter(|f| {
                (1..=5).contains(&f.strikes)
                    && (f.strike_names.is_empty() || f.strike_names.len() == usize::from(f.strikes))
            })
            .ok_or_else(|| StoreError::Corrupt("power meter scored_format".into()))?;
        // The performance order and round rows are independent of the strike count.
        // Recheck the live list inside the same transaction as the secretary document.
        let list = read_scored(c, d.id)?
            .ok_or_else(|| StoreError::NotFound("power meter scored list".into()))?;
        if list.closed
            || list.rounds.len() != 1
            || list.entrants.iter().any(|entry| entry.withdrawn)
            || list.rows.iter().any(|row| !row.strikes.is_empty())
        {
            return Err(StoreError::DivisionAlreadyStarted);
        }
        if c.execute(
            "UPDATE division SET scored_format_json = ?2 WHERE id = ?1 AND discipline = 'power_meter'",
            params![d.id.0, to_string(format)?],
        )? != 1
        {
            return Err(StoreError::NotFound("power meter category".into()));
        }
        c.execute(
            "UPDATE scored_list SET strikes = ?2, strike_names_json = ?3 WHERE division_id = ?1",
            params![d.id.0, format.strikes, to_string(&format.strike_names)?],
        )?;
        return Ok(());
    }
    let rules = d.round_rules.as_ref();
    let count = c.execute(
        "UPDATE division SET round_seconds = ?2, break_seconds = ?3,
         rounds = ?4, tie_break = ?5, tuls_per_meeting = ?6, stage_format_json = ?7 WHERE id = ?1",
        params![
            d.id.0,
            rules.map(|r| r.round_seconds),
            rules.map(|r| r.break_seconds),
            rules.map(|r| r.rounds),
            rules.map(|r| r.tie_break.to_text()),
            d.tuls_per_meeting.to_text(),
            opt_json(d.stage_format.as_ref())?,
        ],
    )?;
    if count == 0 {
        return Err(StoreError::NotFound("category for bout settings".into()));
    }
    Ok(())
}

/// An upsert, not a replace: `mat_id` is not in the aggregate and has to stay (ruling P18).
pub(crate) fn write_division(c: &Connection, d: &Division) -> Result<(), StoreError> {
    let rules = d.round_rules.as_ref();
    c.execute(
        "INSERT INTO division (id, name, source_category_id, mode, discipline, sex, age_from,
             age_to, has_qual, qual_from, qual_to, has_weight, weight_over_g, weight_upto_g,
             round_seconds, break_seconds, rounds, tie_break, format, reporting, tuls_per_meeting,
             tul_format, scored_format_json, third_place_match, seq, code, stage_format_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
             ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)
         ON CONFLICT (id) DO UPDATE SET
             name = excluded.name,
             code = excluded.code,
             source_category_id = excluded.source_category_id,
             mode = excluded.mode,
             discipline = excluded.discipline,
             sex = excluded.sex,
             age_from = excluded.age_from,
             age_to = excluded.age_to,
             has_qual = excluded.has_qual,
             qual_from = excluded.qual_from,
             qual_to = excluded.qual_to,
             has_weight = excluded.has_weight,
             weight_over_g = excluded.weight_over_g,
             weight_upto_g = excluded.weight_upto_g,
             round_seconds = excluded.round_seconds,
             break_seconds = excluded.break_seconds,
             rounds = excluded.rounds,
             tie_break = excluded.tie_break,
             format = excluded.format,
             reporting = excluded.reporting,
             tuls_per_meeting = excluded.tuls_per_meeting,
             stage_format_json = excluded.stage_format_json,
             tul_format = excluded.tul_format,
             scored_format_json = excluded.scored_format_json,
             third_place_match = excluded.third_place_match,
             seq = excluded.seq",
        params![
            d.id.0,
            d.name,
            d.source_category.map(|id| id.0),
            d.mode.to_text(),
            d.discipline.to_text(),
            d.sex.map(|s| s.to_text()),
            d.age.map(|r| r.from),
            d.age.and_then(|r| r.to),
            d.qual.is_some(),
            qual_index(d.qual.and_then(|q| q.from)),
            qual_index(d.qual.and_then(|q| q.to)),
            d.weight.is_some(),
            grams(d.weight.and_then(|w| w.over)),
            grams(d.weight.and_then(|w| w.upto)),
            rules.map(|r| r.round_seconds),
            rules.map(|r| r.break_seconds),
            rules.map(|r| r.rounds),
            rules.map(|r| r.tie_break.to_text()),
            d.format.to_text(),
            d.reporting.to_text(),
            d.tuls_per_meeting.to_text(),
            d.tul_format.to_text(),
            opt_json(d.scored_format.as_ref())?,
            d.third_place_match,
            d.seq,
            d.code,
            opt_json(d.stage_format.as_ref())?,
        ],
    )?;
    c.execute(
        "DELETE FROM division_entry WHERE division_id = ?1",
        [d.id.0],
    )?;
    for (pos, entrant) in (0i64..).zip(d.entrants.iter()) {
        let (kind, participant) = match entrant.participant {
            Participant::Athlete(id) => ("athlete", id.0),
            Participant::Team(id) => ("team", id.0),
        };
        c.execute(
            "INSERT INTO division_entry (id, division_id, participant_kind, participant_id,
                 draw_number, pos)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                entrant.id.0,
                d.id.0,
                kind,
                participant,
                entrant.draw_number,
                pos
            ],
        )?;
    }
    Ok(())
}

fn participant_col(row: &Row) -> Result<Participant, StoreError> {
    let id: i64 = row.get("participant_id")?;
    match row.get::<_, String>("participant_kind")?.as_str() {
        "athlete" => Ok(Participant::Athlete(EntryId(id))),
        "team" => Ok(Participant::Team(TeamId(id))),
        _ => Err(corrupt("participant_kind")),
    }
}

pub(crate) fn read_division(c: &Connection, id: DivisionId) -> Result<Division, StoreError> {
    let entrants = collect(
        c,
        "SELECT * FROM division_entry WHERE division_id = ?1 ORDER BY pos",
        [id.0],
        |row| {
            Ok(DivisionEntry {
                id: DivisionEntryId(row.get("id")?),
                participant: participant_col(row)?,
                draw_number: row.get("draw_number")?,
            })
        },
    )?;
    let mut found = collect(c, "SELECT * FROM division WHERE id = ?1", [id.0], |row| {
        Ok(Division {
            id,
            code: row.get("code")?,
            name: row.get("name")?,
            source_category: row
                .get::<_, Option<i64>>("source_category_id")?
                .map(CategoryId),
            mode: enum_col(row, "mode")?,
            discipline: enum_col(row, "discipline")?,
            sex: opt_enum_col(row, "sex")?,
            age: opt_age_col(row)?,
            qual: opt_qual_range_col(row)?,
            weight: opt_weight_class_col(row)?,
            round_rules: round_rules_col(row)?,
            format: enum_col(row, "format")?,
            reporting: enum_col(row, "reporting")?,
            tuls_per_meeting: enum_col(row, "tuls_per_meeting")?,
            tul_format: enum_col(row, "tul_format")?,
            scored_format: opt_json_col(row, "scored_format_json")?,
            // Read-only previews of pre-v6 files do not run migrations.
            stage_format: if row.as_ref().column_index("stage_format_json").is_ok() {
                opt_json_col(row, "stage_format_json")?
            } else {
                None
            },
            third_place_match: row.get("third_place_match")?,
            entrants: entrants.clone(),
            seq: row.get("seq")?,
        })
    })?;
    found
        .pop()
        .ok_or_else(|| StoreError::NotFound(format!("division {}", id.0)))
}

pub(crate) fn read_division_ids(c: &Connection) -> Result<Vec<DivisionId>, StoreError> {
    collect(c, "SELECT id FROM division ORDER BY id", [], |row| {
        Ok(DivisionId(row.get("id")?))
    })
}

// --- Bracket ---

/// Replaces every bracket row of the division; `None` leaves it without one.
pub(crate) fn write_bracket(
    c: &Connection,
    id: DivisionId,
    bracket: Option<&Bracket>,
) -> Result<(), StoreError> {
    c.execute("DELETE FROM bracket WHERE division_id = ?1", [id.0])?;
    let Some(b) = bracket else {
        return Ok(());
    };
    if b.depth > MAX_BRACKET_DEPTH {
        return Err(corrupt("bracket.depth"));
    }
    c.execute(
        "INSERT INTO bracket (division_id, depth, third_place, festival_json)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            id.0,
            b.depth,
            b.third_place.is_some(),
            opt_json(b.festival.as_ref())?,
        ],
    )?;
    write_slots(c, id, b)?;
    for change in &b.tul_changes {
        c.execute(
            "INSERT INTO bracket_tul_change (division_id, seq, scope_json, count, \"at\", by_name,
                 note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id.0,
                change.seq,
                to_string(&change.scope)?,
                change.count.to_text(),
                format_timestamp(change.at),
                change.by,
                change.note,
            ],
        )?;
    }
    for bout in b.bouts.values() {
        write_bout(c, id, bout)?;
    }
    Ok(())
}

/// An empty slot has no row. A kept withdraw method lives on the entrant's `Withdrawn` slot (ruling
/// P13); one with no such slot has nowhere to go and is refused rather than lost. An entrant the
/// division does not hold is refused too: its medal and its disqualifications would be lost (ruling
/// P48).
fn write_slots(c: &Connection, id: DivisionId, b: &Bracket) -> Result<(), StoreError> {
    let main = b.slots.iter().zip(0i64..).flat_map(|(slots, round)| {
        slots
            .iter()
            .zip(0i64..)
            .map(move |(slot, position)| (round, position, slot))
    });
    let third = b
        .third_place
        .iter()
        .flatten()
        .zip(0i64..)
        .map(|(slot, position)| (THIRD_PLACE_ROUND, position, slot));
    let entries: BTreeSet<i64> = collect(
        c,
        "SELECT id FROM division_entry WHERE division_id = ?1",
        [id.0],
        |row| Ok(row.get("id")?),
    )?
    .into_iter()
    .collect();
    let mut unplaced: BTreeSet<DivisionEntryId> = b.withdraw_methods.keys().copied().collect();
    for (round, position, slot) in main.chain(third) {
        if slot.entrant.is_none() && slot.outcome == Outcome::None {
            continue;
        }
        if slot.entrant.is_some_and(|e| !entries.contains(&e.0)) {
            return Err(corrupt("bracket_slot.division_entry_id"));
        }
        let method = slot
            .entrant
            .filter(|_| slot.outcome == Outcome::Withdrawn)
            .and_then(|entrant| {
                unplaced.remove(&entrant);
                b.withdraw_methods.get(&entrant)
            });
        c.execute(
            "INSERT INTO bracket_slot (division_id, round, position, division_entry_id, outcome,
                 withdraw_method)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id.0,
                round,
                position,
                slot.entrant.map(|e| e.0),
                slot.outcome.to_text(),
                method.map(|m| m.to_text()),
            ],
        )?;
    }
    if unplaced.is_empty() {
        Ok(())
    } else {
        Err(StoreError::Corrupt(
            "a withdraw method without a withdrawn slot".to_string(),
        ))
    }
}

fn write_bout(c: &Connection, id: DivisionId, bout: &Bout) -> Result<(), StoreError> {
    let key = format_bout_key(bout.key);
    c.execute(
        "INSERT INTO bout (division_id, \"key\", number, winner, tuls_required, planned_tuls_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            id.0,
            key,
            bout.number,
            bout.winner.map(|s| s.to_text()),
            bout.tuls_required.map(|t| t.to_text()),
            to_string(&bout.planned_tuls)?,
        ],
    )?;
    for attempt in &bout.attempts {
        let (kind, side, method) = match attempt.outcome {
            AttemptOutcome::Winner { side, method } => {
                ("winner", Some(side.to_text()), Some(method.to_text()))
            }
            AttemptOutcome::Tie => ("tie", None, None),
            AttemptOutcome::Continues => ("continues", None, None),
        };
        c.execute(
            "INSERT INTO bout_attempt (division_id, bout_key, seq, scores_json, outcome_kind,
                 outcome_side, outcome_method, duration_seconds)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id.0,
                key,
                attempt.seq,
                to_string(&attempt.scores)?,
                kind,
                side,
                method,
                attempt.duration_seconds,
            ],
        )?;
    }
    if let Some(team) = &bout.team {
        write_team_match(c, id, &key, team)?;
    }
    for (seq, reverted) in (0i64..).zip(bout.reverted.iter()) {
        c.execute(
            "INSERT INTO bout_reverted (division_id, bout_key, seq, cause_json, snapshot_json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id.0,
                key,
                seq,
                to_string(&reverted.cause)?,
                to_string(&(&reverted.attempts, &reverted.team, &reverted.winner))?,
            ],
        )?;
    }
    Ok(())
}

fn write_team_match(
    c: &Connection,
    id: DivisionId,
    key: &str,
    team: &TeamMatch,
) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO team_match (division_id, bout_key, coin_winner, first_out, red_absent,
             blue_absent, absent_penalty)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id.0,
            key,
            team.coin_winner.map(|s| s.to_text()),
            team.first_out.map(|s| s.to_text()),
            team.red_absent,
            team.blue_absent,
            team.absent_penalty,
        ],
    )?;
    for bout in &team.bouts {
        c.execute(
            "INSERT INTO team_bout (division_id, bout_key, seq, red_fighter, blue_fighter,
                 result_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id.0,
                key,
                bout.seq,
                bout.red_fighter.map(|f| f.0),
                bout.blue_fighter.map(|f| f.0),
                to_string(&bout.result)?,
            ],
        )?;
    }
    for extra in &team.extra {
        c.execute(
            "INSERT INTO team_extra_bout (division_id, bout_key, seq, red_fighter, blue_fighter,
                 result_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id.0,
                key,
                extra.seq,
                extra.red_fighter.0,
                extra.blue_fighter.0,
                to_string(&extra.result)?,
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn read_bracket(c: &Connection, id: DivisionId) -> Result<Option<Bracket>, StoreError> {
    let header = c
        .query_row(
            "SELECT depth, third_place, festival_json FROM bracket WHERE division_id = ?1",
            [id.0],
            |row| {
                Ok((
                    row.get::<_, u8>("depth")?,
                    row.get::<_, bool>("third_place")?,
                    row.get::<_, Option<String>>("festival_json")?,
                ))
            },
        )
        .optional()?;
    let Some((depth, third_place, festival)) = header else {
        return Ok(None);
    };
    if depth > MAX_BRACKET_DEPTH {
        return Err(corrupt("bracket.depth"));
    }
    let mut bracket = Bracket::empty(depth);
    let empty = || Slot {
        entrant: None,
        outcome: Outcome::None,
    };
    bracket.third_place = third_place.then(|| [empty(), empty()]);
    bracket.festival = festival
        .map(|text| parse_json(&text, "festival_json"))
        .transpose()?;
    read_slots(c, id, &mut bracket)?;
    bracket.tul_changes = collect(
        c,
        "SELECT * FROM bracket_tul_change WHERE division_id = ?1 ORDER BY seq",
        [id.0],
        |row| {
            let at: String = row.get("at")?;
            Ok(TulCountChange {
                seq: row.get("seq")?,
                scope: json_col(row, "scope_json")?,
                count: enum_col(row, "count")?,
                at: parse_timestamp(&at).ok_or_else(|| corrupt("at"))?,
                by: row.get("by_name")?,
                note: row.get("note")?,
            })
        },
    )?;
    bracket.bouts = read_bouts(c, id)?;
    Ok(Some(bracket))
}

fn read_slots(c: &Connection, id: DivisionId, bracket: &mut Bracket) -> Result<(), StoreError> {
    let rows = collect(
        c,
        "SELECT * FROM bracket_slot WHERE division_id = ?1",
        [id.0],
        |row| {
            let slot = Slot {
                entrant: row
                    .get::<_, Option<i64>>("division_entry_id")?
                    .map(DivisionEntryId),
                outcome: enum_col(row, "outcome")?,
            };
            Ok((
                row.get::<_, i64>("round")?,
                row.get::<_, i64>("position")?,
                slot,
                opt_enum_col::<WinMethod>(row, "withdraw_method")?,
            ))
        },
    )?;
    for (round, position, slot, method) in rows {
        if let Some(method) = method {
            let entrant = slot.entrant.ok_or_else(|| corrupt("withdraw_method"))?;
            bracket.withdraw_methods.insert(entrant, method);
        }
        let place = usize::try_from(position).ok().and_then(|position| {
            if round == THIRD_PLACE_ROUND {
                bracket.third_place.as_mut()?.get_mut(position)
            } else {
                let round = usize::try_from(round).ok()?;
                bracket.slots.get_mut(round)?.get_mut(position)
            }
        });
        *place.ok_or_else(|| corrupt("bracket_slot.position"))? = slot;
    }
    Ok(())
}

fn read_bouts(c: &Connection, id: DivisionId) -> Result<BTreeMap<BoutKey, Bout>, StoreError> {
    let bouts = collect(
        c,
        "SELECT * FROM bout WHERE division_id = ?1",
        [id.0],
        |row| {
            let key = bout_key_col(row, "key")?;
            let text = format_bout_key(key);
            Ok(Bout {
                key,
                number: row.get("number")?,
                attempts: read_attempts(c, id, &text)?,
                team: read_team_match(c, id, &text)?,
                winner: opt_enum_col(row, "winner")?,
                reverted: read_reverted(c, id, &text)?,
                tuls_required: opt_enum_col(row, "tuls_required")?,
                planned_tuls: json_col(row, "planned_tuls_json")?,
            })
        },
    )?;
    Ok(bouts.into_iter().map(|bout| (bout.key, bout)).collect())
}

fn read_attempts(c: &Connection, id: DivisionId, key: &str) -> Result<Vec<Attempt>, StoreError> {
    collect(
        c,
        "SELECT * FROM bout_attempt WHERE division_id = ?1 AND bout_key = ?2 ORDER BY seq",
        params![id.0, key],
        |row| {
            let outcome = match row.get::<_, String>("outcome_kind")?.as_str() {
                "winner" => AttemptOutcome::Winner {
                    side: enum_col(row, "outcome_side")?,
                    method: enum_col(row, "outcome_method")?,
                },
                "tie" => AttemptOutcome::Tie,
                "continues" => AttemptOutcome::Continues,
                _ => return Err(corrupt("outcome_kind")),
            };
            Ok(Attempt {
                seq: row.get("seq")?,
                scores: json_col(row, "scores_json")?,
                outcome,
                duration_seconds: row.get("duration_seconds")?,
            })
        },
    )
}

fn read_team_match(
    c: &Connection,
    id: DivisionId,
    key: &str,
) -> Result<Option<TeamMatch>, StoreError> {
    let mut found = collect(
        c,
        "SELECT * FROM team_match WHERE division_id = ?1 AND bout_key = ?2",
        params![id.0, key],
        |row| {
            Ok(TeamMatch {
                coin_winner: opt_enum_col(row, "coin_winner")?,
                first_out: opt_enum_col(row, "first_out")?,
                red_absent: row.get("red_absent")?,
                blue_absent: row.get("blue_absent")?,
                absent_penalty: row.get("absent_penalty")?,
                bouts: collect(
                    c,
                    "SELECT * FROM team_bout WHERE division_id = ?1 AND bout_key = ?2 ORDER BY seq",
                    params![id.0, key],
                    |row| {
                        Ok(TeamBout {
                            seq: row.get("seq")?,
                            red_fighter: row.get::<_, Option<i64>>("red_fighter")?.map(EntryId),
                            blue_fighter: row.get::<_, Option<i64>>("blue_fighter")?.map(EntryId),
                            result: json_col(row, "result_json")?,
                        })
                    },
                )?,
                extra: collect(
                    c,
                    "SELECT * FROM team_extra_bout WHERE division_id = ?1 AND bout_key = ?2
                     ORDER BY seq",
                    params![id.0, key],
                    |row| {
                        Ok(TeamExtraBout {
                            seq: row.get("seq")?,
                            red_fighter: EntryId(row.get("red_fighter")?),
                            blue_fighter: EntryId(row.get("blue_fighter")?),
                            result: json_col(row, "result_json")?,
                        })
                    },
                )?,
            })
        },
    )?;
    Ok(found.pop())
}

fn read_reverted(
    c: &Connection,
    id: DivisionId,
    key: &str,
) -> Result<Vec<RevertedResult>, StoreError> {
    collect(
        c,
        "SELECT * FROM bout_reverted WHERE division_id = ?1 AND bout_key = ?2 ORDER BY seq",
        params![id.0, key],
        |row| {
            let (attempts, team, winner) = json_col(row, "snapshot_json")?;
            Ok(RevertedResult {
                attempts,
                team,
                winner,
                cause: json_col(row, "cause_json")?,
            })
        },
    )
}

// --- Scored list ---

/// Replaces every scored row of the division; `None` leaves it without a list.
pub(crate) fn write_scored(
    c: &Connection,
    id: DivisionId,
    list: Option<&ScoredList>,
) -> Result<(), StoreError> {
    c.execute("DELETE FROM scored_list WHERE division_id = ?1", [id.0])?;
    let Some(l) = list else {
        return Ok(());
    };
    c.execute(
        "INSERT INTO scored_list (division_id, strikes, strike_names_json, tied_third, closed)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id.0,
            l.format.strikes,
            to_string(&l.format.strike_names)?,
            l.tied_third.to_text(),
            l.closed,
        ],
    )?;
    for (pos, entrant) in (0i64..).zip(l.entrants.iter()) {
        c.execute(
            "INSERT INTO scored_entrant (division_entry_id, division_id, perf_order, withdrawn, pos)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![entrant.id.0, id.0, entrant.order, entrant.withdrawn, pos],
        )?;
    }
    for round in &l.rounds {
        c.execute(
            "INSERT INTO scored_round (division_id, round_no, contested_place, basis_json,
                 target_boards, participants_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id.0,
                round.round_no,
                round.contested_place,
                opt_json(round.basis.as_ref())?,
                round.target_boards,
                to_string(&round.participants)?,
            ],
        )?;
    }
    for (pos, row) in (0i64..).zip(l.rows.iter()) {
        c.execute(
            "INSERT INTO scored_row (division_id, round_no, division_entry_id, place_before, pos)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id.0, row.round_no, row.entrant.0, row.place_before, pos],
        )?;
        for (strike_no, result) in &row.strikes {
            let (kind, points) = match result {
                StrikeResult::Points(points) => ("points", Some(*points)),
                StrikeResult::Refused => ("refused", None),
                StrikeResult::Void => ("void", None),
            };
            c.execute(
                "INSERT INTO scored_strike (division_id, round_no, division_entry_id, strike_no,
                     kind, points)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id.0, row.round_no, row.entrant.0, strike_no, kind, points],
            )?;
        }
    }
    Ok(())
}

fn strike_col(row: &Row) -> Result<StrikeResult, StoreError> {
    match row.get::<_, String>("kind")?.as_str() {
        "points" => row
            .get::<_, Option<u32>>("points")?
            .map(StrikeResult::Points)
            .ok_or_else(|| corrupt("points")),
        "refused" => Ok(StrikeResult::Refused),
        "void" => Ok(StrikeResult::Void),
        _ => Err(corrupt("kind")),
    }
}

pub(crate) fn read_scored(
    c: &Connection,
    id: DivisionId,
) -> Result<Option<ScoredList>, StoreError> {
    let header = c
        .query_row(
            "SELECT strikes, strike_names_json, tied_third, closed
             FROM scored_list WHERE division_id = ?1",
            [id.0],
            |row| {
                Ok((
                    row.get::<_, u8>("strikes")?,
                    row.get::<_, String>("strike_names_json")?,
                    row.get::<_, String>("tied_third")?,
                    row.get::<_, bool>("closed")?,
                ))
            },
        )
        .optional()?;
    let Some((strikes, strike_names, tied_third, closed)) = header else {
        return Ok(None);
    };
    let entrants = collect(
        c,
        "SELECT * FROM scored_entrant WHERE division_id = ?1 ORDER BY pos",
        [id.0],
        |row| {
            Ok(ScoredEntrant {
                id: DivisionEntryId(row.get("division_entry_id")?),
                order: row.get("perf_order")?,
                withdrawn: row.get("withdrawn")?,
            })
        },
    )?;
    let rounds = collect(
        c,
        "SELECT * FROM scored_round WHERE division_id = ?1 ORDER BY round_no",
        [id.0],
        |row| {
            Ok(ScoredRound {
                round_no: row.get("round_no")?,
                contested_place: row.get("contested_place")?,
                basis: opt_json_col(row, "basis_json")?,
                target_boards: row.get("target_boards")?,
                participants: json_col(row, "participants_json")?,
            })
        },
    )?;
    let rows = collect(
        c,
        "SELECT * FROM scored_row WHERE division_id = ?1 ORDER BY pos",
        [id.0],
        |row| {
            let round_no: u16 = row.get("round_no")?;
            let entrant: i64 = row.get("division_entry_id")?;
            let strikes = collect(
                c,
                "SELECT * FROM scored_strike
                 WHERE division_id = ?1 AND round_no = ?2 AND division_entry_id = ?3",
                params![id.0, round_no, entrant],
                |row| Ok((row.get::<_, u8>("strike_no")?, strike_col(row)?)),
            )?;
            Ok(ScoredRow {
                entrant: DivisionEntryId(entrant),
                round_no,
                place_before: row.get("place_before")?,
                strikes: strikes.into_iter().collect(),
            })
        },
    )?;
    Ok(Some(ScoredList {
        format: ScoredFormat {
            strikes,
            strike_names: parse_json(&strike_names, "strike_names_json")?,
        },
        tied_third: TiedThird::from_text(&tied_third).ok_or_else(|| corrupt("tied_third"))?,
        closed,
        entrants,
        rounds,
        rows,
    }))
}

// --- Weigh-in and medical admission ---

/// An upsert: the attempts are replaced, nothing else points at the row.
pub(crate) fn write_weigh_in(c: &Connection, w: &WeighIn) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO weigh_in (id, entry_id, division_id, removed) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (id) DO UPDATE SET
             entry_id = excluded.entry_id,
             division_id = excluded.division_id,
             removed = excluded.removed",
        params![w.id.0, w.entry_id.0, w.division_id.0, w.removed],
    )?;
    c.execute(
        "DELETE FROM weigh_in_attempt WHERE weigh_in_id = ?1",
        [w.id.0],
    )?;
    for attempt in &w.attempts {
        c.execute(
            "INSERT INTO weigh_in_attempt (weigh_in_id, \"no\", \"at\", weight_g)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                w.id.0,
                attempt.no,
                format_timestamp(attempt.at),
                attempt.weight.as_grams(),
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn read_weigh_ins(c: &Connection) -> Result<Vec<WeighIn>, StoreError> {
    collect(c, "SELECT * FROM weigh_in ORDER BY id", [], |row| {
        let id: i64 = row.get("id")?;
        Ok(WeighIn {
            id: WeighInId(id),
            entry_id: EntryId(row.get("entry_id")?),
            division_id: DivisionId(row.get("division_id")?),
            attempts: collect(
                c,
                "SELECT * FROM weigh_in_attempt WHERE weigh_in_id = ?1 ORDER BY \"no\"",
                [id],
                |row| {
                    Ok(WeighInAttempt {
                        no: row.get("no")?,
                        at: timestamp_col(row, "at")?,
                        weight: Weight::grams(row.get("weight_g")?),
                    })
                },
            )?,
            removed: row.get("removed")?,
        })
    })
}

pub(crate) fn write_medical(c: &Connection, m: &MedicalAdmission) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO medical_admission (id, entry_id, doc_type, issue_date, term_months, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET
             entry_id = excluded.entry_id,
             doc_type = excluded.doc_type,
             issue_date = excluded.issue_date,
             term_months = excluded.term_months,
             note = excluded.note",
        params![
            m.id.0,
            m.entry_id.0,
            m.doc_type.to_text(),
            format_date(m.issue_date),
            m.term_months,
            m.note,
        ],
    )?;
    Ok(())
}

pub(crate) fn read_medical(c: &Connection) -> Result<Vec<MedicalAdmission>, StoreError> {
    collect(
        c,
        "SELECT * FROM medical_admission ORDER BY id",
        [],
        |row| {
            Ok(MedicalAdmission {
                id: MedicalId(row.get("id")?),
                entry_id: EntryId(row.get("entry_id")?),
                doc_type: enum_col(row, "doc_type")?,
                issue_date: date_col(row, "issue_date")?,
                term_months: row.get("term_months")?,
                note: row.get("note")?,
            })
        },
    )
}

// --- Corrections ---

/// A plain insert: the journal has no update, so a repeated id fails.
pub(crate) fn insert_correction(c: &Connection, r: &Correction) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO entry_correction (id, entry_id, \"at\", source, paid, requested_by, note,
             impact_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            r.id.0,
            r.entry_id.0,
            format_timestamp(r.at),
            r.source.to_text(),
            r.paid,
            r.requested_by,
            r.note,
            to_string(&r.impact)?,
        ],
    )?;
    for (seq, change) in (0i64..).zip(r.changes.iter()) {
        c.execute(
            "INSERT INTO entry_correction_change (correction_id, seq, field, before_value,
                 after_value)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                r.id.0,
                seq,
                change.field.to_text(),
                change.before,
                change.after
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn read_corrections(c: &Connection) -> Result<Vec<Correction>, StoreError> {
    collect(c, "SELECT * FROM entry_correction ORDER BY id", [], |row| {
        let id: i64 = row.get("id")?;
        Ok(Correction {
            id: CorrectionId(id),
            entry_id: EntryId(row.get("entry_id")?),
            at: timestamp_col(row, "at")?,
            source: enum_col(row, "source")?,
            paid: row.get("paid")?,
            requested_by: row.get("requested_by")?,
            note: row.get("note")?,
            changes: collect(
                c,
                "SELECT * FROM entry_correction_change WHERE correction_id = ?1 ORDER BY seq",
                [id],
                |row| {
                    Ok(FieldChange {
                        field: enum_col(row, "field")?,
                        before: row.get("before_value")?,
                        after: row.get("after_value")?,
                    })
                },
            )?,
            impact: json_col(row, "impact_json")?,
        })
    })
}

// --- Protests ---

pub(crate) fn write_protest(c: &Connection, p: &Protest) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO protest (id, division_id, bout_key, match_ended_at, filed_at, region_or_club,
             coach_name, category_number, discipline_text, dojang, chair_name, content,
             coach_signed, fee_paid, ruling_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT (id) DO UPDATE SET
             division_id = excluded.division_id,
             bout_key = excluded.bout_key,
             match_ended_at = excluded.match_ended_at,
             filed_at = excluded.filed_at,
             region_or_club = excluded.region_or_club,
             coach_name = excluded.coach_name,
             category_number = excluded.category_number,
             discipline_text = excluded.discipline_text,
             dojang = excluded.dojang,
             chair_name = excluded.chair_name,
             content = excluded.content,
             coach_signed = excluded.coach_signed,
             fee_paid = excluded.fee_paid,
             ruling_json = excluded.ruling_json",
        params![
            p.id.0,
            p.division_id.0,
            p.bout.map(format_bout_key),
            p.match_ended_at.map(format_timestamp),
            format_timestamp(p.filed_at),
            p.region_or_club,
            p.coach_name,
            p.category_number,
            p.discipline_text,
            p.dojang,
            p.chair_name,
            p.content,
            p.coach_signed,
            p.fee_paid,
            opt_json(p.ruling.as_ref())?,
        ],
    )?;
    c.execute(
        "DELETE FROM protest_athlete WHERE protest_id = ?1",
        [p.id.0],
    )?;
    for (seq, athlete) in (0i64..).zip(p.athletes.iter()) {
        c.execute(
            "INSERT INTO protest_athlete (protest_id, seq, full_name, region_or_club)
             VALUES (?1, ?2, ?3, ?4)",
            params![p.id.0, seq, athlete.full_name, athlete.region_or_club],
        )?;
    }
    Ok(())
}

fn protest_col(c: &Connection, row: &Row) -> Result<Protest, StoreError> {
    let id: i64 = row.get("id")?;
    Ok(Protest {
        id: ProtestId(id),
        division_id: DivisionId(row.get("division_id")?),
        bout: opt_bout_key_col(row, "bout_key")?,
        match_ended_at: opt_timestamp_col(row, "match_ended_at")?,
        filed_at: timestamp_col(row, "filed_at")?,
        region_or_club: row.get("region_or_club")?,
        coach_name: row.get("coach_name")?,
        athletes: collect(
            c,
            "SELECT * FROM protest_athlete WHERE protest_id = ?1 ORDER BY seq",
            [id],
            |row| {
                Ok(ProtestAthlete {
                    full_name: row.get("full_name")?,
                    region_or_club: row.get("region_or_club")?,
                })
            },
        )?,
        category_number: row.get("category_number")?,
        discipline_text: row.get("discipline_text")?,
        dojang: row.get("dojang")?,
        chair_name: row.get("chair_name")?,
        content: row.get("content")?,
        coach_signed: row.get("coach_signed")?,
        fee_paid: row.get("fee_paid")?,
        ruling: opt_json_col(row, "ruling_json")?,
    })
}

pub(crate) fn read_protests(c: &Connection) -> Result<Vec<Protest>, StoreError> {
    collect(c, "SELECT * FROM protest ORDER BY id", [], |row| {
        protest_col(c, row)
    })
}

pub(crate) fn read_protest(c: &Connection, id: ProtestId) -> Result<Option<Protest>, StoreError> {
    Ok(
        collect(c, "SELECT * FROM protest WHERE id = ?1", [id.0], |row| {
            protest_col(c, row)
        })?
        .pop(),
    )
}

// --- Disqualifications ---

/// A plain insert: the journal has no update. The store looks for the id first, so a repeated one
/// does not get here.
pub(crate) fn insert_disqualification(
    c: &Connection,
    dq: &Disqualification,
) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO disqualification (id, entry_id, reason, scope, origin_division_id,
             origin_bout_key, \"at\", note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            dq.id.0,
            dq.participant.0,
            dq.reason.to_text(),
            dq.scope.to_text(),
            dq.origin.map(|(division, _)| division.0),
            dq.origin.map(|(_, key)| format_bout_key(key)),
            dq.at.map(format_timestamp),
            dq.note,
        ],
    )?;
    Ok(())
}

fn disqualification_row(row: &Row) -> Result<Disqualification, StoreError> {
    let division: Option<i64> = row.get("origin_division_id")?;
    let origin = match (division, opt_bout_key_col(row, "origin_bout_key")?) {
        (Some(division), Some(key)) => Some((DivisionId(division), key)),
        (None, None) => None,
        _ => return Err(corrupt("origin_division_id")),
    };
    Ok(Disqualification {
        id: DisqualificationId(row.get("id")?),
        participant: EntryId(row.get("entry_id")?),
        reason: enum_col(row, "reason")?,
        scope: enum_col(row, "scope")?,
        origin,
        at: opt_timestamp_col(row, "at")?,
        note: row.get("note")?,
    })
}

pub(crate) fn read_disqualifications(c: &Connection) -> Result<Vec<Disqualification>, StoreError> {
    collect(
        c,
        "SELECT * FROM disqualification ORDER BY id",
        [],
        disqualification_row,
    )
}

pub(crate) fn read_disqualification(
    c: &Connection,
    id: DisqualificationId,
) -> Result<Option<Disqualification>, StoreError> {
    let rows = collect(
        c,
        "SELECT * FROM disqualification WHERE id = ?1",
        [id.0],
        disqualification_row,
    )?;
    Ok(rows.into_iter().next())
}

pub(crate) fn write_auto_placements(
    c: &Connection,
    list: &[AutoPlacement],
) -> Result<(), StoreError> {
    c.execute("DELETE FROM auto_placement", [])?;
    for p in list {
        let (kind, id) = match p.participant {
            Participant::Athlete(id) => ("athlete", id.0),
            Participant::Team(id) => ("team", id.0),
        };
        c.execute(
            "INSERT INTO auto_placement (participant_kind, participant_id, mode, discipline,
                 chosen_category_id, candidates_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                kind,
                id,
                p.mode.to_text(),
                p.discipline.to_text(),
                p.chosen.0,
                to_string(&p.candidates)?
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn read_auto_placements(c: &Connection) -> Result<Vec<AutoPlacement>, StoreError> {
    collect(
        c,
        "SELECT * FROM auto_placement ORDER BY rowid",
        [],
        |row| {
            let candidates: String = row.get("candidates_json")?;
            Ok(AutoPlacement {
                participant: participant_col(row)?,
                mode: enum_col(row, "mode")?,
                discipline: enum_col(row, "discipline")?,
                chosen: CategoryId(row.get("chosen_category_id")?),
                candidates: parse_json(&candidates, "candidates_json")?,
            })
        },
    )
}

// --- Mats, judges, brigades ---

/// Updates in place and removes only the mats no longer listed: a blanket delete would clear
/// `mat_id` of every division and brigade through `ON DELETE SET NULL`.
pub(crate) fn write_mats(c: &Connection, list: &[Mat]) -> Result<(), StoreError> {
    let stored = collect(c, "SELECT id FROM mat", [], |row| Ok(MatId(row.get("id")?)))?;
    for id in stored {
        if !list.iter().any(|m| m.id == id) {
            c.execute("DELETE FROM mat WHERE id = ?1", [id.0])?;
        }
    }
    for m in list {
        c.execute(
            "INSERT INTO mat (id, name, seq) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, seq = excluded.seq",
            params![m.id.0, m.name, m.seq],
        )?;
    }
    Ok(())
}

pub(crate) fn read_mats(c: &Connection) -> Result<Vec<Mat>, StoreError> {
    collect(c, "SELECT * FROM mat ORDER BY seq, id", [], |row| {
        Ok(Mat {
            id: MatId(row.get("id")?),
            name: row.get("name")?,
            seq: row.get("seq")?,
        })
    })
}

const OTHER_CATEGORY_PREFIX: &str = "other:";

fn format_judge_category(category: &JudgeCategory) -> String {
    match category {
        JudgeCategory::ItfA => "itf_a".to_string(),
        JudgeCategory::ItfB => "itf_b".to_string(),
        JudgeCategory::ItfIt => "itf_it".to_string(),
        JudgeCategory::AllRussian => "all_russian".to_string(),
        JudgeCategory::First => "first".to_string(),
        JudgeCategory::Other(text) => format!("{OTHER_CATEGORY_PREFIX}{text}"),
    }
}

fn parse_judge_category(text: &str) -> Option<JudgeCategory> {
    match text {
        "itf_a" => Some(JudgeCategory::ItfA),
        "itf_b" => Some(JudgeCategory::ItfB),
        "itf_it" => Some(JudgeCategory::ItfIt),
        "all_russian" => Some(JudgeCategory::AllRussian),
        "first" => Some(JudgeCategory::First),
        _ => text
            .strip_prefix(OTHER_CATEGORY_PREFIX)
            .map(|rest| JudgeCategory::Other(rest.to_string())),
    }
}

pub(crate) fn write_judges(c: &Connection, list: &[Judge]) -> Result<(), StoreError> {
    c.execute("DELETE FROM judge", [])?;
    for j in list {
        c.execute(
            "INSERT INTO judge (id, full_name, category, category_expires, region, club, qual,
                 assessment)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                j.id.0,
                j.full_name,
                j.category.as_ref().map(format_judge_category),
                j.category_expires.map(format_date),
                j.region,
                j.club,
                qual_index(j.qual),
                j.assessment,
            ],
        )?;
        for role in &j.roles {
            c.execute(
                "INSERT INTO judge_discipline_role (judge_id, discipline, role)
                 VALUES (?1, ?2, ?3)",
                params![j.id.0, role.discipline.to_text(), role.role.to_text()],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn read_judges(c: &Connection) -> Result<Vec<Judge>, StoreError> {
    collect(c, "SELECT * FROM judge ORDER BY id", [], |row| {
        let id: i64 = row.get("id")?;
        Ok(Judge {
            id: JudgeId(id),
            full_name: row.get("full_name")?,
            category: row
                .get::<_, Option<String>>("category")?
                .map(|text| parse_judge_category(&text).ok_or_else(|| corrupt("category")))
                .transpose()?,
            category_expires: opt_date_col(row, "category_expires")?,
            region: row.get("region")?,
            club: row.get("club")?,
            qual: qual_col(row, "qual")?,
            roles: collect(
                c,
                "SELECT * FROM judge_discipline_role WHERE judge_id = ?1 ORDER BY rowid",
                [id],
                |row| {
                    Ok(DisciplineRole {
                        discipline: enum_col(row, "discipline")?,
                        role: enum_col(row, "role")?,
                    })
                },
            )?,
            assessment: row.get("assessment")?,
        })
    })
}

pub(crate) fn write_brigades(c: &Connection, list: &[Brigade]) -> Result<(), StoreError> {
    c.execute("DELETE FROM brigade", [])?;
    for b in list {
        c.execute(
            "INSERT INTO brigade (id, name, mat_id, discipline) VALUES (?1, ?2, ?3, ?4)",
            params![
                b.id.0,
                b.name,
                b.mat_id.map(|m| m.0),
                b.discipline.to_text()
            ],
        )?;
        for member in &b.members {
            c.execute(
                "INSERT INTO brigade_member (brigade_id, judge_id, role, seat)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    b.id.0,
                    member.judge_id.0,
                    member.role.to_text(),
                    member.seat
                ],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn read_brigades(c: &Connection) -> Result<Vec<Brigade>, StoreError> {
    collect(c, "SELECT * FROM brigade ORDER BY id", [], |row| {
        let id: i64 = row.get("id")?;
        Ok(Brigade {
            id: BrigadeId(id),
            name: row.get("name")?,
            mat_id: row.get::<_, Option<i64>>("mat_id")?.map(MatId),
            discipline: enum_col(row, "discipline")?,
            members: collect(
                c,
                "SELECT * FROM brigade_member WHERE brigade_id = ?1 ORDER BY rowid",
                [id],
                |row| {
                    Ok(BrigadeMember {
                        judge_id: JudgeId(row.get("judge_id")?),
                        role: enum_col(row, "role")?,
                        seat: row.get("seat")?,
                    })
                },
            )?,
        })
    })
}

// --- LDJ files ---

pub(crate) fn write_ldj_files(c: &Connection, list: &[LdjFile]) -> Result<(), StoreError> {
    c.execute("DELETE FROM ldj_file", [])?;
    for f in list {
        c.execute(
            "INSERT INTO ldj_file (id, source_name, region) VALUES (?1, ?2, ?3)",
            params![f.id.0, f.source_name, f.region],
        )?;
        for r in &f.rows {
            c.execute(
                "INSERT INTO ldj_row (file_id, row_no, document, full_name, sex, birth_date,
                     sport_qual, tech_qual, weight, disciplines_json, department, club, coach)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    f.id.0,
                    r.row_no,
                    r.document,
                    r.full_name,
                    r.sex,
                    r.birth_date,
                    r.sport_qual,
                    r.tech_qual,
                    r.weight,
                    to_string(&r.disciplines)?,
                    r.department,
                    r.club,
                    r.coach,
                ],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn read_ldj_files(c: &Connection) -> Result<Vec<LdjFile>, StoreError> {
    collect(c, "SELECT * FROM ldj_file ORDER BY id", [], |row| {
        let id: i64 = row.get("id")?;
        Ok(LdjFile {
            id: LdjFileId(id),
            source_name: row.get("source_name")?,
            region: row.get("region")?,
            rows: collect(
                c,
                "SELECT * FROM ldj_row WHERE file_id = ?1 ORDER BY row_no",
                [id],
                |row| {
                    Ok(LdjRow {
                        row_no: row.get("row_no")?,
                        document: row.get("document")?,
                        full_name: row.get("full_name")?,
                        sex: row.get("sex")?,
                        birth_date: row.get("birth_date")?,
                        sport_qual: row.get("sport_qual")?,
                        tech_qual: row.get("tech_qual")?,
                        weight: row.get("weight")?,
                        disciplines: json_col(row, "disciplines_json")?,
                        department: row.get("department")?,
                        club: row.get("club")?,
                        coach: row.get("coach")?,
                    })
                },
            )?,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_variant_round_trips<T: TextEnum + PartialEq + std::fmt::Debug>() {
        for variant in T::ALL {
            let text = variant.to_text();
            assert_eq!(T::from_text(text).as_ref(), Some(variant));
            assert!(
                text.chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_'),
                "{text}"
            );
        }
        assert_eq!(T::from_text("no_such_value"), None);
    }

    /// The correction journal writes disciplines by the same names as this table.
    #[test]
    fn correction_text_names_disciplines_as_the_store_does() {
        for discipline in Discipline::ALL {
            let before = AthleteEntry {
                id: EntryId(1),
                delegation_id: champ_core::DelegationId(1),
                full_name: String::new(),
                sex: Sex::Male,
                birth_date: None,
                sport_rank: None,
                tech_qual: None,
                tul_qual: None,
                weight: None,
                weight_text: String::new(),
                affiliation: champ_core::Affiliation::default(),
                is_judge: false,
                document: None,
                source_file: None,
                disciplines: BTreeSet::new(),
            };
            let after = AthleteEntry {
                disciplines: BTreeSet::from([*discipline]),
                ..before.clone()
            };
            let changes = champ_core::diff_entry(&before, &after);
            assert_eq!(changes[0].after, discipline.to_text());
        }
    }

    #[test]
    fn enum_tables_round_trip_every_variant() {
        every_variant_round_trips::<Discipline>();
        every_variant_round_trips::<Sex>();
        every_variant_round_trips::<Mode>();
        every_variant_round_trips::<AgeRule>();
        every_variant_round_trips::<TournamentStatus>();
        every_variant_round_trips::<SeparationLevel>();
        every_variant_round_trips::<DrawMode>();
        every_variant_round_trips::<StandingsOrder>();
        every_variant_round_trips::<WeightTransferRule>();
        every_variant_round_trips::<FlRemarkDeduction>();
        every_variant_round_trips::<TiedThird>();
        every_variant_round_trips::<SparringTieBreak>();
        every_variant_round_trips::<Reporting>();
        every_variant_round_trips::<TulsPerMeeting>();
        every_variant_round_trips::<TulFormat>();
        every_variant_round_trips::<DivisionFormat>();
        every_variant_round_trips::<Outcome>();
        every_variant_round_trips::<Side>();
        every_variant_round_trips::<WinMethod>();
        every_variant_round_trips::<MedicalDocType>();
        every_variant_round_trips::<CorrectionSource>();
        every_variant_round_trips::<EntryField>();
        every_variant_round_trips::<DqReason>();
        every_variant_round_trips::<DqScope>();
        every_variant_round_trips::<JudgeRole>();
    }

    #[test]
    fn judge_categories_read_back() {
        for category in [
            JudgeCategory::ItfA,
            JudgeCategory::ItfB,
            JudgeCategory::ItfIt,
            JudgeCategory::AllRussian,
            JudgeCategory::First,
            JudgeCategory::Other(String::new()),
            JudgeCategory::Other("itf_a".to_string()),
            JudgeCategory::Other("other: Ёлка ".to_string()),
        ] {
            let text = format_judge_category(&category);
            assert_eq!(parse_judge_category(&text), Some(category));
        }
        assert_eq!(parse_judge_category("Other:x"), None);
        assert_eq!(parse_judge_category(""), None);
    }

    #[test]
    fn dates_go_through_the_core_constructors() {
        for date in [
            Date::new(2024, 2, 29).unwrap(),
            Date::new(1, 1, 1).unwrap(),
            Date::new(-1, 12, 31).unwrap(),
            Date::new(12345, 6, 7).unwrap(),
        ] {
            assert_eq!(parse_date(&format_date(date)), Some(date));
        }
        for bad in [
            "2025-02-29",
            "2025-00-10",
            "2025-1-01",
            "2025-01-1",
            "20250101",
            "",
        ] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn timestamps_go_through_the_core_constructors() {
        let at = Timestamp {
            date: Date::new(2026, 11, 6).unwrap(),
            time: TimeOfDay::new(0, 59).unwrap(),
        };
        assert_eq!(format_timestamp(at), "2026-11-06T00:59");
        assert_eq!(parse_timestamp(&format_timestamp(at)), Some(at));
        for bad in [
            "2026-11-06T24:00",
            "2026-11-06T10:60",
            "2026-11-06",
            "2026-13-06T10:00",
        ] {
            assert_eq!(parse_timestamp(bad), None, "{bad}");
        }
    }

    #[test]
    fn bout_keys_read_back() {
        let conn = Connection::open_in_memory().unwrap();
        let read = |text: &str| {
            conn.query_row("SELECT ?1 AS k", [text], |row| Ok(bout_key_col(row, "k")))
                .unwrap()
        };
        for key in [BoutKey::Main { round: 6, pair: 31 }, BoutKey::ThirdPlace] {
            assert_eq!(read(&format_bout_key(key)).unwrap(), key);
        }
        for bad in ["", "third-place", "1", "a:b", "300:0", "1:-1"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }
}
