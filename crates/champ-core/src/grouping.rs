//! Eligibility and automatic grouping of entries into divisions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    age_on, AgeGroup, AgeRange, AthleteEntry, Category, CategoryId, CategoryScheme, Date,
    Discipline, Division, DivisionEntry, DivisionEntryId, DivisionId, EntryId, MatchKey, Mode,
    Participant, QualRange, Qualification, Team, TournamentSettings, Weight,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnassignedReason {
    MissingBirthDate,
    /// Born after the age reference date: a typing error, not an age.
    BirthDateInFuture,
    MissingQualification,
    MissingWeight,
    NoAgeGroupForSex,
    NoAgeGroupForAge {
        age: u16,
    },
    NoCategoryForQualification {
        qual: Qualification,
    },
    NoCategoryForDiscipline,
    NoWeightClass {
        weight: Weight,
    },
    Ambiguous {
        candidates: Vec<CategoryId>,
    },
    /// Team or pair without sex, age or qualification.
    TeamMissingAttributes,
    /// The team range is not inside any age group or category range.
    TeamAttributesNotContained,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unassigned {
    pub participant: Participant,
    pub mode: Mode,
    pub discipline: Discipline,
    pub reason: UnassignedReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DivisionWarning {
    SingleEntrant { division: DivisionId },
    PossibleDuplicate { a: EntryId, b: EntryId },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grouping {
    pub divisions: Vec<Division>,
    pub unassigned: Vec<Unassigned>,
    pub warnings: Vec<DivisionWarning>,
}

pub struct GroupingInput<'a> {
    pub settings: &'a TournamentSettings,
    pub scheme: &'a CategoryScheme,
    pub entries: &'a [AthleteEntry],
    pub teams: &'a [Team],
}

/// Matching rules in order; the reason is the first criterion at which no candidate remains.
/// `Ok` is never empty; with two or more ids `assign` reports `Ambiguous`.
pub fn eligible_categories(
    scheme: &CategoryScheme,
    settings: &TournamentSettings,
    e: &AthleteEntry,
    d: Discipline,
) -> Result<Vec<CategoryId>, UnassignedReason> {
    let mut groups: Vec<&AgeGroup> = scheme
        .age_groups
        .iter()
        .filter(|g| g.mode == Mode::Individual && g.sex == e.sex)
        .collect();
    if groups.is_empty() {
        return Err(UnassignedReason::NoAgeGroupForSex);
    }

    let birth = e.birth_date.ok_or(UnassignedReason::MissingBirthDate)?;
    if birth > settings.age_reference() {
        return Err(UnassignedReason::BirthDateInFuture);
    }
    // `ItfMinusOne` gives no age in the year of birth; it fits no group.
    let age = age_on(settings.age_rule, birth, settings.age_reference()).unwrap_or(0);
    groups.retain(|g| g.age.contains(age));
    if groups.is_empty() {
        return Err(UnassignedReason::NoAgeGroupForAge { age });
    }

    let mut categories: Vec<&Category> = groups
        .iter()
        .flat_map(|g| g.categories.iter())
        .filter(|c| c.discipline == d && c.runs_in(settings))
        .collect();
    if categories.is_empty() {
        return Err(UnassignedReason::NoCategoryForDiscipline);
    }

    let qual = e
        .qual_for(d)
        .ok_or(UnassignedReason::MissingQualification)?;
    categories.retain(|c| c.qual.contains(qual));
    if categories.is_empty() {
        return Err(UnassignedReason::NoCategoryForQualification { qual });
    }

    if categories.iter().any(|c| c.weight.is_some()) {
        let weight = e.weight.ok_or(UnassignedReason::MissingWeight)?;
        categories.retain(|c| c.weight.is_none_or(|class| class.contains(weight)));
        if categories.is_empty() {
            return Err(UnassignedReason::NoWeightClass { weight });
        }
    }

    Ok(categories.into_iter().map(|c| c.id).collect())
}

/// `outer` covers all of `inner`; an open `inner` end needs an open `outer` end.
fn age_range_covers(outer: &AgeRange, inner: &AgeRange) -> bool {
    outer.from <= inner.from
        && match (outer.to, inner.to) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(o), Some(i)) => i <= o,
        }
}

