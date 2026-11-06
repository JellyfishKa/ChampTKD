//! Compares the core with the real 2025 tournament when `CHAMPTKD_LEGACY_DUMP` names a local dump.
//!
//! The dump holds personal data of minors: this test reads it, writes nothing and prints ids and
//! counts only. Failure messages carry counts too, never an entry.

mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use champ_core::{
    age_on, assign, legacy_layout, places, AgeRange, AgeRule, AthleteEntry, BoutKey, Bracket,
    BracketError, CategoryId, Date, Discipline, Division, DivisionEntryId, GroupingInput,
    Participant, Place, QualRange, ScoredFormat, Sex, Side, SlotRef, TournamentSettings,
    UnassignedReason, WeightClass, WinMethod,
};
use support::legacy_tsv::{
    dump_dir, entries_from_contest, legacy_group_attrs, legacy_groups, legacy_placements,
    parse_matches, parse_nodes, read_cp1251_or_utf8, scheme_from_nodes, MatchCell, Node,
};

const SCHEME_2025: i64 = 3256;
const CONTEST_2025: i64 = 136433;
const CONTEST_TEST_2010: i64 = 130444;
/// Two entrants of a third-place bout sit in extra cells of this level, past the normal four.
const THIRD_PLACE_LEVEL: u8 = 2;

type GroupKey = (
    Option<Sex>,
    Option<AgeRange>,
    Option<QualRange>,
    Discipline,
    Option<WeightClass>,
);

fn key_of(d: &Division) -> GroupKey {
    (d.sex, d.age, d.qual, d.discipline, d.weight)
}

fn table(dir: &Path, name: &str) -> String {
    read_cp1251_or_utf8(&dir.join(name)).expect("dump table is readable")
}

fn settings_2025() -> TournamentSettings {
    let day = Date::new(2025, 11, 16).expect("valid date");
    TournamentSettings {
        start_date: day,
        end_date: day,
        age_rule: AgeRule::ByYear,
        power_events: vec![Discipline::Breaking],
        power_format: ScoredFormat::five_strikes(),
        ..TournamentSettings::default()
    }
}

