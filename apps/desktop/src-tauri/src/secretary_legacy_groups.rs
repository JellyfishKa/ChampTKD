use std::collections::{BTreeMap, BTreeSet};

use champ_core::{
    AgeGroup, AgeGroupId, AgeRange, AthleteEntry, Category, CategoryId, CategoryScheme, Discipline,
    Division, DivisionEntry, DivisionEntryId, DivisionId, EntryId, Grouping, Mode, Participant,
    QualRange, Reporting, SchemeId, ScoredFormat, Sex, TulFormat, TulsPerMeeting, WeightClass,
};
use serde::{Deserialize, Serialize};

use super::SecretaryInput;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LegacyGroup {
    pub id: i64,
    pub name: String,
    pub discipline: Discipline,
    pub mat: u8,
    pub code: Option<String>,
    pub order: u32,
    pub athletes: Vec<i64>,
    pub sex: Option<Sex>,
    pub age: Option<AgeRange>,
    pub qualification: Option<QualRange>,
    pub weight_grams: Option<WeightClass>,
    pub reporting: Option<bool>,
    pub strikes: Option<u8>,
}

pub(super) fn apply_plan_defaults(input: &mut SecretaryInput) -> Result<(), String> {
    if input.legacy_draw_rows != 0 {
        return Err(format!(
            "Найдено строк жеребьёвки ТВД: {}. Импорт остановлен, чтобы сохранить действующие сетки и результаты.",
            input.legacy_draw_rows
        ));
    }
    if let Some(groups) = &input.legacy_groups {
        if groups.is_empty() || !input.signups.trim().is_empty() || !input.teams.is_empty() {
            return Err(
                "Импорт групп ТВД требует непустые группы и индивидуальные заявки в signupRows."
                    .into(),
            );
        }
        for group in groups {
            let id = group.id.to_string();
            input.mat_by_division.entry(id.clone()).or_insert(group.mat);
            input
                .order_by_division
                .entry(id.clone())
                .or_insert(group.order);
            input
                .reporting_by_division
                .entry(id.clone())
                .or_insert(group.reporting.unwrap_or(true));
            if let Some(code) = &group.code {
                input
                    .category_codes
                    .entry(id)
                    .or_insert_with(|| code.clone());
            }
        }
    }
    Ok(())
}

