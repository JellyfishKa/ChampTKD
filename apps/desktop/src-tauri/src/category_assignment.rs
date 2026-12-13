//! Host assignment edits preserve every result; only the owning secretary can invoke them.
use champ_core::{DivisionId, DivisionState};
use champ_store::Store;
use serde::Serialize;
use std::{collections::BTreeMap, path::Path};

use crate::secretary::SecretaryBoutFormat;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub divisions: Vec<Category>,
    pub mats: Vec<MatCount>,
    pub current_mat: Option<u16>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: i64,
    pub assignment_revision: Option<String>,
    pub label: String,
    pub mat: Option<u16>,
    pub participants: usize,
    pub started: bool,
    pub on_board: bool,
    pub state: DivisionState,
    pub bout_format: Option<SecretaryBoutFormat>,
    pub format_locked: bool,
}
#[derive(Serialize)]
pub struct MatCount {
    pub mat: u16,
    pub categories: usize,
    pub participants: usize,
}

pub fn overview(path: &Path) -> Result<Overview, String> {
    let document = crate::secretary::load(path)?;
    let store = Store::open(path).map_err(failure)?;
    let db = rusqlite::Connection::open(path).map_err(failure)?;
    let mut revisions: BTreeMap<i64, String> = if db
        .table_exists(None, "host_assignment_revision")
        .map_err(failure)?
    {
        let mut stmt = db
            .prepare("SELECT division_id, revision FROM host_assignment_revision")
            .map_err(failure)?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(failure)?;
        rows.collect::<Result<_, _>>().map_err(failure)?
    } else {
        BTreeMap::new()
    };
    let active = store.load_mat_state().map_err(failure)?;
    let snapshot = store.load_results_snapshot().map_err(failure)?;
    let mut mats: BTreeMap<u16, (usize, usize)> = store
        .load_mats()
        .map_err(failure)?
        .into_iter()
        .filter_map(|mat| {
            u16::try_from(mat.id.0)
                .ok()
                .filter(|id| *id > 0)
                .map(|id| (id, (0, 0)))
        })
        .collect();
    let mut divisions_by_id: BTreeMap<_, _> = snapshot
        .divisions
        .into_iter()
        .map(|item| (item.division.id, item))
        .collect();
    let mut shared_mats = BTreeMap::new();
    let divisions = store
        .list_divisions_in_queue_order()
        .map_err(failure)?
        .into_iter()
        .filter_map(|id| divisions_by_id.remove(&id))
        .map(|item| {
            let key = crate::secretary_groups::key(&item.division);
            let mut label = document
                .preview
                .divisions
                .iter()
                .find(|d| d.id == key)
                .map(|d| d.name.clone())
                .or(item.division.name.clone())
                .unwrap_or_else(|| item.division.code.clone().unwrap_or(key));
            if let Some(code) = item
                .division
                .code
                .as_deref()
                .filter(|code| !code.is_empty())
            {
                if !label.contains(code) {
                    label = format!("{code} · {label}");
                }
            }
            if let Some(mat) = item.mat {
                let count = mats.entry(mat).or_default();
                count.0 += 1;
                count.1 += item.division.entrants.len();
            }
            let state = crate::secretary_reports::division_state(&item);
            Category {
                id: item.division.id.0,
                assignment_revision: revisions.remove(&item.division.id.0),
                label,
                mat: item.mat,
                participants: item.division.entrants.len(),
                started: matches!(state, DivisionState::Running | DivisionState::Finished),
                on_board: active
                    .as_ref()
                    .is_some_and(|state| state.division == item.division.id && state.on_board),
                state,
                bout_format: SecretaryBoutFormat::of(&item.division),
                format_locked: item.mat.is_some_and(|mat| {
                    *shared_mats
                        .entry(mat)
                        .or_insert_with(|| crate::lan::was_shared(path, mat))
                }),
            }
        })
        .collect();
    Ok(Overview {
        divisions,
        current_mat: None,
        mats: mats
            .into_iter()
            .map(|(mat, (categories, participants))| MatCount {
                mat,
                categories,
                participants,
            })
            .collect(),
    })
}

