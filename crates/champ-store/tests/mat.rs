//! The mat's results and its state: the outbox beside the bracket, and the bout on the board.

use std::path::PathBuf;

use champ_bout::UnixMillis;
use champ_core::*;
use champ_store::{MatState, OutboxItem, Store, StoreError, SCHEMA_VERSION};
use rusqlite::Connection;

const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };

fn division(id: i64, entrants: &[DivisionEntryId]) -> Division {
    Division {
        id: DivisionId(id),
        code: None,
        name: Some(format!("Группа {id}")),
        source_category: None,
        mode: Mode::Individual,
        discipline: Discipline::Sparring(SparringVariant::Standard),
        sex: Some(Sex::Male),
        age: None,
        qual: None,
        weight: None,
        round_rules: None,
        format: DivisionFormat::Bracket,
        reporting: Reporting::NonReporting,
        tuls_per_meeting: TulsPerMeeting::One,
        tul_format: TulFormat::Standard,
        scored_format: None,
        third_place_match: false,
        entrants: entrants
            .iter()
            .map(|&id| DivisionEntry {
                id,
                participant: Participant::Athlete(EntryId(id.0)),
                draw_number: None,
            })
            .collect(),
        seq: 1,
    }
}

/// A drawn final of two, saved.
fn final_of_two(store: &mut Store) -> (Division, Bracket) {
    let ids = [DivisionEntryId(1), DivisionEntryId(2)];
    let entrants: Vec<DrawEntrant> = ids
        .iter()
        .map(|&id| DrawEntrant {
            id,
            key: None,
            seed: None,
        })
        .collect();
    let (b, _, _) = draw(&entrants, DrawMode::Spread, 1).unwrap();
    let d = division(1, &ids);
    store.save_division(&d, Some(&b), None).unwrap();
    (d, b)
}

fn red_wins(b: &mut Bracket) -> Attempt {
    let attempt = Attempt {
        seq: 1,
        scores: AttemptScores::None,
        outcome: AttemptOutcome::Winner {
            side: Side::Red,
            method: WinMethod::ManualEntry,
        },
        duration_seconds: None,
    };
    b.record_attempt(FINAL, attempt.clone()).unwrap();
    attempt
}

fn item(id: &str, payload: &str) -> OutboxItem {
    OutboxItem {
        id: id.to_string(),
        at: UnixMillis(1_762_300_000_000),
        division: DivisionId(1),
        bout: FINAL,
        attempt_seq: 1,
        journal: "bout-00001-1762300000000.jnl".to_string(),
        payload_json: payload.to_string(),
    }
}

#[test]
fn result_and_outbox_are_one_transaction() {
    let mut store = Store::open_in_memory().unwrap();
    let (d, mut b) = final_of_two(&mut store);
    red_wins(&mut b);
    store
        .save_bout_result(&d, &b, &[item("1-1-0-1", "{}")])
        .unwrap();
    let (_, stored, _) = store.load_division(d.id).unwrap();
    assert_eq!(stored.unwrap().bout(FINAL).unwrap().winner, Some(Side::Red));
    assert_eq!(store.load_outbox().unwrap(), vec![item("1-1-0-1", "{}")]);

    // A bracket the schema refuses fails the write, and the outbox row goes with it.
    let mut broken = b.clone();
    broken.depth = MAX_BRACKET_DEPTH + 1;
    assert!(store
        .save_bout_result(&d, &broken, &[item("1-1-0-2", "{}")])
        .is_err());
    assert_eq!(store.load_outbox().unwrap().len(), 1);
    // An unknown division is refused before anything is written.
    let other = division(9, &[]);
    assert!(store
        .save_bout_result(&other, &b, &[item("9-1-0-1", "{}")])
        .is_err());
    assert_eq!(store.load_outbox().unwrap().len(), 1);
}

#[test]
fn same_outbox_id_is_a_noop() {
    let mut store = Store::open_in_memory().unwrap();
    let (d, mut b) = final_of_two(&mut store);
    let before = b.clone();
    red_wins(&mut b);
    store
        .save_bout_result(&d, &b, &[item("1-1-0-1", "{}")])
        .unwrap();
    // The same row replayed later, with the bracket before the result: nothing changes.
    let mut later = item("1-1-0-1", "{}");
    later.at = UnixMillis(later.at.0 + 5_000);
    store.save_bout_result(&d, &before, &[later]).unwrap();
    let (_, stored, _) = store.load_division(d.id).unwrap();
    assert_eq!(stored.unwrap(), b);
    assert_eq!(store.load_outbox().unwrap(), vec![item("1-1-0-1", "{}")]);
}