pub(super) fn build(
    groups: &[LegacyGroup],
    entries: &[AthleteEntry],
) -> Result<(CategoryScheme, Grouping), String> {
    let roster: BTreeMap<_, _> = entries
        .iter()
        .map(|athlete| (athlete.id.0, athlete))
        .collect();
    let mut division_ids = BTreeSet::new();
    let mut participants = BTreeSet::new();
    let mut age_groups = Vec::with_capacity(groups.len());
    let mut divisions = Vec::with_capacity(groups.len());
    let mut next_entry = 1;
    for group in groups {
        let fail = |message| format!("Группа ТВД {}: {message}", group.id);
        let name = group.name.trim();
        if group.id <= 0
            || !division_ids.insert(group.id)
            || name.is_empty()
            || name.chars().count() > 240
            || group.order == 0
        {
            return Err(fail(
                "проверьте уникальный идентификатор, название и порядок",
            ));
        }
        if !matches!(
            group.discipline,
            Discipline::Tul
                | Discipline::Sparring(_)
                | Discipline::Breaking
                | Discipline::PowerMeter
                | Discipline::ChildPower
        ) {
            return Err(fail("эта дисциплина не поддерживается импортом групп ТВД"));
        }
        let qual = group.qualification.unwrap_or(QualRange {
            from: None,
            to: None,
        });
        let age = group.age.unwrap_or(AgeRange { from: 0, to: None });
        if age.to.is_some_and(|to| to < age.from)
            || !qual.is_valid()
            || group.weight_grams.is_some_and(|weight| !weight.is_valid())
        {
            return Err(fail("неверные границы возраста, квалификации или веса"));
        }
        let scored_format = if group.discipline.is_scored() {
            let strikes = group.strikes.unwrap_or(1);
            if !(1..=9).contains(&strikes) {
                return Err(fail("укажите от одной до девяти попыток"));
            }
            Some(ScoredFormat {
                strikes,
                strike_names: Vec::new(),
            })
        } else {
            None
        };
        let mut entrants = Vec::with_capacity(group.athletes.len());
        for &athlete in &group.athletes {
            if !roster.contains_key(&athlete) {
                return Err(format!(
                    "Группа ТВД {}: заявка {athlete} отсутствует",
                    group.id
                ));
            }
            if !participants.insert((group.discipline, athlete)) {
                return Err(format!(
                    "Группа ТВД {}: заявка {athlete} повторяется в одной дисциплине",
                    group.id
                ));
            }
            entrants.push(DivisionEntry {
                id: DivisionEntryId(next_entry),
                participant: Participant::Athlete(EntryId(athlete)),
                draw_number: None,
            });
            next_entry += 1;
        }
        if entrants.is_empty() {
            return Err(fail("в группе нет участников"));
        }
        let reporting = if group.reporting.unwrap_or(true) {
            Reporting::Reporting
        } else {
            Reporting::NonReporting
        };
        let mut category = Category::new(
            CategoryId(group.id),
            group.discipline,
            qual,
            group.weight_grams,
            1,
        );
        category.reporting = reporting;
        category.scored_format = scored_format.clone();
        if group.discipline.is_power() {
            category.power_event = Some(true);
        }
        age_groups.push(AgeGroup {
            id: AgeGroupId(group.id),
            mode: Mode::Individual,
            name: name.to_owned(),
            sex: group.sex.unwrap_or(roster[&group.athletes[0]].sex),
            age,
            round_rules: None,
            seq: group.order,
            categories: vec![category],
        });
        divisions.push(Division {
            id: DivisionId(group.id),
            code: group.code.clone(),
            name: Some(name.to_owned()),
            source_category: Some(CategoryId(group.id)),
            mode: Mode::Individual,
            discipline: group.discipline,
            sex: group.sex,
            age: group.age,
            qual: group.qualification,
            weight: group.weight_grams,
            round_rules: None,
            format: Division::format_for(group.discipline),
            reporting,
            tuls_per_meeting: TulsPerMeeting::One,
            stage_format: None,
            tul_format: TulFormat::Standard,
            scored_format,
            third_place_match: false,
            entrants,
            seq: group.order,
        });
    }
    Ok((
        CategoryScheme {
            id: SchemeId(1),
            name: "Категории ТВД".into(),
            age_groups,
        },
        Grouping {
            divisions,
            unassigned: Vec::new(),
            auto_placed: Vec::new(),
            warnings: Vec::new(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_store::Store;
    use serde_json::json;

    fn input() -> SecretaryInput {
        let signup = |id, name| {
            json!({
                "rowNo": id, "fullName": name, "birthDate": "01.01.2014", "sex": "м",
                "sportQual": "", "techQual": "5 гуп", "weight": "", "weightCategory": "56,5",
                "disciplines": "", "programmesSpecified": true, "city": "", "region": "Тестовый регион",
                "district": "", "department": "", "club": "Клуб", "coach": "Тренер", "medical": ""
            })
        };
        serde_json::from_value(json!({
            "name": "Тестовый ТВД", "signups": "", "legacyPlace": "Саранск",
            "legacyMatNames": {"1": "2 доянг", "3": "Сила удара"},
            "signupRows": [signup(8, "Тестовый Участник"), signup(2, "Другой Участник")],
            "legacyGroups": [
                {"id": 78, "name": "Фестиваль туль", "discipline": "Tul", "mat": 1,
                 "code": "10101", "order": 2, "athletes": [2], "sex": "Male", "reporting": false},
                {"id": 79, "name": "Сила удара", "discipline": "PowerMeter", "mat": 3,
                 "code": "10301", "order": 1, "athletes": [8, 2], "sex": "Male", "strikes": 1}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn manual_membership_and_source_metadata_survive_reload_without_a_draw() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("imported.champ");
        let preview = super::super::prepare(&file, input()).unwrap();
        assert_eq!(preview.athlete_count, 2);
        assert_eq!(preview.division_count, 2);
        assert_eq!(preview.divisions[0].mat, 3);
        let store = Store::open(&file).unwrap();
        let snapshot = store.load_results_snapshot().unwrap();
        assert_eq!(snapshot.settings.place, "Саранск");
        assert!(snapshot
            .entries
            .iter()
            .all(|entry| entry.weight.is_none() && entry.weight_text == "56,5"));
        assert!(snapshot
            .divisions
            .iter()
            .all(|row| row.bracket.is_none() && row.scored.is_none()));
        let (division, _, _) = store.load_division(DivisionId(78)).unwrap();
        assert_eq!(
            division.entrants[0].participant,
            Participant::Athlete(EntryId(2))
        );
        assert_eq!(division.reporting, Reporting::NonReporting);
        let mut loaded = super::super::load(&file).unwrap().input;
        loaded.signup_rows.reverse();
        let reloaded = super::super::preview(loaded.clone()).unwrap();
        assert_eq!(reloaded.divisions[1].id, "78");
        loaded.legacy_draw = true;
        let drawn = directory.path().join("drawn.champ");
        super::super::prepare(&drawn, loaded).unwrap();
        let store = Store::open(&drawn).unwrap();
        assert!(store.load_division(DivisionId(78)).unwrap().1.is_some());
        let (division, _, list) = store.load_division(DivisionId(79)).unwrap();
        assert_eq!(
            division.entrants[0].participant,
            Participant::Athlete(EntryId(8))
        );
        let list = list.unwrap();
        assert_eq!(
            list.entrants
                .iter()
                .map(|entrant| entrant.id)
                .collect::<Vec<_>>(),
            division
                .entrants
                .iter()
                .map(|entrant| entrant.id)
                .collect::<Vec<_>>()
        );
        assert_eq!(list.format.strikes, 1);
    }

    #[test]
    fn imported_breaking_keeps_its_discipline_and_five_strike_format() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("breaking.champ");
        let mut input = input();
        input.legacy_draw = true;
        let group = &mut input.legacy_groups.as_mut().unwrap()[1];
        group.discipline = Discipline::Breaking;
        group.strikes = Some(5);

        super::super::prepare(&file, input).unwrap();

        let store = Store::open(&file).unwrap();
        let (division, bracket, list) = store.load_division(DivisionId(79)).unwrap();
        assert_eq!(division.discipline, Discipline::Breaking);
        assert!(bracket.is_none());
        let list = list.unwrap();
        assert_eq!(list.format.strikes, 5);
        assert!(list.rows.iter().all(|row| row.strikes.is_empty()));
    }

    #[test]
    fn imported_draw_rows_are_refused_before_creating_a_file() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("blocked.champ");
        let mut input = input();
        input.legacy_draw_rows = 2;
        assert!(super::super::prepare(&file, input)
            .unwrap_err()
            .contains("строк жеребьёвки ТВД: 2"));
        assert!(!file.exists());
    }
}
