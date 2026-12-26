//! The mat's results and its state: the outbox beside the bracket, and the bout on the board.

use std::path::PathBuf;

use champ_bout::UnixMillis;
use champ_core::*;
use champ_store::{AssignmentMetadata, MatState, OutboxItem, Store, StoreError, SCHEMA_VERSION};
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
        stage_format: None,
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
fn corrected_assignment_installs_complete_ordered_history_and_receipts() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("mat.champ");
    let mut store = Store::open(&path).unwrap();
    let (division, mut bracket) = final_of_two(&mut store);
    red_wins(&mut bracket);
    let prefix = item("1-authority-prefix", "{}");
    let local = item("1-original-result", "{}");
    let correction = item("1-protest", "{}");
    let mut other = item("2-unrelated-result", "{}");
    other.division = DivisionId(2);
    let other_ids = [DivisionEntryId(3), DivisionEntryId(4)];
    let other_division = self::division(2, &other_ids);
    let other_entrants = other_ids.map(|id| DrawEntrant {
        id,
        key: None,
        seed: None,
    });
    let (mut other_bracket, _, _) = draw(&other_entrants, DrawMode::Spread, 2).unwrap();
    store
        .save_division(&other_division, Some(&other_bracket), None)
        .unwrap();
    red_wins(&mut other_bracket);
    store
        .save_bout_result(
            &other_division,
            &other_bracket,
            std::slice::from_ref(&other),
        )
        .unwrap();
    store
        .save_bout_result(&division, &bracket, std::slice::from_ref(&local))
        .unwrap();
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE lan_local_result_receipt(id TEXT PRIMARY KEY);
         INSERT INTO lan_local_result_receipt VALUES ('1-original-result');",
        )
        .unwrap();
    let old_position: i64 = connection
        .query_row("SELECT MAX(pos) FROM mat_outbox", [], |row| row.get(0))
        .unwrap();

    bracket.reopen_bout(FINAL, RevertCause::Correction).unwrap();
    bracket
        .decide(FINAL, Side::Blue, WinMethod::ProtestDecision)
        .unwrap();
    let revision = (1, String::from("after-protest"));
    let incoming = [(
        division.clone(),
        Some(bracket.clone()),
        None,
        revision.clone(),
    )];
    let authority = [(
        division.id,
        vec![prefix.clone(), local.clone(), correction.clone()],
    )];
    for _ in 0..2 {
        store
            .receive_assignments(2, &[], &incoming, &[], &[], (&[], &[], &[]), &authority)
            .unwrap();
        assert_eq!(
            store.load_outbox().unwrap(),
            vec![
                other.clone(),
                prefix.clone(),
                local.clone(),
                correction.clone()
            ]
        );
        assert_eq!(
            store.load_division(division.id).unwrap().1,
            Some(bracket.clone())
        );
        assert_eq!(
            store.received_assignment_history(2).unwrap(),
            [(division.id.0, revision.clone())]
        );
        assert!(store.received_assignment_history(1).unwrap().is_empty());
        let position: i64 = connection
            .query_row("SELECT MAX(pos) FROM mat_outbox", [], |row| row.get(0))
            .unwrap();
        assert_eq!(position, old_position + 3);
    }
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(
        store.received_assignment_history(2).unwrap(),
        [(division.id.0, revision.clone())]
    );
    assert!(store.is_foreign_result_receipt(&prefix.id).unwrap());
    assert!(store.is_foreign_result_receipt(&correction.id).unwrap());
    assert!(!store.is_foreign_result_receipt(&local.id).unwrap());
    assert!(!store.is_foreign_result_receipt(&other.id).unwrap());

    for outdated in [(0, String::new()), (1, String::from("different-branch"))] {
        let incoming = [(division.clone(), Some(bracket.clone()), None, outdated)];
        let error = store
            .receive_assignments(2, &[], &incoming, &[], &[], (&[], &[], &[]), &authority)
            .unwrap_err();
        assert!(matches!(error, StoreError::AssignmentHistoryConflict));
        assert_eq!(
            store.received_assignment_history(2).unwrap(),
            [(division.id.0, revision.clone())]
        );
    }
    store
        .receive_brackets(&[(division, bracket, (2, "later-edit".into()))])
        .unwrap();
    assert!(store.received_assignment_history(2).unwrap().is_empty());
}