/// The caller holds the host action lock. A paired mat may have results not yet reported.
pub fn save_format(path: &Path, id: DivisionId, format: SecretaryBoutFormat) -> Result<(), String> {
    let store = Store::open(path).map_err(failure)?;
    let (division, _, _) = store
        .load_division(id)
        .map_err(|_| "operator.assignment.missing")?;
    let mat = store.division_mat(id).map_err(failure)?;
    if mat.is_some_and(|mat| crate::lan::was_shared(path, mat)) {
        return Err("operator.assignment.formatShared".into());
    }
    let key = crate::secretary_groups::key(&division);
    crate::secretary::save_bout_formats(path, BTreeMap::from([(key, format)]))?;
    Ok(())
}

fn validate_assignment(
    path: &Path,
    id: DivisionId,
    mat: Option<u16>,
    confirmed: bool,
    expected: Option<u16>,
    revision: Option<&str>,
) -> Result<(), String> {
    if mat.is_some_and(|value| !(1..=50).contains(&value)) {
        return Err("operator.assignment.invalidMat".into());
    }
    let current = overview(path)?;
    let category = current
        .divisions
        .iter()
        .find(|d| d.id == id.0)
        .ok_or("operator.assignment.missing")?;
    if category.mat != expected
        || revision.is_some_and(|r| category.assignment_revision.as_deref() != Some(r))
    {
        return Err("operator.assignment.stale".into());
    }
    if category.on_board {
        return Err("operator.assignment.onBoard".into());
    }
    if category.started && !confirmed {
        return Err("operator.assignment.confirmStarted".into());
    }
    Ok(())
}

/// The caller holds mat_actions. Check before requesting a LAN release, then
/// compare again in the write transaction before changing the secretary data.
pub fn move_from(
    path: &Path,
    id: DivisionId,
    mat: Option<u16>,
    confirmed: bool,
    expected: Option<u16>,
    revision: Option<&str>,
) -> Result<Overview, String> {
    validate_assignment(path, id, mat, confirmed, expected, revision)?;
    crate::lan::change_assignment(path, id, mat, || {
        write_assignment(path, id, mat, expected, revision)
    })
}

#[cfg(test)]
pub fn assign(
    path: &Path,
    id: DivisionId,
    mat: Option<u16>,
    confirmed: bool,
) -> Result<Overview, String> {
    let expected = Store::open(path)
        .map_err(failure)?
        .division_mat(id)
        .map_err(failure)?;
    validate_assignment(path, id, mat, confirmed, expected, None)?;
    write_assignment(path, id, mat, expected, None)
}

fn write_assignment(
    path: &Path,
    id: DivisionId,
    mat: Option<u16>,
    expected: Option<u16>,
    revision: Option<&str>,
) -> Result<Overview, String> {
    let mut db = rusqlite::Connection::open(path).map_err(failure)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(failure)?;
    let on_board: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM mat_state WHERE division_id=?1 AND on_board=1)",
            [id.0],
            |row| row.get(0),
        )
        .map_err(failure)?;
    if on_board {
        return Err("operator.assignment.onBoard".into());
    }
    let category_id: Option<i64> = tx
        .query_row(
            "SELECT source_category_id FROM division WHERE id=?1",
            [id.0],
            |row| row.get(0),
        )
        .map_err(failure)?;
    if let Some(mat) = mat {
        tx.execute(
            "INSERT OR IGNORE INTO mat(id,name,seq) VALUES(?1,?2,?1)",
            (mat, format!("Ковёр {mat}")),
        )
        .map_err(failure)?;
    }
    // Install only on the first actual move. The trigger also catches moves by
    // the secretary's day planner, even an unseen B -> C -> B round trip.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS host_assignment_revision(
            division_id INTEGER PRIMARY KEY REFERENCES division(id) ON DELETE CASCADE,
            revision TEXT NOT NULL
         );
         CREATE TRIGGER IF NOT EXISTS host_track_mat_change
         AFTER UPDATE OF mat_id ON division WHEN OLD.mat_id IS NOT NEW.mat_id
         BEGIN
           INSERT INTO host_assignment_revision(division_id, revision)
           VALUES(NEW.id, hex(randomblob(16)))
           ON CONFLICT(division_id) DO UPDATE SET revision=excluded.revision;
         END;",
    )
    .map_err(failure)?;
    if tx
        .execute(
            "UPDATE division SET mat_id=?1 WHERE id=?2 AND mat_id IS ?3
             AND (?4 IS NULL OR ?4=(SELECT revision FROM host_assignment_revision WHERE division_id=?2))",
            (mat, id.0, expected, revision),
        )
        .map_err(failure)?
        != 1
    {
        return Err("operator.assignment.stale".into());
    }
    let mut document: (
        crate::secretary::SecretaryInput,
        crate::secretary::SecretaryPreview,
    ) = serde_json::from_str(
        &tx.query_row::<String, _, _>(
            "SELECT json FROM secretary_document WHERE id=1",
            [],
            |row| row.get(0),
        )
        .map_err(failure)?,
    )
    .map_err(failure)?;
    let key = category_id.map_or_else(|| format!("manual-{}", id.0), |id| id.to_string());
    document
        .0
        .mat_by_division
        .insert(key.clone(), mat.unwrap_or(0) as u8);
    for row in &mut document.1.divisions {
        if row.id == key {
            row.mat = mat.unwrap_or(0) as u8;
        }
    }
    tx.execute(
        "UPDATE secretary_document SET json=?1 WHERE id=1",
        [serde_json::to_string(&document).map_err(failure)?],
    )
    .map_err(failure)?;
    tx.commit().map_err(failure)?;
    overview(path)
}