#[test]
fn an_outbox_id_with_other_content_is_refused() {
    let mut store = Store::open_in_memory().unwrap();
    let (d, mut b) = final_of_two(&mut store);
    let before = b.clone();
    red_wins(&mut b);
    store
        .save_bout_result(&d, &b, &[item("1-1-0-1", "{}")])
        .unwrap();
    let mut other_journal = item("1-1-0-1", "{}");
    other_journal.journal = "bout-00001-1762300009999.jnl".to_string();
    for clash in [item("1-1-0-1", r#"{"other":1}"#), other_journal] {
        assert!(matches!(
            store.save_bout_result(&d, &before, &[clash]),
            Err(StoreError::DuplicateOutboxId(id)) if id == "1-1-0-1"
        ));
    }
    let (_, stored, _) = store.load_division(d.id).unwrap();
    assert_eq!(stored.unwrap(), b);
    assert_eq!(store.load_outbox().unwrap(), vec![item("1-1-0-1", "{}")]);
}

#[test]
fn a_result_of_several_rows_is_saved_whole_or_not_at_all() {
    let mut store = Store::open_in_memory().unwrap();
    let (d, mut b) = final_of_two(&mut store);
    let before = b.clone();
    store
        .save_bout_result(&d, &before, &[item("1-1-0-1", "{}")])
        .unwrap();
    red_wins(&mut b);
    // The second row clashes with a stored one: the first row and the bracket go with it.
    let rows = [item("1-1-0-2", "{}"), item("1-1-0-1", r#"{"other":1}"#)];
    assert!(store.save_bout_result(&d, &b, &rows).is_err());
    assert_eq!(store.load_outbox().unwrap(), vec![item("1-1-0-1", "{}")]);
    let (_, stored, _) = store.load_division(d.id).unwrap();
    assert_eq!(stored.unwrap(), before);
    // Both new: both rows and the bracket.
    let rows = [item("1-1-0-2", "{}"), item("1-1-0-3", "{}")];
    store.save_bout_result(&d, &b, &rows).unwrap();
    assert_eq!(store.load_outbox().unwrap().len(), 3);
    let (_, stored, _) = store.load_division(d.id).unwrap();
    assert_eq!(stored.unwrap(), b);
}

#[test]
fn outbox_keeps_the_order_and_the_third_place_key() {
    let mut store = Store::open_in_memory().unwrap();
    let (d, b) = final_of_two(&mut store);
    let mut third = item("1-3rd-0-1", "{}");
    third.bout = BoutKey::ThirdPlace;
    store
        .save_bout_result(&d, &b, &[item("1-1-0-1", "{}")])
        .unwrap();
    store.save_bout_result(&d, &b, &[third.clone()]).unwrap();
    assert_eq!(
        store.load_outbox().unwrap(),
        vec![item("1-1-0-1", "{}"), third]
    );
}

#[test]
fn schema_2_file_migrates_to_3() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tournament.db");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../migrations/0002_mandate_and_judging.sql"))
            .unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
        conn.execute(
            "INSERT INTO mat (id, name, seq) VALUES (1, 'Ковёр 1', 1)",
            [],
        )
        .unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(SCHEMA_VERSION, 5);
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(store.load_mats().unwrap().len(), 1);
    assert!(store.load_outbox().unwrap().is_empty());
    assert_eq!(store.load_mat_state().unwrap(), None);
    let (d, b) = final_of_two(&mut store);
    store
        .save_bout_result(&d, &b, &[item("1-1-0-1", "{}")])
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.load_outbox().unwrap().len(), 1);
}

#[test]
fn mat_state_round_trip() {
    let mut store = Store::open_in_memory().unwrap();
    assert_eq!(store.load_mat_state().unwrap(), None);
    let state = MatState {
        division: DivisionId(4),
        bout: BoutKey::Main { round: 3, pair: 2 },
        journal_path: PathBuf::from("journals").join("4").join("bout-00007-5.jnl"),
        on_board: true,
    };
    store.save_mat_state(Some(&state)).unwrap();
    assert_eq!(store.load_mat_state().unwrap(), Some(state.clone()));
    let third = MatState {
        bout: BoutKey::ThirdPlace,
        on_board: false,
        ..state
    };
    store.save_mat_state(Some(&third)).unwrap();
    assert_eq!(store.load_mat_state().unwrap(), Some(third));
    store.save_mat_state(None).unwrap();
    assert_eq!(store.load_mat_state().unwrap(), None);
}
