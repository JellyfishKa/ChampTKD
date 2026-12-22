use super::{parse_qualification, parse_weight};
use crate::secretary_excel::discipline_named;
use champ_core::{
    AgeGroup, AgeGroupId, AgeRange, Category, CategoryId, CategoryScheme, Discipline, Mode,
    QualRange, SchemeId, Sex, WeightClass,
};

/// Spreadsheet columns: name, mode, sex, minimum age, maximum age, minimum grade,
/// maximum grade, discipline, ascending weight boundaries (kg). Blank bounds are open.
pub(super) fn custom_scheme(text: &str) -> Result<CategoryScheme, String> {
    if text.len() > 160_000 {
        return Err("secretary.errors.tooLong".into());
    }
    let mut groups = Vec::new();
    let mut next_category = 1;
    let mut first_row = true;
    for (line, row) in text
        .lines()
        .enumerate()
        .filter(|(_, row)| !row.trim().is_empty())
    {
        let error = || format!("secretary.errors.rowScheme:{}", line + 1);
        let fields: Vec<_> = row.split('\t').map(str::trim).collect();
        let header_allowed = first_row;
        first_row = false;
        if header_allowed
            && fields.len() >= 9
            && matches!(fields[0], "Название" | "Name")
            && matches!(fields[1].to_lowercase().as_str(), "вид" | "тип" | "mode")
            && matches!(fields[2].to_lowercase().as_str(), "пол" | "sex")
            && matches!(
                fields[7].to_lowercase().as_str(),
                "дисциплина" | "discipline"
            )
        {
            continue;
        }
        if !(9..=12).contains(&fields.len())
            || groups.len() >= 500
            || fields[0].is_empty()
            || fields[0].chars().count() > 160
        {
            return Err(error());
        }
        let mode = match fields[1].to_lowercase().as_str() {
            "личные" | "individual" => Mode::Individual,
            "команда" | "team" => Mode::Team,
            "пара" | "pair" => Mode::Pair,
            _ => return Err(error()),
        };
        let sex = match fields[2].to_lowercase().as_str() {
            "м" | "m" => Sex::Male,
            "ж" | "f" => Sex::Female,
            _ => return Err(error()),
        };
        let from = fields[3]
            .parse::<u16>()
            .ok()
            .filter(|age| *age <= 120)
            .ok_or_else(error)?;
        let to = if fields[4].is_empty() {
            None
        } else {
            Some(
                fields[4]
                    .parse::<u16>()
                    .ok()
                    .filter(|age| *age >= from && *age <= 120)
                    .ok_or_else(error)?,
            )
        };
        let grade = |text: &str| {
            if text.is_empty() {
                Ok(None)
            } else {
                parse_qualification(text).map(Some).ok_or_else(error)
            }
        };
        let qual = QualRange {
            from: grade(fields[5])?,
            to: grade(fields[6])?,
        };
        let discipline = discipline_named(fields[7]).ok_or_else(error)?;
        let weights = if matches!(discipline, Discipline::Sparring(_)) && mode == Mode::Individual {
            let mut boundaries = Vec::new();
            if !fields[8].is_empty() {
                let parts: Vec<&str> = if fields[8].contains(';') {
                    fields[8].split(';').collect()
                } else if parse_weight(fields[8]).is_some() {
                    vec![fields[8]]
                } else {
                    fields[8].split(',').collect()
                };
                for limit in parts {
                    let weight = parse_weight(limit.trim()).ok_or_else(error)?;
                    if boundaries
                        .last()
                        .is_some_and(|previous| *previous >= weight)
                    {
                        return Err(error());
                    }
                    boundaries.push(weight);
                }
            }
            if boundaries.len() > 100 {
                return Err(error());
            }
            let mut over = None;
            let mut weights = Vec::new();
            for upto in boundaries
                .into_iter()
                .map(Some)
                .chain(std::iter::once(None))
            {
                weights.push(Some(WeightClass { over, upto }));
                over = upto;
            }
            weights
        } else {
            if !fields[8].is_empty() {
                return Err(error());
            }
            vec![None]
        };
        let mut categories = Vec::new();
        for (position, weight) in weights.into_iter().enumerate() {
            let mut category = Category::new(
                CategoryId(next_category),
                discipline,
                qual,
                weight,
                position as u32,
            );
            match fields.get(9).copied().unwrap_or("").to_lowercase().as_str() {
                "" | "обычный" | "standard" => {}
                "фестиваль" | "festival" if discipline == Discipline::Tul => {
                    category.tul_format = champ_core::TulFormat::Festival
                }
                _ => return Err(error()),
            }
            category.tuls_per_meeting = match fields.get(10).copied().unwrap_or("") {
                "" | "1" => champ_core::TulsPerMeeting::One,
                "2" if discipline == Discipline::Tul => champ_core::TulsPerMeeting::Two,
                _ => return Err(error()),
            };
            if let Some(value) = fields.get(11).filter(|value| !value.is_empty()) {
                let strikes = value
                    .parse::<u8>()
                    .ok()
                    .filter(|count| (1..=5).contains(count))
                    .ok_or_else(error)?;
                if !discipline.is_scored() {
                    return Err(error());
                }
                category.scored_format = Some(champ_core::ScoredFormat {
                    strikes,
                    strike_names: vec![],
                });
            }
            next_category += 1;
            if discipline.is_power() {
                category.power_event = Some(true);
            }
            categories.push(category);
        }
        groups.push(AgeGroup {
            id: AgeGroupId(groups.len() as i64 + 1),
            name: fields[0].into(),
            mode,
            sex,
            age: AgeRange { from, to },
            round_rules: None,
            seq: groups.len() as u32,
            categories,
        });
        // Validate each row to retain the actual spreadsheet line in errors.
        CategoryScheme {
            id: SchemeId(1),
            name: String::new(),
            age_groups: groups.clone(),
        }
        .validate()
        .map_err(|_| error())?;
    }
    if groups.is_empty() {
        return Err("secretary.errors.rowScheme:1".into());
    }
    Ok(CategoryScheme {
        id: SchemeId(1),
        name: "Схема турнира".into(),
        age_groups: groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_names_matching_header_are_not_discarded() {
        let rows =
            "Name\tindividual\tM\t8\t10\t\t\tТуль\t\nНазвание\tindividual\tF\t8\t10\t\t\tТуль\t";
        let scheme = custom_scheme(rows).unwrap();
        assert_eq!(scheme.age_groups.len(), 2);
        assert_eq!(scheme.age_groups[0].name, "Name");
        assert_eq!(scheme.age_groups[1].name, "Название");
        let header = "Name\tmode\tsex\tage from\tto\tgrade from\tto\tdiscipline\tweights";
        assert_eq!(
            custom_scheme(&format!("{header}\n{rows}"))
                .unwrap()
                .age_groups
                .len(),
            2
        );
        assert!(custom_scheme(&format!("{rows}\n{header}")).is_err());
    }

    #[test]
    fn optional_tul_and_scored_formats_reach_categories() {
        let scheme = custom_scheme("Туль\tличные\tМ\t8\t11\t\t\tТуль\t\tфестиваль\t2\nСила\tличные\tМ\t8\t11\t\t\tРазбивание досок\t\t\t\t5").unwrap();
        let tul = &scheme.age_groups[0].categories[0];
        assert_eq!(tul.tul_format, champ_core::TulFormat::Festival);
        assert_eq!(tul.tuls_per_meeting, champ_core::TulsPerMeeting::Two);
        assert_eq!(
            scheme.age_groups[1].categories[0]
                .scored_format
                .as_ref()
                .unwrap()
                .strikes,
            5
        );
    }

    #[test]
    fn settings_and_child_scheme_survive_save_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.champ");
        let input: super::super::SecretaryInput = serde_json::from_value(serde_json::json!({
            "name":"Children", "date":{"year":2026,"month":11,"day":15},
            "endDate":{"year":2026,"month":11,"day":16}, "signups":"A One\tClub\t2017\tM\t30\nB Two\tOther\t2017\tM\t31",
            "categoryRules":"Children\tindividual\tM\t8\t10\t\t\tСпарринг\t",
            "drawMode":"Legacy", "separation":"Region", "ageRule":"FullYearsOnDate",
            "matByDivision":{"1":50}
        })).unwrap();
        super::super::prepare(&path, input).unwrap();
        let store = champ_store::Store::open(&path).unwrap();
        let settings = store.load_settings().unwrap();
        assert_eq!(settings.draw_mode, champ_core::DrawMode::Legacy);
        assert_eq!(settings.separation, champ_core::SeparationLevel::Region);
        assert_eq!(settings.age_rule, champ_core::AgeRule::FullYearsOnDate);
        assert_eq!(settings.end_date.day, 16);
        assert_eq!(
            super::super::load(&path).unwrap().preview.divisions[0].mat,
            50
        );
    }

    #[test]
    fn child_categories_and_open_weight_class() {
        let scheme = custom_scheme("Дети\tличные\tМ\t8\t9\t10 гуп\t1 гуп\tСпарринг\t25;30\nДети туль\tличные\tЖ\t8\t9\t10 гуп\t1 гуп\tТуль\t").unwrap();
        assert_eq!(scheme.age_groups.len(), 2);
        assert_eq!(scheme.age_groups[0].categories.len(), 3);
        assert!(scheme.age_groups[0].categories[2]
            .weight
            .unwrap()
            .upto
            .is_none());
        assert_eq!(scheme.age_groups[1].age.from, 8);
    }

    #[test]
    fn invalid_ranges_and_modes_report_row() {
        for row in [
            "Дети\tличные\tМ\t9\t8\t\t\tСпарринг\t25",
            "Дети\tличные\tМ\t8\t9\t\t\tСпарринг\t30;25",
            "Дети\tличные\tМ\t8\t9\t\t\tТрадиционный спарринг\t",
            "Дети\tличные\tМ\t8\t9\t1 дан\t1 гуп\tТуль\t",
        ] {
            assert_eq!(
                custom_scheme(row).unwrap_err(),
                "secretary.errors.rowScheme:1"
            );
        }
    }
}

/// Bundled reference schemes regenerated from sanitized TSV by the champ-core example.
pub(super) fn legacy_scheme(id: i64) -> Result<CategoryScheme, String> {
    let schemes: Vec<CategoryScheme> =
        serde_json::from_str(include_str!("secretary_templates.json"))
            .map_err(|_| "secretary.errors.rowScheme:1")?;
    schemes
        .into_iter()
        .find(|scheme| scheme.id.0 == id)
        .ok_or_else(|| "secretary.errors.rowScheme:1".into())
}

#[cfg(test)]
mod template_tests {
    #[test]
    fn every_bundled_scheme_can_be_saved_and_reopened() {
        for id in [20, 2201, 2129, 3256] {
            let scheme = super::legacy_scheme(id).unwrap();
            assert!(!scheme.age_groups.is_empty());
            let dir = tempfile::tempdir().unwrap();
            let mut store = champ_store::Store::open(&dir.path().join("template.champ")).unwrap();
            store.save_scheme(&scheme).unwrap();
            assert_eq!(store.load_scheme(scheme.id).unwrap(), scheme);
        }
        assert!(super::legacy_scheme(-1).is_err());
    }
}
