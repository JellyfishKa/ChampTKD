//! Entry corrections journal with impact analysis.
//!
//! Corrections are accepted at any time and each one is recorded. The core reports where a
//! correction would move the entry and never moves anyone; the transfer is a separate action.

use std::collections::BTreeSet;
use std::fmt::Debug;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    eligible_categories, AthleteEntry, Bracket, CategoryId, CategoryScheme, CorrectionId,
    Discipline, Division, DivisionId, EntryId, Participant, Timestamp, TournamentSettings,
    UnassignedReason,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CorrectionSource {
    MandateCommission,
    Email,
}

impl CorrectionSource {
    /// The suggestion only: the secretary can change `paid` on the record.
    pub fn default_paid(self) -> bool {
        matches!(self, CorrectionSource::MandateCommission)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EntryField {
    FullName,
    Sex,
    BirthDate,
    SportRank,
    TechQual,
    TulQual,
    Weight,
    WeightText,
    District,
    Region,
    Department,
    Club,
    City,
    Coach,
    Disciplines,
    Document,
}

/// Structural text of both values; names and other strings are kept verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChange {
    pub field: EntryField,
    pub before: String,
    pub after: String,
}

fn opt_text<T: Debug>(v: &Option<T>) -> String {
    v.as_ref().map(|v| format!("{v:?}")).unwrap_or_default()
}

pub fn diff_entry(before: &AthleteEntry, after: &AthleteEntry) -> Vec<FieldChange> {
    let mut changes = Vec::new();
    let mut check = |field: EntryField, b: String, a: String| {
        if b != a {
            changes.push(FieldChange {
                field,
                before: b,
                after: a,
            });
        }
    };
    let (b, a) = (before, after);
    check(
        EntryField::FullName,
        b.full_name.clone(),
        a.full_name.clone(),
    );
    check(
        EntryField::Sex,
        format!("{:?}", b.sex),
        format!("{:?}", a.sex),
    );
    check(
        EntryField::BirthDate,
        opt_text(&b.birth_date),
        opt_text(&a.birth_date),
    );
    check(
        EntryField::SportRank,
        b.sport_rank.clone().unwrap_or_default(),
        a.sport_rank.clone().unwrap_or_default(),
    );
    check(
        EntryField::TechQual,
        opt_text(&b.tech_qual),
        opt_text(&a.tech_qual),
    );
    check(
        EntryField::TulQual,
        opt_text(&b.tul_qual),
        opt_text(&a.tul_qual),
    );
    check(EntryField::Weight, opt_text(&b.weight), opt_text(&a.weight));
    check(
        EntryField::WeightText,
        b.weight_text.clone(),
        a.weight_text.clone(),
    );
    let (ba, aa) = (&b.affiliation, &a.affiliation);
    check(
        EntryField::District,
        ba.district.clone(),
        aa.district.clone(),
    );
    check(EntryField::Region, ba.region.clone(), aa.region.clone());
    check(
        EntryField::Department,
        ba.department.clone(),
        aa.department.clone(),
    );
    check(EntryField::Club, ba.club.clone(), aa.club.clone());
    check(EntryField::City, ba.city.clone(), aa.city.clone());
    check(EntryField::Coach, ba.coach.clone(), aa.coach.clone());
    check(
        EntryField::Disciplines,
        format!("{:?}", b.disciplines),
        format!("{:?}", a.disciplines),
    );
    check(
        EntryField::Document,
        opt_text(&b.document),
        opt_text(&a.document),
    );
    changes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ImpactStage {
    NotDrawn,
    Drawn,
    BoutsPlayed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImpactTarget {
    Division(DivisionId),
    NewCategory(CategoryId),
    Unassigned(UnassignedReason),
    /// The discipline flag was dropped.
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpactItem {
    pub discipline: Discipline,
    /// The division now holding the entry for this discipline.
    pub from: Option<DivisionId>,
    pub target: ImpactTarget,
    pub stage: ImpactStage,
    /// After bouts begin, a move needs the secretary's confirmation.
    pub needs_confirmation: bool,
}

pub struct ImpactInput<'a> {
    pub settings: &'a TournamentSettings,
    pub scheme: &'a CategoryScheme,
    pub divisions: &'a [(Division, Option<Bracket>)],
}

fn holder<'a>(
    input: &'a ImpactInput,
    entry: EntryId,
    d: Discipline,
) -> Option<&'a (Division, Option<Bracket>)> {
    input.divisions.iter().find(|(division, _)| {
        division.discipline == d
            && division
                .entrants
                .iter()
                .any(|x| x.participant == Participant::Athlete(entry))
    })
}

/// Where the entry would land for `d`; `held` is the division it sits in now, kept when its
/// category still fits.
fn placement(
    input: &ImpactInput,
    e: &AthleteEntry,
    d: Discipline,
    held: Option<&Division>,
) -> ImpactTarget {
    match eligible_categories(input.scheme, input.settings, e, d) {
        Err(reason) => ImpactTarget::Unassigned(reason),
        Ok(ids) => match ids.as_slice() {
            [only] => {
                let fits = |division: &Division| division.source_category == Some(*only);
                let division = held.filter(|h| fits(h)).or_else(|| {
                    input
                        .divisions
                        .iter()
                        .map(|(division, _)| division)
                        .find(|division| division.discipline == d && fits(division))
                });
                match division {
                    Some(division) => ImpactTarget::Division(division.id),
                    None => ImpactTarget::NewCategory(*only),
                }
            }
            _ => ImpactTarget::Unassigned(UnassignedReason::Ambiguous { candidates: ids }),
        },
    }
}

/// Only the disciplines whose placement changes.
pub fn correction_impact(
    before: &AthleteEntry,
    after: &AthleteEntry,
    input: &ImpactInput,
) -> Vec<ImpactItem> {
    let disciplines: BTreeSet<Discipline> = before
        .disciplines
        .iter()
        .chain(&after.disciplines)
        .copied()
        // A traditional pair enters as a team; the flag on an athlete places nothing.
        .filter(|d| *d != Discipline::Traditional)
        .collect();

    let mut items = Vec::new();
    for d in disciplines {
        let held = holder(input, before.id, d);
        let held_division = held.map(|(division, _)| division);
        let target = if after.disciplines.contains(&d) {
            placement(input, after, d, held_division)
        } else if held.is_some() {
            ImpactTarget::Removed
        } else {
            // Dropping a flag that had no place changes nothing.
            continue;
        };
        if before.disciplines.contains(&d) && after.disciplines.contains(&d) {
            // The same rules on both sides: a division without `source_category` (moved or
            // merged) must not look like a move when nothing relevant changed.
            let eligible =
                |e: &AthleteEntry| eligible_categories(input.scheme, input.settings, e, d);
            if eligible(before) == eligible(after) {
                continue;
            }
        }
        let stage = match held.and_then(|(_, bracket)| bracket.as_ref()) {
            Some(bracket) if bracket.has_played_bouts() => ImpactStage::BoutsPlayed,
            Some(bracket) if !bracket.entrants().is_empty() => ImpactStage::Drawn,
            _ => ImpactStage::NotDrawn,
        };
        items.push(ImpactItem {
            discipline: d,
            from: held_division.map(|division| division.id),
            target,
            stage,
            needs_confirmation: stage == ImpactStage::BoutsPlayed,
        });
    }
    items
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Correction {
    pub id: CorrectionId,
    pub entry_id: EntryId,
    pub at: Timestamp,
    pub source: CorrectionSource,
    pub paid: bool,
    pub requested_by: String,
    pub note: String,
    pub changes: Vec<FieldChange>,
    pub impact: Vec<ImpactItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum CorrectionError {
    #[error("nothing changed")]
    NoChanges,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorrectionMeta {
    pub id: CorrectionId,
    pub at: Timestamp,
    pub source: CorrectionSource,
    pub paid: bool,
    pub requested_by: String,
    pub note: String,
}

pub fn build_correction(
    meta: CorrectionMeta,
    before: &AthleteEntry,
    after: &AthleteEntry,
    input: &ImpactInput,
) -> Result<Correction, CorrectionError> {
    let changes = diff_entry(before, after);
    if changes.is_empty() {
        return Err(CorrectionError::NoChanges);
    }
    Ok(Correction {
        id: meta.id,
        entry_id: before.id,
        at: meta.at,
        source: meta.source,
        paid: meta.paid,
        requested_by: meta.requested_by,
        note: meta.note,
        changes,
        impact: correction_impact(before, after, input),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::bracket::SlotRef;
    use crate::{
        Affiliation, AgeGroup, AgeGroupId, AgeRange, AgeRule, Bracket, Category, CategoryScheme,
        Date, DelegationId, Discipline, Division, DivisionEntry, DivisionEntryId, DivisionId,
        EntryId, Mode, Participant, QualRange, Qualification, Reporting, SchemeId, Sex, Side,
        SparringVariant, TimeOfDay, Timestamp, TournamentSettings, TulFormat, TulsPerMeeting,
        UnassignedReason, Weight, WeightClass, WinMethod,
    };

    const SPAR: Discipline = Discipline::Sparring(SparringVariant::Standard);

    fn gup_range(from: u8, to: u8) -> QualRange {
        QualRange {
            from: Qualification::gup(from),
            to: Qualification::gup(to),
        }
    }

    fn cat(id: i64, d: Discipline, w: Option<WeightClass>) -> Category {
        Category::new(CategoryId(id), d, gup_range(10, 7), w, id as u32)
    }

    fn kg_class(over: Option<u32>, upto: Option<u32>) -> Option<WeightClass> {
        Some(WeightClass {
            over: over.map(Weight::kg),
            upto: upto.map(Weight::kg),
        })
    }

    /// Boys 10-11, 10-7 gup: tul (c1), sparring up to 30 / 30-36 / over 36 kg (c2, c3, c4).
    fn scheme() -> CategoryScheme {
        CategoryScheme {
            id: SchemeId(1),
            name: "test".into(),
            age_groups: vec![AgeGroup {
                id: AgeGroupId(1),
                mode: Mode::Individual,
                name: "g1".into(),
                sex: Sex::Male,
                age: AgeRange {
                    from: 10,
                    to: Some(11),
                },
                round_rules: None,
                seq: 1,
                categories: vec![
                    cat(1, Discipline::Tul, None),
                    cat(2, SPAR, kg_class(None, Some(30))),
                    cat(3, SPAR, kg_class(Some(30), Some(36))),
                    cat(4, SPAR, kg_class(Some(36), None)),
                ],
            }],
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

    /// Boy born 2014, 8 gup, 33 kg, sparring.
    fn entry() -> AthleteEntry {
        AthleteEntry {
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
            disciplines: BTreeSet::from([SPAR]),
        }
    }

    fn heavier(e: &AthleteEntry, kg: u32) -> AthleteEntry {
        AthleteEntry {
            weight: Some(Weight::kg(kg)),
            weight_text: kg.to_string(),
            ..e.clone()
        }
    }

    /// A division of `discipline` from category `source`, holding the given entry ids.
    fn division(id: i64, source: i64, discipline: Discipline, people: &[i64]) -> Division {
        Division {
            id: DivisionId(id),
            name: None,
            source_category: Some(CategoryId(source)),
            mode: Mode::Individual,
            discipline,
            sex: Some(Sex::Male),
            age: None,
            qual: None,
            weight: None,
            round_rules: None,
            format: Division::format_for(discipline),
            reporting: Reporting::NonReporting,
            tuls_per_meeting: TulsPerMeeting::One,
            tul_format: TulFormat::Standard,
            scored_format: None,
            third_place_match: false,
            entrants: people
                .iter()
                .map(|p| DivisionEntry {
                    id: DivisionEntryId(id * 100 + p),
                    participant: Participant::Athlete(EntryId(*p)),
                    draw_number: None,
                })
                .collect(),
            seq: 0,
        }
    }

    fn drawn(d: &Division) -> Bracket {
        let depth = Bracket::size_for(d.entrants.len());
        let mut b = Bracket::empty(depth);
        for (position, entrant) in (0u32..).zip(&d.entrants) {
            b.place_entrant(
                SlotRef {
                    round: depth,
                    position,
                },
                entrant.id,
            )
            .unwrap();
        }
        b
    }

    fn impact(
        before: &AthleteEntry,
        after: &AthleteEntry,
        divisions: &[(Division, Option<Bracket>)],
    ) -> Vec<ImpactItem> {
        let (settings, scheme) = (settings(), scheme());
        correction_impact(
            before,
            after,
            &ImpactInput {
                settings: &settings,
                scheme: &scheme,
                divisions,
            },
        )
    }

    #[test]
    fn diff_lists_only_what_changed() {
        let before = entry();
        let after = heavier(&before, 37);
        let changes = diff_entry(&before, &after);
        let fields: Vec<EntryField> = changes.iter().map(|c| c.field).collect();
        assert_eq!(fields, vec![EntryField::Weight, EntryField::WeightText]);
        assert_eq!(changes[1].before, "33");
        assert_eq!(changes[1].after, "37");
        assert_ne!(changes[0].before, changes[0].after);
        assert!(diff_entry(&before, &before).is_empty());
    }

    #[test]
    fn name_correction_keeps_yo_verbatim() {
        let mut before = entry();
        before.full_name = "Семенов Петр".into();
        let after = AthleteEntry {
            full_name: "Семёнов Пётр".into(),
            ..before.clone()
        };
        assert_eq!(
            diff_entry(&before, &after),
            vec![FieldChange {
                field: EntryField::FullName,
                before: "Семенов Петр".into(),
                after: "Семёнов Пётр".into()
            }]
        );
        let divisions = [(division(1, 3, SPAR, &[1]), None)];
        assert!(impact(&before, &after, &divisions).is_empty());
    }

    #[test]
    fn weight_change_points_at_the_new_division() {
        let before = entry();
        let after = heavier(&before, 37);
        let divisions = [
            (division(1, 3, SPAR, &[1]), None),
            (division(2, 4, SPAR, &[2]), None),
        ];
        assert_eq!(
            impact(&before, &after, &divisions),
            vec![ImpactItem {
                discipline: SPAR,
                from: Some(DivisionId(1)),
                target: ImpactTarget::Division(DivisionId(2)),
                stage: ImpactStage::NotDrawn,
                needs_confirmation: false,
            }]
        );
    }

    #[test]
    fn impact_can_be_a_category_with_no_division_yet() {
        let before = entry();
        let after = heavier(&before, 37);
        let divisions = [(division(1, 3, SPAR, &[1]), None)];
        let items = impact(&before, &after, &divisions);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].target, ImpactTarget::NewCategory(CategoryId(4)));
        assert_eq!(items[0].from, Some(DivisionId(1)));
    }

    #[test]
    fn irrelevant_change_in_a_division_without_source_category_has_no_impact() {
        let before = entry();
        let after = AthleteEntry {
            full_name: "Тестов Тимур".into(),
            ..before.clone()
        };
        let mut moved = division(1, 3, SPAR, &[1]);
        moved.source_category = None;
        let divisions = [(moved, None)];
        assert!(impact(&before, &after, &divisions).is_empty());
    }

    #[test]
    fn impact_can_be_unassigned() {
        let before = entry();
        let after = AthleteEntry {
            weight: None,
            weight_text: String::new(),
            ..before.clone()
        };
        let divisions = [(division(1, 3, SPAR, &[1]), None)];
        let items = impact(&before, &after, &divisions);
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].target,
            ImpactTarget::Unassigned(UnassignedReason::MissingWeight)
        );
    }

    #[test]
    fn stage_follows_the_bracket() {
        let before = entry();
        let after = heavier(&before, 37);
        let d = division(1, 3, SPAR, &[1, 2]);
        let mut bracket = drawn(&d);
        let divisions = [(d.clone(), Some(bracket.clone()))];
        let items = impact(&before, &after, &divisions);
        assert_eq!(items[0].stage, ImpactStage::Drawn);
        assert!(!items[0].needs_confirmation);

        bracket
            .decide(
                bracket.pending_bouts()[0],
                Side::Red,
                WinMethod::ManualEntry,
            )
            .unwrap();
        let divisions = [(d, Some(bracket))];
        let items = impact(&before, &after, &divisions);
        assert_eq!(items[0].stage, ImpactStage::BoutsPlayed);
        assert!(items[0].needs_confirmation);
    }

    #[test]
    fn dropped_flag_is_removed() {
        let mut before = entry();
        before.disciplines = BTreeSet::from([SPAR, Discipline::Tul]);
        let mut after = before.clone();
        after.disciplines.remove(&Discipline::Tul);
        let divisions = [
            (division(1, 3, SPAR, &[1]), None),
            (division(2, 1, Discipline::Tul, &[1]), None),
        ];
        assert_eq!(
            impact(&before, &after, &divisions),
            vec![ImpactItem {
                discipline: Discipline::Tul,
                from: Some(DivisionId(2)),
                target: ImpactTarget::Removed,
                stage: ImpactStage::NotDrawn,
                needs_confirmation: false,
            }]
        );
    }

    #[test]
    fn journal_row_holds_source_and_paid() {
        let before = entry();
        let after = heavier(&before, 37);
        let (settings, scheme) = (settings(), scheme());
        let divisions = [(division(1, 3, SPAR, &[1]), None)];
        let input = ImpactInput {
            settings: &settings,
            scheme: &scheme,
            divisions: &divisions,
        };
        let meta = || CorrectionMeta {
            id: CorrectionId(7),
            at: Timestamp {
                date: Date::new(2025, 11, 15).unwrap(),
                time: TimeOfDay::new(10, 30).unwrap(),
            },
            source: CorrectionSource::Email,
            paid: true,
            requested_by: "Тренер Тестов".into(),
            note: "wrong weight".into(),
        };
        let c = build_correction(meta(), &before, &after, &input).unwrap();
        assert_eq!(c.id, CorrectionId(7));
        assert_eq!(c.entry_id, EntryId(1));
        assert_eq!(c.source, CorrectionSource::Email);
        assert!(c.paid);
        assert_eq!(c.requested_by, "Тренер Тестов");
        assert_eq!(c.note, "wrong weight");
        assert_eq!(c.changes.len(), 2);
        assert_eq!(c.impact.len(), 1);
        assert_eq!(
            build_correction(meta(), &before, &before, &input),
            Err(CorrectionError::NoChanges)
        );
    }

    #[test]
    fn source_suggests_whether_it_is_paid() {
        assert!(CorrectionSource::MandateCommission.default_paid());
        assert!(!CorrectionSource::Email.default_paid());
    }
}