fn qual_range_covers(outer: &QualRange, inner: &QualRange) -> bool {
    let from_ok = match (outer.from, inner.from) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(o), Some(i)) => o <= i,
    };
    let to_ok = match (outer.to, inner.to) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(o), Some(i)) => i <= o,
    };
    from_ok && to_ok
}

/// One outcome per discipline the team competes in.
fn team_categories(
    input: &GroupingInput,
    t: &Team,
) -> Vec<(Discipline, Result<CategoryId, UnassignedReason>)> {
    let disciplines: Vec<Discipline> = if t.mode == Mode::Pair {
        vec![Discipline::Traditional]
    } else {
        t.disciplines.iter().copied().collect()
    };
    let (Some(sex), Some(age), Some(qual)) = (t.sex, t.age, t.qual) else {
        return disciplines
            .into_iter()
            .map(|d| (d, Err(UnassignedReason::TeamMissingAttributes)))
            .collect();
    };
    disciplines
        .into_iter()
        .map(|d| {
            let candidates: Vec<CategoryId> = input
                .scheme
                .age_groups
                .iter()
                .filter(|g| g.mode == t.mode && g.sex == sex && age_range_covers(&g.age, &age))
                .flat_map(|g| g.categories.iter())
                .filter(|c| {
                    c.discipline == d
                        && c.runs_in(input.settings)
                        && qual_range_covers(&c.qual, &qual)
                })
                .map(|c| c.id)
                .collect();
            let outcome = match candidates.as_slice() {
                [] => Err(UnassignedReason::TeamAttributesNotContained),
                [only] => Ok(*only),
                _ => Err(UnassignedReason::Ambiguous { candidates }),
            };
            (d, outcome)
        })
        .collect()
}

/// Division ids count up from `first_division_id` and division entry ids from `first_entry_id`:
/// both keys are global to the store, so a later call starts above the earlier ones.
pub fn assign(input: &GroupingInput, first_division_id: i64, first_entry_id: i64) -> Grouping {
    let mut members: BTreeMap<CategoryId, Vec<Participant>> = BTreeMap::new();
    let mut unassigned = Vec::new();

    for e in input.entries {
        for &d in &e.disciplines {
            // A traditional pair enters as a team; the flag on an athlete adds nothing.
            if d == Discipline::Traditional {
                continue;
            }
            let participant = Participant::Athlete(e.id);
            match eligible_categories(input.scheme, input.settings, e, d) {
                Ok(ids) => match ids.as_slice() {
                    [only] => members.entry(*only).or_default().push(participant),
                    _ => unassigned.push(Unassigned {
                        participant,
                        mode: Mode::Individual,
                        discipline: d,
                        reason: UnassignedReason::Ambiguous { candidates: ids },
                    }),
                },
                Err(reason) => unassigned.push(Unassigned {
                    participant,
                    mode: Mode::Individual,
                    discipline: d,
                    reason,
                }),
            }
        }
    }

    for t in input.teams {
        let participant = Participant::Team(t.id);
        for (discipline, outcome) in team_categories(input, t) {
            match outcome {
                Ok(id) => members.entry(id).or_default().push(participant),
                Err(reason) => unassigned.push(Unassigned {
                    participant,
                    mode: t.mode,
                    discipline,
                    reason,
                }),
            }
        }
    }

    let divisions = build_divisions(input, &members, first_division_id, first_entry_id);
    let mut warnings: Vec<DivisionWarning> = divisions
        .iter()
        .filter(|d| d.entrants.len() == 1)
        .map(|d| DivisionWarning::SingleEntrant { division: d.id })
        .collect();
    warnings.extend(duplicate_warnings(input.entries));
    Grouping {
        divisions,
        unassigned,
        warnings,
    }
}