pub fn owns_open_tournament(
    secretary: Option<&Path>,
    opened: Option<&Path>,
    practice: bool,
    client: bool,
) -> bool {
    if practice || client {
        return false;
    }
    match (secretary, opened) {
        (Some(a), Some(b)) => a
            .canonicalize()
            .ok()
            .zip(b.canonicalize().ok())
            .is_some_and(|(a, b)| a == b),
        _ => false,
    }
}
fn failure(error: impl std::fmt::Display) -> String {
    tracing::error!(%error,"category assignment failed");
    "operator.assignment.failed".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tournament(path: &Path) -> DivisionId {
        let input = serde_json::from_value(serde_json::json!({"name":"Test cup", "signups":"Имя\tКлуб\tГод рождения\tПол\tВес, кг\nИванов Иван\tСевер\t2010\tМ\t60\nПетров Пётр\tЮг\t2010\tМ\t60"})).unwrap();
        crate::secretary::prepare(path, input).unwrap();
        Store::open(path).unwrap().list_divisions().unwrap()[0]
    }
    #[test]
    fn stale_move_cannot_undo_a_later_reassignment_or_unassignment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cup.champ");
        let id = tournament(&path);
        let mat = || Store::open(&path).unwrap().division_mat(id).unwrap();
        let start = mat();
        move_from(&path, id, Some(2), false, start, None).unwrap();
        move_from(&path, id, Some(3), false, Some(2), None).unwrap();
        assert_eq!(
            move_from(&path, id, start, true, Some(2), None)
                .err()
                .unwrap(),
            "operator.assignment.stale"
        );
        assert_eq!(mat(), Some(3));
        move_from(&path, id, None, false, Some(3), None).unwrap();
        assert_eq!(
            write_assignment(&path, id, Some(3), Some(2), None)
                .err()
                .unwrap(),
            "operator.assignment.stale"
        );
        assert_eq!(mat(), None);
        move_from(&path, id, Some(3), false, None, None).unwrap();
        assert_eq!(mat(), Some(3));
    }

    #[test]
    fn undo_rejects_an_unseen_round_trip_through_another_mat() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cup.champ");
        let id = tournament(&path);
        let start = Store::open(&path).unwrap().division_mat(id).unwrap();
        let result = move_from(&path, id, Some(2), false, start, None).unwrap();
        let revision = result
            .divisions
            .iter()
            .find(|row| row.id == id.0)
            .unwrap()
            .assignment_revision
            .as_deref()
            .unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute("INSERT OR IGNORE INTO mat(id,name,seq) VALUES(3,'C',3)", [])
            .unwrap();
        for next in [3, 2] {
            db.execute("UPDATE division SET mat_id=?1 WHERE id=?2", (next, id.0))
                .unwrap();
        }
        assert_eq!(
            move_from(&path, id, start, true, Some(2), Some(revision))
                .err()
                .unwrap(),
            "operator.assignment.stale"
        );
        assert_eq!(
            write_assignment(&path, id, start, Some(2), Some(revision))
                .err()
                .unwrap(),
            "operator.assignment.stale"
        );
        let now = overview(&path).unwrap();
        let current = now.divisions.iter().find(|row| row.id == id.0).unwrap();
        assert_eq!(current.mat, Some(2));
        let fresh = current.assignment_revision.as_deref().unwrap();
        assert_ne!(fresh, revision);
        move_from(&path, id, start, false, Some(2), Some(fresh)).unwrap();
    }

    #[test]
    fn authority_requires_own_existing_tournament_and_real_host_mat() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cup.champ");
        std::fs::write(&path, "").unwrap();
        assert!(owns_open_tournament(Some(&path), Some(&path), false, false));
        assert!(!owns_open_tournament(Some(&path), Some(&path), true, false));
        assert!(!owns_open_tournament(Some(&path), Some(&path), false, true));
        assert!(!owns_open_tournament(None, Some(&path), false, false));
        assert!(!owns_open_tournament(
            Some(&path),
            Some(&dir.path().join("other.champ")),
            false,
            false
        ));
    }
    #[test]
    fn assignment_preserves_results_codes_and_unassigned_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cup.champ");
        let id = tournament(&path);
        let mut store = Store::open(&path).unwrap();
        let key = crate::secretary_groups::key(&store.load_division(id).unwrap().0);
        let plan =
            serde_json::from_value(serde_json::json!({"categoryCodes": {key.clone(): "10101"}}))
                .unwrap();
        crate::secretary::save_plan(&path, plan).unwrap();
        let (division, bracket, _) = store.load_division(id).unwrap();
        assert_eq!(division.code.as_deref(), Some("10101"));
        assert!(overview(&path)
            .unwrap()
            .divisions
            .iter()
            .find(|d| d.id == id.0)
            .unwrap()
            .label
            .contains("10101"));
        let mut bracket = bracket.unwrap();
        let bout = bracket.pending_bouts()[0];
        bracket
            .decide(
                bout,
                champ_core::Side::Red,
                champ_core::WinMethod::ManualEntry,
            )
            .unwrap();
        store
            .save_division(&division, Some(&bracket), None)
            .unwrap();
        let before = serde_json::to_value(store.load_division(id).unwrap()).unwrap();
        assert_eq!(
            assign(&path, id, Some(2), false).err().unwrap(),
            "operator.assignment.confirmStarted"
        );
        let changed = assign(&path, id, Some(2), true).unwrap();
        assert_eq!(
            changed.divisions.iter().find(|d| d.id == id.0).unwrap().mat,
            Some(2)
        );
        assert_eq!(
            serde_json::to_value(store.load_division(id).unwrap()).unwrap(),
            before
        );
        assign(&path, id, None, true).unwrap();
        let document = crate::secretary::load(&path).unwrap();
        let key = crate::secretary_groups::key(&division);
        assert_eq!(document.input.mat_by_division.get(&key), Some(&0));
        assert_eq!(
            overview(&path)
                .unwrap()
                .divisions
                .iter()
                .find(|d| d.id == id.0)
                .unwrap()
                .mat,
            None
        );
        assert_eq!(
            serde_json::to_value(store.load_division(id).unwrap()).unwrap(),
            before
        );
    }
    #[test]
    fn live_bout_and_invalid_destination_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cup.champ");
        let id = tournament(&path);
        let mut store = Store::open(&path).unwrap();
        let (_, bracket, _) = store.load_division(id).unwrap();
        let bout = bracket.unwrap().pending_bouts()[0];
        store
            .save_mat_state(Some(&champ_store::MatState {
                division: id,
                bout,
                journal_path: "live.jsonl".into(),
                on_board: true,
            }))
            .unwrap();
        assert_eq!(
            assign(&path, id, None, true).err().unwrap(),
            "operator.assignment.onBoard"
        );
        assert_eq!(
            assign(&path, id, Some(0), true).err().unwrap(),
            "operator.assignment.invalidMat"
        );
        assert_eq!(
            assign(&path, id, Some(51), true).err().unwrap(),
            "operator.assignment.invalidMat"
        );
    }
    #[test]
    fn saving_format_checks_live_category_and_keeps_draw() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("formats.champ");
        let id = tournament(&path);
        let mut store = Store::open(&path).unwrap();
        let bracket = store.load_division(id).unwrap().1.unwrap();
        let format = SecretaryBoutFormat::Sparring {
            later: None,
            rounds: 1,
            round_seconds: 90,
            fixed_rounds: false,
        };
        let original_revision = store.bracket_revision(id).unwrap();
        store
            .save_mat_state(Some(&champ_store::MatState {
                division: id,
                bout: bracket.pending_bouts()[0],
                journal_path: "live.jsonl".into(),
                on_board: true,
            }))
            .unwrap();
        assert_eq!(
            save_format(&path, id, format.clone()).unwrap_err(),
            "secretary.errors.alreadyStarted"
        );
        assert_eq!(store.bracket_revision(id).unwrap(), original_revision);
        store.save_mat_state(None).unwrap();
        save_format(&path, id, format.clone()).unwrap();
        let listed = overview(&path).unwrap();
        assert_eq!(listed.divisions[0].bout_format, Some(format));
        assert_eq!(listed.divisions[0].state, DivisionState::Drawn);
        assert_eq!(store.load_division(id).unwrap().1, Some(bracket));
        assert_eq!(
            store.bracket_revision(id).unwrap().0,
            original_revision.0 + 1
        );
    }

    #[test]
    fn overview_follows_the_actual_mat_queue_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.champ");
        let input = serde_json::from_value(serde_json::json!({
            "name": "Test order",
            "signups": "Имя\tКлуб\tГод рождения\tПол\tВес, кг\nИванов Иван\tСевер\t2010\tМ\t60\nПетров Пётр\tЮг\t2010\tМ\t60\nСидоров Сидор\tСевер\t2010\tМ\t70\nОрлов Олег\tЮг\t2010\tМ\t70"
        })).unwrap();
        crate::secretary::prepare(&path, input).unwrap();
        let store = Store::open(&path).unwrap();
        let ids = store.list_divisions().unwrap();
        assert_eq!(ids.len(), 2);
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute("UPDATE division SET seq=2 WHERE id=?1", [ids[0].0])
            .unwrap();
        db.execute("UPDATE division SET seq=1 WHERE id=?1", [ids[1].0])
            .unwrap();
        let mats = store.list_divisions_on_mat(1).unwrap();
        assert_eq!(mats, vec![ids[1], ids[0]]);
        let listed: Vec<_> = overview(&path)
            .unwrap()
            .divisions
            .into_iter()
            .map(|category| DivisionId(category.id))
            .collect();
        assert_eq!(listed, mats);
    }

    #[test]
    fn moving_other_category_and_refresh_preserve_active_host_session() {
        use champ_bout::{BoutSetup, Emulator, Ticks, UnixMillis, ROUND_PRESETS};
        use champ_mat::{DeviceSlot, MatCommand, MatSession};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live.champ");
        let input = serde_json::from_value(serde_json::json!({"name":"Live cup", "signups":"Имя\tКлуб\tГод рождения\tПол\tВес, кг\nИванов Иван\tСевер\t2010\tМ\t60\nПетров Пётр\tЮг\t2010\tМ\t60\nСидоров Сидор\tСевер\t2010\tМ\t70\nОрлов Олег\tЮг\t2010\tМ\t70"})).unwrap();
        crate::secretary::prepare(&path, input).unwrap();
        let store = Store::open(&path).unwrap();
        let ids = store.list_divisions().unwrap();
        assert_eq!(ids.len(), 2);
        let id = ids[0];
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute("INSERT INTO mat(id,name,seq) VALUES(2,'Other',2)", [])
            .unwrap();
        c.execute("UPDATE division SET mat_id=2 WHERE id=?1", [ids[1].0])
            .unwrap();
        let mut emulator = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        emulator.power_on(Ticks(0));
        let mut session = MatSession::open_on_mat(
            store,
            dir.path().join("journals"),
            DeviceSlot::Emulator(emulator),
            Box::new(|_| unreachable!()),
            UnixMillis(1),
            Some(2),
        )
        .unwrap();
        session
            .handle(MatCommand::ShowOnBoard, UnixMillis(2))
            .unwrap();
        session.pump(UnixMillis(2));
        let selected = session.selected();
        let board = serde_json::to_value(session.board_view()).unwrap();
        let saved = Store::open(&path).unwrap().load_mat_state().unwrap();
        assign(&path, id, Some(3), false).unwrap();
        session.handle(MatCommand::Refresh, UnixMillis(3)).unwrap();
        assert_eq!(session.selected(), selected);
        assert_eq!(serde_json::to_value(session.board_view()).unwrap(), board);
        assert!(session.journal().is_some());
        assert_eq!(
            Store::open(&path)
                .unwrap()
                .load_mat_state()
                .unwrap()
                .map(|s| (s.division, s.bout, s.journal_path, s.on_board)),
            saved.map(|s| (s.division, s.bout, s.journal_path, s.on_board))
        );
    }
}