#[test]
fn grouping_matches_2025_within_known_manual_edits() {
    let Some(dir) = dump_dir() else {
        eprintln!("skipped: no legacy dump");
        return;
    };
    let contest = parse_nodes(&table(&dir, "twdcontest.txt"));
    let ages = parse_nodes(&table(&dir, "twdages.txt"));
    let scheme = scheme_from_nodes(&ages, SCHEME_2025);
    let settings = settings_2025();
    let (_, entries) = entries_from_contest(&contest, CONTEST_2025);
    let grouping = assign(
        &GroupingInput {
            settings: &settings,
            scheme: &scheme,
            entries: &entries,
            teams: &[],
        },
        1,
        1,
    );

    let mut exact: BTreeSet<(i64, GroupKey)> = BTreeSet::new();
    for d in &grouping.divisions {
        for e in &d.entrants {
            if let Participant::Athlete(id) = e.participant {
                exact.insert((id.0, key_of(d)));
            }
        }
    }
    let category_keys: BTreeMap<CategoryId, GroupKey> = scheme
        .age_groups
        .iter()
        .flat_map(|g| {
            g.categories.iter().map(move |c| {
                let key = (
                    Some(g.sex),
                    Some(g.age),
                    Some(c.qual),
                    c.discipline,
                    c.weight,
                );
                (c.id, key)
            })
        })
        .collect();
    let in_scheme: BTreeSet<GroupKey> = category_keys.values().copied().collect();
    // Where several categories fit, the core takes the narrowest; the legacy group being another
    // candidate is a difference of rule, not of eligibility.
    let mut chosen: BTreeSet<(i64, GroupKey)> = BTreeSet::new();
    let mut candidates: BTreeSet<(i64, GroupKey)> = BTreeSet::new();
    for p in &grouping.auto_placed {
        if let Participant::Athlete(id) = p.participant {
            chosen.insert((id.0, category_keys[&p.chosen]));
            candidates.extend(p.candidates.iter().map(|c| (id.0, category_keys[c])));
        }
    }

    let by_id: BTreeMap<i64, &AthleteEntry> = entries.iter().map(|e| (e.id.0, e)).collect();
    let placements = legacy_placements(&contest, CONTEST_2025);
    let (mut same, mut narrowest_agrees, mut narrowest_differs, mut merged) = (0, 0, 0, 0);
    let mut unmatched = Vec::new();
    let mut unmatched_but_fitting = 0;
    for &(entry, group) in &placements {
        let attrs = legacy_group_attrs(&contest, group);
        let key = key_of(&attrs);
        if !in_scheme.contains(&key) {
            merged += 1;
        } else if chosen.contains(&(entry, key)) {
            narrowest_agrees += 1;
        } else if exact.contains(&(entry, key)) {
            same += 1;
        } else if candidates.contains(&(entry, key)) {
            narrowest_differs += 1;
        } else {
            unmatched.push((entry, group));
            if by_id
                .get(&entry)
                .is_some_and(|e| fits_group(e, &attrs, &settings))
            {
                unmatched_but_fitting += 1;
            }
        }
    }
    let matched = same + narrowest_agrees + narrowest_differs;
    let unassigned_reasons: BTreeMap<&str, usize> =
        grouping
            .unassigned
            .iter()
            .fold(BTreeMap::new(), |mut counts, u| {
                *counts.entry(reason_name(&u.reason)).or_default() += 1;
                counts
            });
    println!(
        "placements {} same {same} narrowest agrees {narrowest_agrees} narrowest differs \
         {narrowest_differs} merged {merged} unmatched {} of which fitting \
         {unmatched_but_fitting}; auto placed {}",
        placements.len(),
        unmatched.len(),
        grouping.auto_placed.len()
    );
    println!("unmatched (entry, group): {unmatched:?}");
    println!("unassigned: {unassigned_reasons:?}");

    assert_eq!(placements.len(), 301);
    // Lowered from 291, which 08 §1.3 counts for the age rule alone. The secretary merged or edited
    // 36 of the 60 groups, so 187 placements have no scheme category to compare with, and 12 of the
    // other 114 were moved by hand into a group whose own weight limits they break. Measured: 79
    // same + 23 where several categories fit = 102, and 102 + 187 merged = 289 of 301.
    assert!(matched >= 102, "matched {matched} of 114");
    // Of those 23 the legacy group is the narrowest category 16 times and a wider candidate 7 times.
    assert_eq!(narrowest_agrees, 16);
    assert_eq!(narrowest_differs, 7);
    assert!(
        matched + merged >= 289,
        "explained {} of 301",
        matched + merged
    );
    // What keeps the lowered number honest: the core never disagrees with a legacy placement that
    // keeps to the limits of its own group.
    assert_eq!(unmatched_but_fitting, 0);
    assert!(
        grouping.unassigned.iter().all(|u| matches!(
            u.reason,
            UnassignedReason::NoWeightClass { .. }
                | UnassignedReason::MissingWeight
                | UnassignedReason::NoCategoryForQualification { .. }
        )),
        "unexpected reasons: {unassigned_reasons:?}"
    );
    // The 2025 scheme itself overlaps within one age group: tul single dans and 1-3 dan, tul «from
    // 2 gup» and 1 or 2 dan at ages 10-13, sparring 1-3 dan and «from 1 dan», sparring 2-1 gup and
    // 4-1 gup. Each of these goes to the narrowest category and is listed for checking.
    assert_eq!(grouping.auto_placed.len(), 82);
    assert!(
        grouping.unassigned.len() <= 15,
        "unassigned {}",
        grouping.unassigned.len()
    );
}

/// The entry keeps to every limit of the group, whatever the group's limits are.
fn fits_group(e: &AthleteEntry, group: &Division, settings: &TournamentSettings) -> bool {
    let age = e
        .birth_date
        .and_then(|birth| age_on(settings.age_rule, birth, settings.age_reference()));
    group.sex == Some(e.sex)
        && group
            .age
            .is_some_and(|r| age.is_some_and(|a| r.contains(a)))
        && group
            .qual
            .is_some_and(|r| e.qual_for(group.discipline).is_some_and(|q| r.contains(q)))
        && e.disciplines.contains(&group.discipline)
        && group
            .weight
            .is_none_or(|w| e.weight.is_some_and(|x| w.contains(x)))
}