/// Only categories that received a participant, in scheme order.
fn build_divisions(
    input: &GroupingInput,
    members: &BTreeMap<CategoryId, Vec<Participant>>,
    first_division_id: i64,
    first_entry_id: i64,
) -> Vec<Division> {
    let mut groups: Vec<&AgeGroup> = input.scheme.age_groups.iter().collect();
    groups.sort_by_key(|g| g.seq);
    let mut next_entry_id = first_entry_id;
    let mut divisions = Vec::new();
    for g in groups {
        let mut categories: Vec<&Category> = g.categories.iter().collect();
        categories.sort_by_key(|c| c.seq);
        for c in categories {
            let Some(participants) = members.get(&c.id) else {
                continue;
            };
            let entrants = participants
                .iter()
                .map(|&participant| {
                    let id = DivisionEntryId(next_entry_id);
                    next_entry_id += 1;
                    DivisionEntry {
                        id,
                        participant,
                        draw_number: None,
                    }
                })
                .collect();
            let position = divisions.len();
            divisions.push(Division {
                id: DivisionId(first_division_id + position as i64),
                name: None,
                source_category: Some(c.id),
                mode: g.mode,
                discipline: c.discipline,
                sex: Some(g.sex),
                age: Some(g.age),
                qual: Some(c.qual),
                weight: c.weight,
                round_rules: g.round_rules.clone(),
                format: Division::format_for(c.discipline),
                reporting: c.reporting,
                tuls_per_meeting: c.tuls_per_meeting,
                tul_format: c.tul_format,
                scored_format: c.effective_format(input.settings),
                third_place_match: false,
                entrants,
                seq: position as u32 + 1,
            });
        }
    }
    divisions
}