#[test]
fn corrected_assignment_tracks_empty_history_for_a_new_division() {
    let mut authority = Store::open_in_memory().unwrap();
    let (division, bracket) = final_of_two(&mut authority);
    let mut mat = Store::open_in_memory().unwrap();
    let revision = (1, String::from("repeat-bout"));
    let incoming = [(
        division.clone(),
        Some(bracket.clone()),
        None,
        revision.clone(),
    )];
    let history = [(division.id, Vec::new())];
    mat.receive_assignments(2, &[], &incoming, &[], &[], (&[], &[], &[]), &history)
        .unwrap();
    assert_eq!(
        mat.received_assignment_history(2).unwrap(),
        [(division.id.0, revision)]
    );
    assert_eq!(mat.load_division(division.id).unwrap().1, Some(bracket));
    assert!(mat.load_outbox().unwrap().is_empty());
}

#[test]
fn corrected_assignment_rejects_divergent_history_atomically() {
    let mut store = Store::open_in_memory().unwrap();
    let (division, bracket) = final_of_two(&mut store);
    let local = item("1-unacknowledged", "{}");
    let known = item("1-authority", "{}");
    store
        .save_bout_result(&division, &bracket, std::slice::from_ref(&local))
        .unwrap();
    let incoming = [(
        division.clone(),
        Some(bracket.clone()),
        None,
        (1, "received".into()),
    )];
    let change_journal = OutboxItem {
        journal: "different.jnl".into(),
        ..local.clone()
    };
    let conflicting_groups = [
        vec![known.clone()],                 // Locally saved result is missing.
        vec![known.clone(), change_journal], // Same ID names another journal.
        vec![local.clone(), known.clone(), known.clone()], // Duplicate authority ID.
        vec![],                              // Empty authority cannot erase results.
    ];
    for rows in conflicting_groups {
        let error = store
            .receive_assignments(
                3,
                &[],
                &incoming,
                &[],
                &[],
                (&[], &[], &[]),
                &[(division.id, rows)],
            )
            .unwrap_err();
        assert!(matches!(error, StoreError::AssignmentHistoryConflict));
        assert_eq!(store.load_outbox().unwrap(), vec![local.clone()]);
        assert_eq!(
            store.load_division(division.id).unwrap().1,
            Some(bracket.clone())
        );
        assert!(store.list_divisions_on_mat(3).unwrap().is_empty());
        assert!(store.received_assignment_history(3).unwrap().is_empty());
        assert!(!store.is_foreign_result_receipt(&known.id).unwrap());
    }
    // The history itself is admissible. A later queue conflict still rolls back both
    // its new row and the receipt written earlier in the assignment transaction.
    let unowned = AssignmentMetadata {
        id: DivisionId(99),
        code: None,
        seq: 1,
        name: None,
    };
    let valid_history = [(division.id, vec![local.clone(), known.clone()])];
    assert!(store
        .receive_assignments(
            3,
            &[],
            &incoming,
            &[unowned],
            &[],
            (&[], &[], &[]),
            &valid_history,
        )
        .is_err());
    assert_eq!(store.load_outbox().unwrap(), vec![local]);
    assert!(store.list_divisions_on_mat(3).unwrap().is_empty());
    assert!(store.received_assignment_history(3).unwrap().is_empty());
    assert!(!store.is_foreign_result_receipt(&known.id).unwrap());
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
    assert_eq!(SCHEMA_VERSION, 6);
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

#[test]
fn concurrent_writers_wait_for_busy_timeout_instead_of_failing_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("busy.champ");
    let mut first = Store::open(&path).unwrap();
    let _ = final_of_two(&mut first);
    drop(first);

    // Hold a brief write lock on a raw connection while Store writes on another thread.
    let holder = Connection::open(&path).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE;").unwrap();

    let writer_path = path.clone();
    let writer = std::thread::spawn(move || {
        let mut store = Store::open(&writer_path).unwrap();
        let state = MatState {
            division: DivisionId(1),
            bout: FINAL,
            journal_path: PathBuf::from("bout.jnl"),
            on_board: false,
        };
        store.save_mat_state(Some(&state))
    });

    std::thread::sleep(std::time::Duration::from_millis(120));
    holder.execute_batch("COMMIT;").unwrap();
    drop(holder);

    writer
        .join()
        .unwrap()
        .expect("busy_timeout should let the second writer succeed");
}