/// The reason's name only: its fields may hold the athlete's weight or qualification.
fn reason_name(r: &UnassignedReason) -> &'static str {
    match r {
        UnassignedReason::MissingBirthDate => "MissingBirthDate",
        UnassignedReason::BirthDateInFuture => "BirthDateInFuture",
        UnassignedReason::MissingQualification => "MissingQualification",
        UnassignedReason::MissingWeight => "MissingWeight",
        UnassignedReason::NoAgeGroupForSex => "NoAgeGroupForSex",
        UnassignedReason::NoAgeGroupForAge { .. } => "NoAgeGroupForAge",
        UnassignedReason::NoCategoryForQualification { .. } => "NoCategoryForQualification",
        UnassignedReason::NoCategoryForDiscipline => "NoCategoryForDiscipline",
        UnassignedReason::NoWeightClass { .. } => "NoWeightClass",
        UnassignedReason::TeamMissingAttributes => "TeamMissingAttributes",
        UnassignedReason::TeamAttributesNotContained => "TeamAttributesNotContained",
    }
}

fn cells_by_group<'a>(
    nodes: &[Node],
    contest_id: i64,
    cells: &'a [MatchCell],
) -> BTreeMap<i64, Vec<&'a MatchCell>> {
    let groups: BTreeSet<i64> = legacy_groups(nodes, contest_id).into_iter().collect();
    let mut by_group: BTreeMap<i64, Vec<&MatchCell>> = BTreeMap::new();
    for c in cells.iter().filter(|c| groups.contains(&c.grp)) {
        by_group.entry(c.grp).or_default().push(c);
    }
    by_group
}

fn in_main_tree(c: &MatchCell) -> bool {
    c.level < 32 && u64::from(c.number) < 1u64 << c.level
}

/// A scored list keeps all its entrants in one level-0 cell position.
fn is_scored_list(cells: &[&MatchCell]) -> bool {
    cells.len() > 1 && cells.iter().all(|c| c.level == 0)
}

/// Each entrant's deepest cell of the main tree: where they started, winners are copies of it.
fn start_slots(cells: &[&MatchCell]) -> BTreeMap<i64, SlotRef> {
    let mut starts: BTreeMap<i64, SlotRef> = BTreeMap::new();
    let mut ordered: Vec<&&MatchCell> = cells
        .iter()
        .filter(|c| c.orderlink != 0 && in_main_tree(c))
        .collect();
    ordered.sort_by_key(|c| (std::cmp::Reverse(c.level), c.number));
    for c in ordered {
        starts.entry(c.orderlink).or_insert(SlotRef {
            round: c.level,
            position: c.number,
        });
    }
    starts
}

fn entrant(orderlink: i64) -> DivisionEntryId {
    DivisionEntryId(orderlink)
}

/// `Err` carries the name of the failure for the count of hand-edited brackets.
fn replay(cells: &[&MatchCell]) -> Result<Bracket, &'static str> {
    let depth = cells
        .iter()
        .filter(|c| in_main_tree(c))
        .map(|c| c.level)
        .max()
        .unwrap_or(0);
    let mut bracket = Bracket::empty(depth);
    let mut starts: Vec<(SlotRef, i64)> = start_slots(cells)
        .into_iter()
        .map(|(orderlink, slot)| (slot, orderlink))
        .collect();
    starts.sort();
    for (slot, orderlink) in starts.into_iter().rev() {
        bracket
            .place_entrant_at(slot, entrant(orderlink))
            .map_err(|_| "placement")?;
    }
    let third_place: Vec<&&MatchCell> = cells
        .iter()
        .filter(|c| c.level == THIRD_PLACE_LEVEL && !in_main_tree(c))
        .collect();
    if !third_place.is_empty() {
        bracket
            .set_third_place_match(true)
            .map_err(|_| "third place")?;
    }

    let mut wins: Vec<&&MatchCell> = cells
        .iter()
        .filter(|c| c.victory == 1 && c.level >= 1 && in_main_tree(c))
        .collect();
    wins.sort_by_key(|c| (std::cmp::Reverse(c.level), c.number));
    for c in wins {
        let key = BoutKey::Main {
            round: c.level,
            pair: c.number / 2,
        };
        let side = if c.number % 2 == 0 {
            Side::Red
        } else {
            Side::Blue
        };
        decide(&mut bracket, key, side)?;
    }
    for c in third_place.iter().filter(|c| c.victory == 1) {
        let reds = bracket.third_place.as_ref().map(|[red, _]| red.entrant);
        let side = if reds == Some(Some(entrant(c.orderlink))) {
            Side::Red
        } else {
            Side::Blue
        };
        decide(&mut bracket, BoutKey::ThirdPlace, side)?;
    }
    Ok(bracket)
}

fn decide(bracket: &mut Bracket, key: BoutKey, side: Side) -> Result<(), &'static str> {
    bracket
        .decide(key, side, WinMethod::ManualEntry)
        .map_err(|e| match e {
            BracketError::AlreadyDecided(_) => "already decided",
            BracketError::BoutNotReady(_) => "bout not ready",
            _ => "other",
        })
}