/// Same name (folded by `MatchKey`) and same known birth date.
fn duplicate_warnings(entries: &[AthleteEntry]) -> Vec<DivisionWarning> {
    let mut by_key: BTreeMap<(MatchKey, Date), Vec<EntryId>> = BTreeMap::new();
    for e in entries {
        let key = MatchKey::of(&e.full_name);
        if let (false, Some(birth)) = (key.is_empty(), e.birth_date) {
            by_key.entry((key, birth)).or_default().push(e.id);
        }
    }
    let mut pairs: Vec<(EntryId, EntryId)> = Vec::new();
    for ids in by_key.values() {
        for (i, &a) in ids.iter().enumerate() {
            for &b in ids.iter().skip(i + 1) {
                pairs.push((a, b));
            }
        }
    }
    pairs.sort();
    pairs
        .into_iter()
        .map(|(a, b)| DivisionWarning::PossibleDuplicate { a, b })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{
        Affiliation, AgeGroup, AgeGroupId, AgeRange, AgeRule, Category, Date, DelegationId,
        DivisionEntryId, DivisionFormat, QualRange, Reporting, SchemeId, ScoredFormat, Sex,
        SparringVariant, TeamId, TulFormat, TulsPerMeeting, WeightClass,
    };

    const SPAR: Discipline = Discipline::Sparring(SparringVariant::Standard);

    fn gup_range(from: u8, to: u8) -> QualRange {
        QualRange {
            from: Qualification::gup(from),
            to: Qualification::gup(to),
        }
    }

    fn upto(kg: u32) -> WeightClass {
        WeightClass {
            over: None,
            upto: Some(Weight::kg(kg)),
        }
    }

    fn between(over: u32, upto: u32) -> WeightClass {
        WeightClass {
            over: Some(Weight::kg(over)),
            upto: Some(Weight::kg(upto)),
        }
    }

    fn above(kg: u32) -> WeightClass {
        WeightClass {
            over: Some(Weight::kg(kg)),
            upto: None,
        }
    }

    fn cat(id: i64, d: Discipline, qual: QualRange, w: Option<WeightClass>) -> Category {
        Category::new(CategoryId(id), d, qual, w, id as u32)
    }

    fn group(id: i64, mode: Mode, sex: Sex, age: (u16, u16), cats: Vec<Category>) -> AgeGroup {
        AgeGroup {
            id: AgeGroupId(id),
            mode,
            name: format!("g{id}"),
            sex,
            age: AgeRange {
                from: age.0,
                to: Some(age.1),
            },
            round_rules: None,
            seq: id as u32,
            categories: cats,
        }
    }

    /// Boys 10-11: tul 10-9 gup (c1), tul 8-7 gup (c2), sparring 10-7 gup up to 30 / 30-36 /
    /// over 36 kg (c3, c4, c5). Girls 10-11: tul 10-1 gup (c6).
    fn base_scheme() -> CategoryScheme {
        CategoryScheme {
            id: SchemeId(1),
            name: "test".into(),
            age_groups: vec![
                group(
                    1,
                    Mode::Individual,
                    Sex::Male,
                    (10, 11),
                    vec![
                        cat(1, Discipline::Tul, gup_range(10, 9), None),
                        cat(2, Discipline::Tul, gup_range(8, 7), None),
                        cat(3, SPAR, gup_range(10, 7), Some(upto(30))),
                        cat(4, SPAR, gup_range(10, 7), Some(between(30, 36))),
                        cat(5, SPAR, gup_range(10, 7), Some(above(36))),
                    ],
                ),
                group(
                    2,
                    Mode::Individual,
                    Sex::Female,
                    (10, 11),
                    vec![cat(6, Discipline::Tul, gup_range(10, 1), None)],
                ),
            ],
        }
    }

    fn settings() -> TournamentSettings {
        TournamentSettings {
            start_date: Date::new(2025, 11, 16).unwrap(),
            end_date: Date::new(2025, 11, 17).unwrap(),
            age_rule: AgeRule::ByYear,
            power_events: vec![Discipline::Breaking, Discipline::ChildPower],
            ..TournamentSettings::default()
        }
    }

    /// Boy born 2014, 8 gup, 33 kg, flagged for tul.
    fn entry(f: impl FnOnce(&mut AthleteEntry)) -> AthleteEntry {
        let mut e = AthleteEntry {
            id: EntryId(1),
            delegation_id: DelegationId(1),
            full_name: "Тестов Тест".into(),
            sex: Sex::Male,
            birth_date: Date::new(2014, 5, 5),
            sport_rank: None,
            tech_qual: Qualification::gup(8),
            tul_qual: None,
            weight: Some(Weight::kg(33)),
            weight_text: "33".into(),
            affiliation: Affiliation::default(),
            is_judge: false,
            document: None,
            source_file: None,
            disciplines: BTreeSet::from([Discipline::Tul]),
        };
        f(&mut e);
        e
    }

    struct World {
        settings: TournamentSettings,
        scheme: CategoryScheme,
        entries: Vec<AthleteEntry>,
        teams: Vec<Team>,
    }

    impl World {
        fn input(&self) -> GroupingInput<'_> {
            GroupingInput {
                settings: &self.settings,
                scheme: &self.scheme,
                entries: &self.entries,
                teams: &self.teams,
            }
        }

        fn assign(&self) -> Grouping {
            assign(&self.input(), 1, 1)
        }
    }

    fn world(entries: Vec<AthleteEntry>) -> World {
        World {
            settings: settings(),
            scheme: base_scheme(),
            entries,
            teams: Vec::new(),
        }
    }

    fn input_with(e: AthleteEntry) -> World {
        world(vec![e])
    }

    fn boys(w: &mut World) -> &mut AgeGroup {
        &mut w.scheme.age_groups[0]
    }

    fn reason_for(w: &World, d: Discipline) -> UnassignedReason {
        w.assign()
            .unassigned
            .into_iter()
            .find(|u| u.discipline == d)
            .map(|u| u.reason)
            .unwrap()
    }

    fn team(id: i64, mode: Mode, f: impl FnOnce(&mut Team)) -> Team {
        let mut t = Team {
            id: TeamId(id),
            delegation_id: DelegationId(1),
            mode,
            name: "Команда".into(),
            sex: Some(Sex::Male),
            age: Some(AgeRange {
                from: 10,
                to: Some(11),
            }),
            qual: Some(gup_range(10, 7)),
            disciplines: BTreeSet::from([Discipline::Tul]),
            members: Vec::new(),
            affiliation: Affiliation::default(),
        };
        f(&mut t);
        t
    }

    fn team_world(teams: Vec<Team>) -> World {
        let mut w = input_with(entry(|e| e.disciplines.clear()));
        w.scheme.age_groups.push(group(
            3,
            Mode::Team,
            Sex::Male,
            (10, 11),
            vec![cat(9, Discipline::Tul, gup_range(10, 7), None)],
        ));
        w.teams = teams;
        w
    }

    #[test]
    fn boy_with_two_flags_lands_in_two_divisions() {
        let w = input_with(entry(|e| {
            e.disciplines = [SPAR, Discipline::Tul].into();
        }));
        let g = w.assign();
        assert_eq!(g.divisions.len(), 2);
        assert!(g.unassigned.is_empty());
        let sources: Vec<_> = g.divisions.iter().map(|d| d.source_category).collect();
        assert_eq!(sources, vec![Some(CategoryId(2)), Some(CategoryId(4))]);
        let spar = &g.divisions[1];
        assert_eq!(spar.discipline, SPAR);
        assert_eq!(spar.weight, Some(between(30, 36)));
        assert_eq!(spar.sex, Some(Sex::Male));
        assert_eq!(
            spar.age,
            Some(AgeRange {
                from: 10,
                to: Some(11)
            })
        );
        assert_eq!(spar.qual, Some(gup_range(10, 7)));
        assert_eq!(spar.name, None);
        assert_eq!(spar.format, DivisionFormat::Bracket);
        assert_eq!(spar.scored_format, None);
        assert_eq!(spar.entrants.len(), 1);
        assert_eq!(
            spar.entrants[0].participant,
            Participant::Athlete(EntryId(1))
        );
        assert_eq!(spar.entrants[0].draw_number, None);
    }

    #[test]
    fn missing_weight_blocks_only_sparring() {
        let spar = Discipline::Sparring(SparringVariant::Standard);
        let w = input_with(entry(|e| {
            e.weight = None;
            e.weight_text = "нет".into();
            e.disciplines = [spar, Discipline::Tul].into();
        }));
        let g = assign(&w.input(), 1, 1);
        assert_eq!(g.divisions.len(), 1);
        assert_eq!(
            g.unassigned,
            vec![Unassigned {
                participant: Participant::Athlete(EntryId(1)),
                mode: Mode::Individual,
                discipline: spar,
                reason: UnassignedReason::MissingWeight
            }]
        );
    }

    #[test]
    fn missing_birth_date_and_qualification_reasons() {
        let w = input_with(entry(|e| {
            e.birth_date = None;
            e.disciplines = [SPAR, Discipline::Tul].into();
        }));
        let g = w.assign();
        assert!(g.divisions.is_empty());
        assert_eq!(g.unassigned.len(), 2);
        assert!(g
            .unassigned
            .iter()
            .all(|u| u.reason == UnassignedReason::MissingBirthDate));

        let w = input_with(entry(|e| {
            e.tech_qual = None;
            e.disciplines = [SPAR, Discipline::Tul].into();
        }));
        let g = w.assign();
        assert!(g.divisions.is_empty());
        assert_eq!(g.unassigned.len(), 2);
        assert!(g
            .unassigned
            .iter()
            .all(|u| u.reason == UnassignedReason::MissingQualification));
    }

    #[test]
    fn wrong_sex_age_qual_weight_reasons() {
        let girl_spar = input_with(entry(|e| {
            e.sex = Sex::Female;
            e.disciplines = [SPAR].into();
        }));
        assert_eq!(
            reason_for(&girl_spar, SPAR),
            UnassignedReason::NoCategoryForDiscipline
        );

        let boy13 = input_with(entry(|e| e.birth_date = Date::new(2012, 1, 1)));
        assert_eq!(
            reason_for(&boy13, Discipline::Tul),
            UnassignedReason::NoAgeGroupForAge { age: 13 }
        );

        let boy_6_gup = input_with(entry(|e| e.tech_qual = Qualification::gup(6)));
        assert_eq!(
            reason_for(&boy_6_gup, Discipline::Tul),
            UnassignedReason::NoCategoryForQualification {
                qual: Qualification::gup(6).unwrap()
            }
        );

        let mut only_girls = input_with(entry(|_| {}));
        only_girls.scheme.age_groups.remove(0);
        assert_eq!(
            reason_for(&only_girls, Discipline::Tul),
            UnassignedReason::NoAgeGroupForSex
        );

        let edge = |grams: u32| {
            let w = input_with(entry(|e| {
                e.weight = Some(Weight::grams(grams));
                e.disciplines = [SPAR].into();
            }));
            w.assign().divisions[0].source_category
        };
        assert_eq!(edge(30_000), Some(CategoryId(3)));
        assert_eq!(edge(36_000), Some(CategoryId(4)));
        assert_eq!(edge(36_001), Some(CategoryId(5)));

        let mut no_heavy = input_with(entry(|e| {
            e.weight = Some(Weight::kg(40));
            e.disciplines = [SPAR].into();
        }));
        boys(&mut no_heavy).categories.pop();
        assert_eq!(
            reason_for(&no_heavy, SPAR),
            UnassignedReason::NoWeightClass {
                weight: Weight::kg(40)
            }
        );
    }

    #[test]
    fn overlapping_categories_give_ambiguous() {
        let mut w = input_with(entry(|e| e.tech_qual = Qualification::gup(9)));
        boys(&mut w)
            .categories
            .push(cat(7, Discipline::Tul, gup_range(9, 8), None));
        let g = w.assign();
        assert!(g.divisions.is_empty());
        assert_eq!(
            g.unassigned[0].reason,
            UnassignedReason::Ambiguous {
                candidates: vec![CategoryId(1), CategoryId(7)]
            }
        );
    }

    #[test]
    fn duplicate_entries_are_kept_and_flagged() {
        let a = entry(|_| {});
        let b = entry(|e| e.id = EntryId(2));
        let g = world(vec![a, b]).assign();
        assert_eq!(g.divisions.len(), 1);
        assert_eq!(g.divisions[0].entrants.len(), 2);
        assert_eq!(
            g.warnings,
            vec![DivisionWarning::PossibleDuplicate {
                a: EntryId(1),
                b: EntryId(2)
            }]
        );
    }

    #[test]
    fn yo_spelling_flags_a_duplicate_but_keeps_both_names() {
        let a = entry(|e| e.full_name = "Семёнов Пётр".into());
        let b = entry(|e| {
            e.id = EntryId(2);
            e.full_name = "Семенов Петр".into();
        });
        let w = world(vec![a, b]);
        let g = w.assign();
        assert!(g.warnings.contains(&DivisionWarning::PossibleDuplicate {
            a: EntryId(1),
            b: EntryId(2)
        }));
        assert_eq!(w.entries[0].full_name, "Семёнов Пётр");
        assert_eq!(w.entries[1].full_name, "Семенов Петр");
        assert!(w.entries[0].full_name.contains('\u{451}'));
    }

    #[test]
    fn different_birth_dates_are_not_duplicates() {
        let a = entry(|_| {});
        let b = entry(|e| {
            e.id = EntryId(2);
            e.birth_date = Date::new(2014, 5, 6);
        });
        assert!(world(vec![a, b]).assign().warnings.is_empty());
    }

    #[test]
    fn single_entrant_division_is_flagged() {
        let g = input_with(entry(|e| e.sex = Sex::Female)).assign();
        assert_eq!(
            g.warnings,
            vec![DivisionWarning::SingleEntrant {
                division: DivisionId(1)
            }]
        );
    }

    #[test]
    fn age_rule_changes_age_group() {
        let run = |rule: AgeRule, birth: Date| {
            let mut w = input_with(entry(|e| e.birth_date = Some(birth)));
            w.settings.age_rule = rule;
            w.assign()
        };
        let dec_2014 = Date::new(2014, 12, 1).unwrap();
        assert_eq!(run(AgeRule::ByYear, dec_2014).divisions.len(), 1);
        assert_eq!(run(AgeRule::FullYearsOnDate, dec_2014).divisions.len(), 1);

        let dec_2013 = Date::new(2013, 12, 1).unwrap();
        assert_eq!(
            run(AgeRule::ByYear, dec_2013).unassigned[0].reason,
            UnassignedReason::NoAgeGroupForAge { age: 12 }
        );
        assert_eq!(run(AgeRule::FullYearsOnDate, dec_2013).divisions.len(), 1);
        assert_eq!(run(AgeRule::ItfMinusOne, dec_2013).divisions.len(), 1);
    }

    #[test]
    fn full_light_uses_its_own_categories() {
        let full_light = Discipline::Sparring(SparringVariant::FullLight);
        let light_low = Discipline::Sparring(SparringVariant::LightLow);
        let mut w = input_with(entry(|e| e.disciplines = [full_light].into()));
        boys(&mut w)
            .categories
            .push(cat(8, full_light, gup_range(10, 7), Some(upto(36))));
        let g = w.assign();
        assert_eq!(g.divisions.len(), 1);
        assert_eq!(g.divisions[0].source_category, Some(CategoryId(8)));
        assert_eq!(g.divisions[0].discipline, full_light);

        w.entries[0].disciplines = [light_low].into();
        assert_eq!(
            reason_for(&w, light_low),
            UnassignedReason::NoCategoryForDiscipline
        );
    }

    #[test]
    fn team_needs_explicit_attributes_and_containment() {
        let w = team_world(vec![
            team(1, Mode::Team, |t| t.sex = None),
            team(2, Mode::Team, |_| {}),
            team(3, Mode::Team, |t| {
                t.age = Some(AgeRange {
                    from: 10,
                    to: Some(12),
                })
            }),
        ]);
        let g = w.assign();
        assert_eq!(g.divisions.len(), 1);
        assert_eq!(g.divisions[0].mode, Mode::Team);
        assert_eq!(g.divisions[0].source_category, Some(CategoryId(9)));
        assert_eq!(
            g.divisions[0].entrants[0].participant,
            Participant::Team(TeamId(2))
        );
        assert_eq!(
            g.unassigned,
            vec![
                Unassigned {
                    participant: Participant::Team(TeamId(1)),
                    mode: Mode::Team,
                    discipline: Discipline::Tul,
                    reason: UnassignedReason::TeamMissingAttributes
                },
                Unassigned {
                    participant: Participant::Team(TeamId(3)),
                    mode: Mode::Team,
                    discipline: Discipline::Tul,
                    reason: UnassignedReason::TeamAttributesNotContained
                },
            ]
        );
    }

    #[test]
    fn open_team_range_matches_only_an_open_group_range() {
        let mut w = team_world(vec![team(1, Mode::Team, |t| {
            t.age = Some(AgeRange { from: 10, to: None })
        })]);
        assert_eq!(
            w.assign().unassigned[0].reason,
            UnassignedReason::TeamAttributesNotContained
        );
        w.scheme.age_groups[2].age = AgeRange { from: 10, to: None };
        assert_eq!(w.assign().divisions.len(), 1);
    }

    #[test]
    fn pair_lands_in_traditional_and_entry_flag_is_silent() {
        let mut w = input_with(entry(|e| e.disciplines = [Discipline::Traditional].into()));
        w.scheme.age_groups.push(group(
            4,
            Mode::Pair,
            Sex::Male,
            (10, 11),
            vec![cat(10, Discipline::Traditional, gup_range(10, 7), None)],
        ));
        w.teams = vec![team(1, Mode::Pair, |t| t.disciplines.clear())];
        let g = w.assign();
        assert!(g.unassigned.is_empty());
        assert_eq!(g.divisions.len(), 1);
        assert_eq!(g.divisions[0].mode, Mode::Pair);
        assert_eq!(g.divisions[0].discipline, Discipline::Traditional);
        assert_eq!(g.divisions[0].format, DivisionFormat::Bracket);
        assert_eq!(
            g.divisions[0].entrants[0].participant,
            Participant::Team(TeamId(1))
        );
    }

    #[test]
    fn scored_disciplines_are_scored_lists_and_stay_separate() {
        use Discipline::*;
        let all = [Breaking, ChildPower, SpecialTechnique, PowerMeter];
        let mut w = input_with(entry(|e| e.disciplines = all.into()));
        for (i, d) in all.into_iter().enumerate() {
            boys(&mut w)
                .categories
                .push(cat(20 + i as i64, d, gup_range(10, 7), None));
        }
        let g = w.assign();
        let found: Vec<_> = g.divisions.iter().map(|d| d.discipline).collect();
        assert_eq!(found, vec![Breaking, ChildPower, SpecialTechnique]);
        for d in &g.divisions {
            assert_eq!(d.format, DivisionFormat::ScoredList);
            assert!(d.scored_format.is_some());
        }
        assert_eq!(g.unassigned.len(), 1);
        assert_eq!(g.unassigned[0].discipline, PowerMeter);
        assert_eq!(
            g.unassigned[0].reason,
            UnassignedReason::NoCategoryForDiscipline
        );
    }

    #[test]
    fn power_settings_reach_the_division() {
        use Discipline::*;
        let mut w = input_with(entry(|e| e.disciplines = [Breaking, PowerMeter].into()));
        w.settings.power_format = ScoredFormat::five_strikes();
        boys(&mut w)
            .categories
            .push(cat(20, Breaking, gup_range(10, 7), None));
        let mut meter = cat(21, PowerMeter, gup_range(10, 7), None);
        meter.power_event = Some(true);
        meter.scored_format = Some(ScoredFormat {
            strikes: 2,
            strike_names: Vec::new(),
        });
        boys(&mut w).categories.push(meter);
        let g = w.assign();
        assert_eq!(g.divisions.len(), 2);
        let strikes = |d: Discipline| {
            g.divisions
                .iter()
                .find(|x| x.discipline == d)
                .and_then(|x| x.scored_format.as_ref())
                .map(|f| f.strikes)
        };
        assert_eq!(strikes(Breaking), Some(5));
        assert_eq!(strikes(PowerMeter), Some(2));
    }

    #[test]
    fn division_copies_reporting_and_tul_count() {
        let mut w = input_with(entry(|_| {}));
        let c = &mut boys(&mut w).categories[1];
        c.reporting = Reporting::NonReporting;
        c.tuls_per_meeting = TulsPerMeeting::Two;
        let g = w.assign();
        assert_eq!(g.divisions[0].reporting, Reporting::NonReporting);
        assert_eq!(g.divisions[0].tuls_per_meeting, TulsPerMeeting::Two);
        assert_eq!(g.divisions[0].tul_format, TulFormat::Standard);

        let mut w = input_with(entry(|_| {}));
        boys(&mut w).categories[1].tul_format = TulFormat::Festival;
        assert_eq!(w.assign().divisions[0].tul_format, TulFormat::Festival);
    }

    #[test]
    fn ids_are_deterministic_and_sequential() {
        let a = entry(|e| e.disciplines = [SPAR, Discipline::Tul].into());
        let b = entry(|e| {
            e.id = EntryId(2);
            e.sex = Sex::Female;
            e.birth_date = Date::new(2014, 1, 1);
        });
        let w = world(vec![a, b]);
        let first = assign(&w.input(), 7, 41);
        assert_eq!(first, assign(&w.input(), 7, 41));
        let ids: Vec<_> = first.divisions.iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![DivisionId(7), DivisionId(8), DivisionId(9)]);
        let entry_ids: Vec<_> = first
            .divisions
            .iter()
            .flat_map(|d| d.entrants.iter().map(|x| x.id))
            .collect();
        assert_eq!(
            entry_ids,
            vec![
                DivisionEntryId(41),
                DivisionEntryId(42),
                DivisionEntryId(43)
            ]
        );
    }

    #[test]
    fn a_birth_date_after_the_reference_date_is_named_as_such() {
        let w = input_with(entry(|e| e.birth_date = Date::new(2061, 1, 1)));
        assert_eq!(
            reason_for(&w, Discipline::Tul),
            UnassignedReason::BirthDateInFuture
        );

        // Born in the tournament's own year under the ITF rule is no error: no age, no group.
        let mut w = input_with(entry(|e| e.birth_date = Date::new(2025, 1, 1)));
        w.settings.age_rule = AgeRule::ItfMinusOne;
        assert_eq!(
            reason_for(&w, Discipline::Tul),
            UnassignedReason::NoAgeGroupForAge { age: 0 }
        );
    }
}
