//! Category scheme: age groups with their categories.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    AgeGroupId, AgeRange, CategoryId, Discipline, Mode, QualRange, SchemeId, ScoredFormat, Sex,
    TournamentSettings, WeightClass,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryScheme {
    pub id: SchemeId,
    pub name: String,
    pub age_groups: Vec<AgeGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgeGroup {
    pub id: AgeGroupId,
    pub mode: Mode,
    pub name: String,
    pub sex: Sex,
    pub age: AgeRange,
    pub round_rules: Option<RoundRules>,
    pub seq: u32,
    pub categories: Vec<Category>,
}

/// Spec §5 [З] is the default; the other variant is kept for the КМ column of 09 §2.1.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum SparringTieBreak {
    #[default]
    ExtraRoundThenFirstTechnique,
    FirstTechniqueOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoundRules {
    pub round_seconds: u16,
    pub break_seconds: u16,
    pub rounds: u8,
    pub tie_break: SparringTieBreak,
}

/// Отчётная / неотчётная.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Reporting {
    Reporting,
    NonReporting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TulsPerMeeting {
    One,
    Two,
}

/// How a tul category is fought; settable per category. A festival is one bracket with parts of up
/// to four inside it, see `bracket::festival`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum TulFormat {
    #[default]
    Standard,
    Festival,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: CategoryId,
    pub discipline: Discipline,
    pub qual: QualRange,
    pub weight: Option<WeightClass>,
    pub seq: u32,
    pub reporting: Reporting,
    pub tuls_per_meeting: TulsPerMeeting,
    pub tul_format: TulFormat,
    /// `None`: the tournament `power_format` for power events, `ScoredFormat::default_for` otherwise.
    pub scored_format: Option<ScoredFormat>,
    /// `None`: follow `settings.power_events`; `Some`: this category decides.
    pub power_event: Option<bool>,
}

impl Category {
    pub fn new(
        id: CategoryId,
        discipline: Discipline,
        qual: QualRange,
        weight: Option<WeightClass>,
        seq: u32,
    ) -> Category {
        Category {
            id,
            discipline,
            qual,
            weight,
            seq,
            reporting: Reporting::Reporting,
            tuls_per_meeting: TulsPerMeeting::One,
            tul_format: TulFormat::Standard,
            scored_format: None,
            power_event: None,
        }
    }

    /// Non-power disciplines always run; a power discipline runs when the category says so,
    /// else when the tournament picked it.
    pub fn runs_in(&self, settings: &TournamentSettings) -> bool {
        if !self.discipline.is_power() {
            return true;
        }
        self.power_event
            .unwrap_or_else(|| settings.power_events.contains(&self.discipline))
    }