/// The legacy number of our place: 1/8 finalists are 6 there, 9-16 here.
fn legacy_number(place: Place) -> Option<u32> {
    match place {
        Place::Exact(n) => Some(u32::from(n)),
        Place::SharedThird => Some(3),
        Place::Range { from: 5, to: 8 } => Some(5),
        Place::Range { from: 9, to: 16 } => Some(6),
        _ => None,
    }
}

/// `Place` as stored: 0 means none.
fn legacy_places(cells: &[&MatchCell]) -> BTreeMap<i64, u32> {
    let mut placed = BTreeMap::new();
    for c in cells.iter().filter(|c| c.orderlink != 0 && c.place != 0) {
        placed.insert(c.orderlink, c.place);
    }
    placed
}

#[test]
fn places_match_2025_for_untouched_brackets() {
    let Some(dir) = dump_dir() else {
        eprintln!("skipped: no legacy dump");
        return;
    };
    let contest = parse_nodes(&table(&dir, "twdcontest.txt"));
    let cells = parse_matches(&table(&dir, "twdmatch.txt"));

    let (mut compared, mut skipped, mut differing) = (0, 0, 0);
    let mut skips: Vec<(i64, &str)> = Vec::new();
    let mut differences = Vec::new();
    let by_group = cells_by_group(&contest, CONTEST_2025, &cells);
    let brackets = by_group.values().filter(|c| !is_scored_list(c)).count();
    for (&group, group_cells) in by_group.iter().filter(|(_, c)| !is_scored_list(c)) {
        match replay(group_cells) {
            Err(reason) => {
                skipped += 1;
                skips.push((group, reason));
            }
            Ok(bracket) => {
                compared += 1;
                let ours: BTreeMap<i64, u32> = places(&bracket)
                    .into_iter()
                    .filter_map(|(id, place)| Some((id.0, legacy_number(place)?)))
                    .collect();
                let theirs = legacy_places(group_cells);
                if ours != theirs {
                    differing += 1;
                    let wrong = ours
                        .iter()
                        .filter(|(e, p)| theirs.get(e) != Some(p))
                        .count();
                    differences.push((group, ours.len(), theirs.len(), wrong));
                }
            }
        }
    }
    println!("brackets {brackets} compared {compared} skipped {skipped} differing {differing}");
    println!("skipped (group, failure): {skips:?}");
    println!("differing (group, ours, theirs, wrong): {differences:?}");

    assert_eq!(differing, 0, "groups with different places: {differing}");
    assert!(skipped <= 4, "skipped {skipped}");
    assert!(compared >= 40, "compared {compared} of {brackets}");
}

#[test]
fn legacy_layout_reproduces_untouched_test_groups() {
    let Some(dir) = dump_dir() else {
        eprintln!("skipped: no legacy dump");
        return;
    };
    let contest = parse_nodes(&table(&dir, "twdcontest.txt"));
    let cells = parse_matches(&table(&dir, "twdmatch.txt"));

    let (mut compared, mut touched) = (0, 0);
    let mut different = Vec::new();
    for (&group, group_cells) in &cells_by_group(&contest, CONTEST_TEST_2010, &cells) {
        let starts = start_slots(group_cells);
        if !is_canonical(group_cells, &starts) {
            touched += 1;
            continue;
        }
        compared += 1;
        let expected: BTreeSet<SlotRef> = legacy_layout(starts.len() as u32).into_iter().collect();
        let occupied: BTreeSet<SlotRef> = starts.values().copied().collect();
        if occupied != expected {
            different.push(group);
        }
    }
    println!("compared {compared} touched {touched} different {different:?}");
    assert!(different.is_empty(), "different {}", different.len());
    assert!(compared > 0);
}

/// Untouched by hand, judged without looking at which slots are occupied: the full tree for this
/// many entrants, every draw number from 1 to N exactly once, and no entrant left without a cell.
fn is_canonical(cells: &[&MatchCell], starts: &BTreeMap<i64, SlotRef>) -> bool {
    let n = starts.len();
    if n == 0 {
        return false;
    }
    let full_tree = 2 * n.next_power_of_two() - 1;
    let numbers: BTreeSet<u32> = cells
        .iter()
        .filter(|c| c.orderlink != 0)
        .map(|c| c.num)
        .collect();
    cells.len() == full_tree && numbers == (1..=n as u32).collect()
}
