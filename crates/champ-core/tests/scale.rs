//! Scale: 2000 entries grouped and drawn, 500 divisions of four played and ranked.
//!
//! Release target is under 1 s per phase on the development machine. The bound asserted here is
//! 5 s per phase and applies to debug builds too, so it measures wall-clock time of each phase
//! (grouping, drawing, playing, places plus standings) with `Instant`, not CPU time.

mod support;

use std::time::{Duration, Instant};

use champ_core::{
    assign, draw, places, standings, Bracket, Discipline, Division, DivisionEntry, DivisionEntryId,
    DivisionId, DrawMode, EntryId, GroupingInput, Mode, Participant, Reporting, SeparationLevel,
    Side, SparringVariant, StandingsInput, TulFormat, TulsPerMeeting, WinMethod,
};
use support::{draw_entrants, real_scheme_3256, settings_2025, synthetic_entries};

const BOUND: Duration = Duration::from_secs(5);

#[test]
fn two_thousand_entries_group_and_draw_fast() {
    let scheme = real_scheme_3256();
    let (_, entries) = synthetic_entries(2000, 1);
    let t = Instant::now();
    let g = assign(
        &GroupingInput {
            settings: &settings_2025(),
            scheme: &scheme,
            entries: &entries,
            teams: &[],
        },
        1,
        1,
    );
    let grouping = t.elapsed();
    // Plan target 300 (ruling P20) is out of reach: even a grid of every age 6-40, sex, grade and
    // weight in the 2025 scheme yields 272 unambiguous divisions, and uniform data yields 215.
    assert!(g.divisions.len() >= 200, "got {}", g.divisions.len());
    let t = Instant::now();
    let brackets: Vec<_> = g
        .divisions
        .iter()
        .map(|d| {
            draw(
                &draw_entrants(d, &entries, SeparationLevel::ClubAndRegion),
                DrawMode::Spread,
                1,
            )
            .unwrap()
        })
        .collect();
    let drawing = t.elapsed();
    assert_eq!(brackets.len(), g.divisions.len());
    eprintln!(
        "grouping {grouping:?} ({} divisions), drawing {drawing:?}",
        g.divisions.len()
    );
    assert!(grouping < BOUND, "grouping took {grouping:?}");
    assert!(drawing < BOUND, "draw took {drawing:?}");
}

fn division_of_four(i: usize) -> Division {
    Division {
        id: DivisionId(i as i64 + 1),
        code: None,
        name: None,
        source_category: None,
        mode: Mode::Individual,
        discipline: Discipline::Sparring(SparringVariant::Standard),
        sex: None,
        age: None,
        qual: None,
        weight: None,
        round_rules: None,
        format: Division::format_for(Discipline::Sparring(SparringVariant::Standard)),
        reporting: Reporting::Reporting,
        stage_format: None,
        tuls_per_meeting: TulsPerMeeting::One,
        tul_format: TulFormat::Standard,
        scored_format: None,
        third_place_match: false,
        entrants: (0..4)
            .map(|k| DivisionEntry {
                id: DivisionEntryId((i * 4 + k) as i64 + 1),
                participant: Participant::Athlete(EntryId((i * 4 + k) as i64 + 1)),
                draw_number: None,
            })
            .collect(),
        seq: i as u32,
    }
}

#[test]
fn five_hundred_divisions_of_four() {
    let (_, entries) = synthetic_entries(2000, 2);
    let mut divisions: Vec<(Division, Bracket)> = (0..500)
        .map(|i| {
            let d = division_of_four(i);
            let (bracket, numbers, _) = draw(
                &draw_entrants(&d, &entries, SeparationLevel::ClubAndRegion),
                DrawMode::Spread,
                u64::from(d.seq),
            )
            .unwrap();
            let mut d = d;
            for (id, number) in numbers {
                if let Some(e) = d.entrants.iter_mut().find(|e| e.id == id) {
                    e.draw_number = Some(number);
                }
            }
            (d, bracket)
        })
        .collect();

    let t = Instant::now();
    for (_, bracket) in &mut divisions {
        while let Some(&key) = bracket.pending_bouts().first() {
            bracket
                .decide(key, Side::Red, WinMethod::ManualEntry)
                .unwrap();
        }
    }
    let playing = t.elapsed();

    let t = Instant::now();
    for (d, bracket) in &divisions {
        let table = places(bracket);
        assert_eq!(table.len(), 4);
        assert_eq!(table.len(), d.entrants.len());
    }
    let settings = settings_2025();
    let rows = standings(
        &StandingsInput {
            divisions: &divisions,
            scored: &[],
            entries: &entries,
            teams: &[],
        },
        &settings.standings,
    );
    let ranking = t.elapsed();
    eprintln!(
        "playing {playing:?}, places and standings {ranking:?} ({} rows)",
        rows.len()
    );
    assert!(!rows.is_empty());
    assert!(playing < BOUND, "playing took {playing:?}");
    assert!(ranking < BOUND, "places and standings took {ranking:?}");
}