    /// `None` for disciplines that are not scored.
    pub fn effective_format(&self, settings: &TournamentSettings) -> Option<ScoredFormat> {
        if !self.discipline.is_scored() {
            return None;
        }
        if let Some(format) = &self.scored_format {
            return Some(format.clone());
        }
        if self.discipline.is_power() {
            return Some(settings.power_format.clone());
        }
        ScoredFormat::default_for(self.discipline)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
pub enum SchemeError {
    #[error("age group {0:?}: invalid age range")]
    InvalidAgeRange(AgeGroupId),
    #[error("category {0:?}: invalid qualification range")]
    InvalidQualRange(CategoryId),
    #[error("category {0:?}: invalid weight class")]
    InvalidWeightClass(CategoryId),
    #[error("category {0:?}: Traditional belongs to Mode::Pair and only there")]
    DisciplineModeMismatch(CategoryId),
    #[error("category {0:?}: full-light and light-low are individual only")]
    VariantNotIndividual(CategoryId),
    #[error("category {0:?}: weight classes only apply to sparring")]
    WeightOnNonSparring(CategoryId),
    #[error("category {0:?}: scored format does not fit the discipline")]
    BadScoredFormat(CategoryId),
    #[error("age group {0:?}: more than two power events run")]
    TooManyPowerEvents(AgeGroupId),
    #[error("category {0:?}: festival is a tul format only")]
    FestivalNotTul(CategoryId),
    #[error("duplicate id {0}")]
    DuplicateId(i64),
}

const MAX_POWER_EVENTS_PER_AGE_GROUP: usize = 2;

impl CategoryScheme {
    /// Collects every error instead of stopping at the first.
    pub fn validate(&self) -> Result<(), Vec<SchemeError>> {
        let mut errors = Vec::new();
        let mut group_ids = BTreeSet::new();
        let mut category_ids = BTreeSet::new();
        for g in &self.age_groups {
            if !group_ids.insert(g.id) {
                errors.push(SchemeError::DuplicateId(g.id.0));
            }
            if g.age.to.is_some_and(|to| to < g.age.from) {
                errors.push(SchemeError::InvalidAgeRange(g.id));
            }
            for c in &g.categories {
                if !category_ids.insert(c.id) {
                    errors.push(SchemeError::DuplicateId(c.id.0));
                }
                validate_category(g.mode, c, &mut errors);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Per age group, distinct power disciplines that run must not exceed two.
    pub fn validate_power_events(
        &self,
        settings: &TournamentSettings,
    ) -> Result<(), Vec<SchemeError>> {
        let errors: Vec<SchemeError> = self
            .age_groups
            .iter()
            .filter(|g| {
                g.categories
                    .iter()
                    .filter(|c| c.discipline.is_power() && c.runs_in(settings))
                    .map(|c| c.discipline)
                    .collect::<BTreeSet<_>>()
                    .len()
                    > MAX_POWER_EVENTS_PER_AGE_GROUP
            })
            .map(|g| SchemeError::TooManyPowerEvents(g.id))
            .collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    pub fn category(&self, id: CategoryId) -> Option<(&AgeGroup, &Category)> {
        self.age_groups
            .iter()
            .find_map(|g| g.categories.iter().find(|c| c.id == id).map(|c| (g, c)))
    }
}

fn validate_category(mode: Mode, c: &Category, errors: &mut Vec<SchemeError>) {
    if !c.qual.is_valid() {
        errors.push(SchemeError::InvalidQualRange(c.id));
    }
    if let Some(w) = &c.weight {
        if !c.discipline.needs_weight() {
            errors.push(SchemeError::WeightOnNonSparring(c.id));
        } else if !w.is_valid() {
            errors.push(SchemeError::InvalidWeightClass(c.id));
        }
    }
    if (c.discipline == Discipline::Traditional) != (mode == Mode::Pair) {
        errors.push(SchemeError::DisciplineModeMismatch(c.id));
    }
    if matches!(
        c.discipline,
        Discipline::Sparring(crate::SparringVariant::FullLight | crate::SparringVariant::LightLow)
    ) && mode != Mode::Individual
    {
        errors.push(SchemeError::VariantNotIndividual(c.id));
    }
    if let Some(format) = &c.scored_format {
        if !c.discipline.is_scored() || format.strikes == 0 {
            errors.push(SchemeError::BadScoredFormat(c.id));
        }
    }
    if c.tul_format == TulFormat::Festival && c.discipline != Discipline::Tul {
        errors.push(SchemeError::FestivalNotTul(c.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AgeGroupId, AgeRange, CategoryId, Discipline, Mode, QualRange, Qualification, SchemeId,
        ScoredFormat, Sex, SparringVariant, TournamentSettings, Weight, WeightClass,
    };

    fn open() -> QualRange {
        QualRange {
            from: None,
            to: None,
        }
    }

    fn group(mode: Mode, cats: Vec<Category>) -> AgeGroup {
        AgeGroup {
            id: AgeGroupId(1),
            mode,
            name: "x".into(),
            sex: Sex::Male,
            age: AgeRange {
                from: 10,
                to: Some(12),
            },
            round_rules: None,
            seq: 1,
            categories: cats,
        }
    }

    fn scheme(g: AgeGroup) -> CategoryScheme {
        CategoryScheme {
            id: SchemeId(1),
            name: "t".into(),
            age_groups: vec![g],
        }
    }

    #[test]
    fn validate_reports_every_error() {
        let bad_qual = QualRange {
            from: Qualification::gup(1),
            to: Qualification::gup(3),
        };
        let s = CategoryScheme {
            id: SchemeId(1),
            name: "t".into(),
            age_groups: vec![AgeGroup {
                id: AgeGroupId(1),
                mode: Mode::Individual,
                name: "x".into(),
                sex: Sex::Male,
                age: AgeRange {
                    from: 12,
                    to: Some(10),
                },
                round_rules: None,
                seq: 1,
                categories: vec![
                    Category::new(
                        CategoryId(1),
                        Discipline::Tul,
                        bad_qual,
                        Some(WeightClass {
                            over: None,
                            upto: Some(Weight::kg(40)),
                        }),
                        1,
                    ),
                    Category::new(CategoryId(1), Discipline::Traditional, open(), None, 2),
                ],
            }],
        };
        let errs = s.validate().unwrap_err();
        assert!(errs.contains(&SchemeError::InvalidAgeRange(AgeGroupId(1))));
        assert!(errs.contains(&SchemeError::InvalidQualRange(CategoryId(1))));
        assert!(errs.contains(&SchemeError::WeightOnNonSparring(CategoryId(1))));
        assert!(errs.contains(&SchemeError::DisciplineModeMismatch(CategoryId(1))));
        assert!(errs.contains(&SchemeError::DuplicateId(1)));
    }

    #[test]
    fn invalid_weight_class_is_reported() {
        let bad = WeightClass {
            over: Some(Weight::kg(60)),
            upto: Some(Weight::kg(54)),
        };
        let c = Category::new(
            CategoryId(1),
            Discipline::Sparring(SparringVariant::Standard),
            open(),
            Some(bad),
            1,
        );
        let errs = scheme(group(Mode::Individual, vec![c]))
            .validate()
            .unwrap_err();
        assert_eq!(errs, vec![SchemeError::InvalidWeightClass(CategoryId(1))]);
    }

    #[test]
    fn duplicate_ids_are_checked_per_kind() {
        // age group 1 and category 1 share a number but not a kind
        let c = Category::new(CategoryId(1), Discipline::Tul, open(), None, 1);
        assert_eq!(scheme(group(Mode::Individual, vec![c])).validate(), Ok(()));
    }

    #[test]
    fn full_light_is_individual_only() {
        let with = |mode, variant| {
            scheme(group(
                mode,
                vec![Category::new(
                    CategoryId(1),
                    Discipline::Sparring(variant),
                    open(),
                    None,
                    1,
                )],
            ))
        };
        let refused = vec![SchemeError::VariantNotIndividual(CategoryId(1))];
        assert_eq!(
            with(Mode::Individual, SparringVariant::FullLight).validate(),
            Ok(())
        );
        assert_eq!(
            with(Mode::Team, SparringVariant::FullLight)
                .validate()
                .unwrap_err(),
            refused
        );
        assert_eq!(
            with(Mode::Team, SparringVariant::LightLow)
                .validate()
                .unwrap_err(),
            refused
        );
        assert_eq!(
            with(Mode::Team, SparringVariant::Standard).validate(),
            Ok(())
        );
        let tul = scheme(group(
            Mode::Team,
            vec![Category::new(
                CategoryId(1),
                Discipline::Tul,
                open(),
                None,
                1,
            )],
        ));
        assert_eq!(tul.validate(), Ok(()));
    }

    #[test]
    fn format_comes_from_the_category_then_the_tournament() {
        let s = TournamentSettings {
            power_events: vec![Discipline::Breaking],
            power_format: ScoredFormat {
                strikes: 1,
                strike_names: vec![],
            },
            ..TournamentSettings::default()
        };
        let mut c = Category::new(CategoryId(1), Discipline::Breaking, open(), None, 1);
        assert_eq!(c.effective_format(&s).unwrap().strikes, 1);
        c.scored_format = Some(ScoredFormat::five_strikes());
        assert_eq!(c.effective_format(&s).unwrap().strikes, 5);
        let tul = Category::new(CategoryId(2), Discipline::Tul, open(), None, 2);
        assert_eq!(tul.effective_format(&s), None);
        let special = Category::new(CategoryId(3), Discipline::SpecialTechnique, open(), None, 3);
        assert_eq!(
            special.effective_format(&s),
            ScoredFormat::default_for(Discipline::SpecialTechnique)
        );

        let mut tul_with_format = Category::new(CategoryId(2), Discipline::Tul, open(), None, 1);
        tul_with_format.scored_format = Some(ScoredFormat::five_strikes());
        let mut zero = Category::new(CategoryId(3), Discipline::Breaking, open(), None, 2);
        zero.scored_format = Some(ScoredFormat {
            strikes: 0,
            strike_names: vec![],
        });
        let errs = scheme(group(Mode::Individual, vec![tul_with_format, zero]))
            .validate()
            .unwrap_err();
        assert_eq!(
            errs,
            vec![
                SchemeError::BadScoredFormat(CategoryId(2)),
                SchemeError::BadScoredFormat(CategoryId(3))
            ]
        );
    }

    #[test]
    fn category_can_override_the_tournament_power_choice() {
        let s = TournamentSettings {
            power_events: vec![Discipline::Breaking],
            ..TournamentSettings::default()
        };
        let mut meter = Category::new(CategoryId(1), Discipline::PowerMeter, open(), None, 1);
        assert!(!meter.runs_in(&s));
        meter.power_event = Some(true);
        assert!(meter.runs_in(&s));
        let mut board = Category::new(CategoryId(2), Discipline::Breaking, open(), None, 2);
        assert!(board.runs_in(&s));
        board.power_event = Some(false);
        assert!(!board.runs_in(&s));
        let tul = Category::new(CategoryId(3), Discipline::Tul, open(), None, 3);
        assert!(tul.runs_in(&s));
    }

    #[test]
    fn an_age_group_runs_at_most_two_power_events() {
        let s = TournamentSettings::default();
        let power = |id: i64, d, v| {
            let mut c = Category::new(CategoryId(id), d, open(), None, id as u32);
            c.power_event = Some(v);
            c
        };
        let three = vec![
            power(1, Discipline::Breaking, true),
            power(2, Discipline::PowerMeter, true),
            power(3, Discipline::ChildPower, true),
        ];
        assert_eq!(
            scheme(group(Mode::Individual, three))
                .validate_power_events(&s)
                .unwrap_err(),
            vec![SchemeError::TooManyPowerEvents(AgeGroupId(1))]
        );
        let two = vec![
            power(1, Discipline::Breaking, true),
            power(2, Discipline::PowerMeter, true),
            power(3, Discipline::ChildPower, false),
        ];
        assert_eq!(
            scheme(group(Mode::Individual, two)).validate_power_events(&s),
            Ok(())
        );
        // the same discipline twice counts once
        let dup = vec![
            power(1, Discipline::Breaking, true),
            power(2, Discipline::Breaking, true),
            power(3, Discipline::PowerMeter, true),
        ];
        assert_eq!(
            scheme(group(Mode::Individual, dup)).validate_power_events(&s),
            Ok(())
        );
    }

    #[test]
    fn festival_is_a_tul_format_only() {
        let festival = |id: i64, d| {
            let mut c = Category::new(CategoryId(id), d, open(), None, id as u32);
            c.tul_format = TulFormat::Festival;
            c
        };
        assert_eq!(
            Category::new(CategoryId(1), Discipline::Tul, open(), None, 1).tul_format,
            TulFormat::Standard
        );
        assert_eq!(TulFormat::default(), TulFormat::Standard);
        assert_eq!(
            scheme(group(Mode::Individual, vec![festival(1, Discipline::Tul)])).validate(),
            Ok(())
        );
        let spar = Discipline::Sparring(SparringVariant::Standard);
        assert_eq!(
            scheme(group(Mode::Individual, vec![festival(2, spar)]))
                .validate()
                .unwrap_err(),
            vec![SchemeError::FestivalNotTul(CategoryId(2))]
        );
    }

    #[test]
    fn category_lookup_finds_its_group() {
        let c = Category::new(CategoryId(7), Discipline::Tul, open(), None, 1);
        let s = scheme(group(Mode::Individual, vec![c]));
        let (g, found) = s.category(CategoryId(7)).unwrap();
        assert_eq!(g.id, AgeGroupId(1));
        assert_eq!(found.id, CategoryId(7));
        assert!(s.category(CategoryId(8)).is_none());
    }
}
