//! Edits are serialized on the owning secretary. Paired mats can only claim their own work.
use champ_core::{DivisionId, DivisionState};
use champ_store::Store;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

use crate::secretary::SecretaryBoutFormat;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    /// Network operators can request a move only to their own mat.
    #[serde(default)]
    pub client: bool,
    pub divisions: Vec<Category>,
    pub mats: Vec<MatCount>,
    pub current_mat: Option<u16>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secretary: Option<SecretaryTransfer>,
    pub assignment_revision: Option<String>,
    #[serde(default)]
    pub released: bool,
    /// Mat 0 means unassign. An absent value means no confirmed handover is pending.
    #[serde(default)]
    pub pending_to: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transfer: Option<Transfer>,
    pub label: String,
    pub mat: Option<u16>,
    pub participants: usize,
    pub started: bool,
    pub on_board: bool,
    pub state: DivisionState,
    pub bout_format: Option<SecretaryBoutFormat>,
    pub format_locked: bool,
}
/// Only projected for the local secretary. A previously displayed ID and mat
/// number can be identical in an entirely different file.
#[derive(Deserialize, Serialize)]
pub struct SecretaryTransfer {
    pub key: String,
    pub version: String,
}
#[derive(Deserialize, Serialize)]
pub struct MatCount {
    pub mat: u16,
    pub categories: usize,
    pub participants: usize,
}

/// The head commits this audit record with the assignment. Mat zero identifies
/// the secretary as initiator, or an unassigned category in the from/to fields.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Transfer {
    pub seq: i64,
    pub at_ms: u64,
    pub division: i64,
    pub from_mat: u16,
    pub to_mat: u16,
    pub requested_by: u16,
    pub revision: String,
    pub previous_revision: Option<String>,
}

impl Transfer {
    pub(crate) fn log(&self, local_mat: u16) {
        tracing::info!(
            target: "champtkd_sync",
            local_mat, at_ms=self.at_ms, division=self.division, from_mat=self.from_mat,
            to_mat=self.to_mat, requested_by=self.requested_by,
            actor=if self.requested_by == 0 { "secretary" } else { "mat referee" },
            "Category transferred"
        );
    }
}

pub(crate) fn transfers(
    db: &rusqlite::Connection,
    mat: Option<u16>,
    after: i64,
    limit: i64,
) -> rusqlite::Result<Vec<Transfer>> {
    if !db.table_exists(None, "host_category_transfer")? {
        return Ok(Vec::new());
    }
    let mut statement = db.prepare(
        "SELECT seq,at_ms,division_id,from_mat,to_mat,requested_by,revision,previous_revision FROM host_category_transfer
         WHERE seq>?1 AND (?2 IS NULL OR from_mat=?2 OR to_mat=?2) ORDER BY seq DESC LIMIT ?3",
    )?;
    let rows = statement.query_map((after, mat, limit), |row| {
        Ok(Transfer {
            seq: row.get(0)?,
            at_ms: row.get::<_, i64>(1)?.max(0) as u64,
            division: row.get(2)?,
            from_mat: row.get(3)?,
            to_mat: row.get(4)?,
            requested_by: row.get(5)?,
            revision: row.get(6)?,
            previous_revision: row.get(7)?,
        })
    })?;
    rows.collect()
}

pub(crate) fn track_assignments(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    db.execute_batch(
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
         END;
         CREATE TABLE IF NOT EXISTS host_category_transfer(
            seq INTEGER PRIMARY KEY, at_ms INTEGER NOT NULL, division_id INTEGER NOT NULL,
            from_mat INTEGER NOT NULL, to_mat INTEGER NOT NULL, requested_by INTEGER NOT NULL,
            revision TEXT NOT NULL UNIQUE, previous_revision TEXT
         );",
    )
}

pub fn overview(path: &Path) -> Result<Overview, String> {
    load_overview(path, false)
}

pub fn secretary_overview(path: &Path) -> Result<Overview, String> {
    load_overview(path, true)
}

pub fn check_secretary_version(path: &Path, id: DivisionId, version: &str) -> Result<(), String> {
    let rows = secretary_overview(path)?.divisions;
    let source = rows
        .iter()
        .find(|row| row.id == id.0)
        .and_then(|row| row.secretary.as_ref())
        .ok_or("operator.assignment.missing")?;
    if source.version != version
        || rows
            .iter()
            .filter_map(|row| row.secretary.as_ref())
            .filter(|row| row.key == source.key)
            .count()
            != 1
    {
        return Err("operator.assignment.stale".into());
    }
    Ok(())
}

fn load_overview(path: &Path, secretary: bool) -> Result<Overview, String> {
    // Validate the secretary document before asking a remote mat to release.
    // Derive displayed names from the current draw, including older tournaments.
    crate::secretary::load(path)?;
    let store = Store::open(path).map_err(failure)?;
    let db = rusqlite::Connection::open(path).map_err(failure)?;
    let _ = db.busy_timeout(std::time::Duration::from_secs(5));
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
    let mut released = std::collections::BTreeSet::<i64>::new();
    let mut pending = BTreeMap::<i64, u16>::new();
    let mut latest = BTreeMap::new();
    for event in transfers(&db, None, 0, -1).map_err(failure)? {
        if revisions.get(&event.division) == Some(&event.revision) {
            latest.insert(event.division, event);
        }
    }
    if db
        .table_exists(None, "lan_assignment_release")
        .map_err(failure)?
    {
        // Loading an old secretary file must not require the LAN server to
        // have upgraded the release table first.
        let mut query =
            "SELECT r.division_id,COALESCE(r.new_mat,0),r.released FROM lan_assignment_release r
            JOIN division d ON d.id=r.division_id AND d.mat_id=r.old_mat"
                .to_owned();
        if db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('lan_assignment_release') WHERE name='claim_until')",
            [], |row| row.get::<_,bool>(0)).map_err(failure)? {
            query.push_str(" WHERE r.claim_until IS NULL OR r.claim_until>unixepoch() OR r.released=1");
        }
        let mut stmt = db.prepare(&query).map_err(failure)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get::<_, bool>(2)?))
            })
            .map_err(failure)?;
        for row in rows {
            let (id, destination, ready) = row.map_err(failure)?;
            pending.insert(id, destination);
            if ready {
                released.insert(id);
            }
        }
    }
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
    let mut ordered = snapshot.divisions;
    ordered.sort_by_key(|item| (item.mat, champ_mat::setup::queue_order(&item.division)));
    let mut shared_mats = BTreeMap::new();
    let divisions = ordered
        .into_iter()
        .map(|item| {
            let label = champ_mat::setup::category_label(&item.division, champ_mat::Lang::Ru);
            if let Some(mat) = item.mat {
                let count = mats.entry(mat).or_default();
                count.0 += 1;
                count.1 += item.division.entrants.len();
            }
            let state = crate::secretary_reports::division_state(&item);
            let assignment_revision = revisions.remove(&item.division.id.0);
            let secretary = secretary.then(|| {
                let key = crate::secretary_groups::key(&item.division);
                let mut digest = Sha256::new();
                digest.update(path.as_os_str().as_encoded_bytes());
                digest.update(item.division.id.0.to_le_bytes());
                digest.update(item.mat.unwrap_or(0).to_le_bytes());
                digest.update(key.as_bytes());
                digest.update([0]);
                digest.update(
                    assignment_revision
                        .as_deref()
                        .unwrap_or_default()
                        .as_bytes(),
                );
                digest.update([0]);
                digest.update(label.as_bytes());
                SecretaryTransfer {
                    key,
                    version: format!("{:x}", digest.finalize()),
                }
            });
            Category {
                id: item.division.id.0,
                secretary,
                assignment_revision,
                released: released.contains(&item.division.id.0),
                pending_to: pending.remove(&item.division.id.0),
                transfer: latest.remove(&item.division.id.0),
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
        client: false,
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

/// A projection for viewing only. No tournament file, documents, phone numbers
/// or assignment ownership are copied to the requesting mat.
pub fn preview(path: &Path, division: DivisionId) -> Result<serde_json::Value, String> {
    let snapshot = Store::open_read_only(path)
        .and_then(|store| store.load_results_snapshot())
        .map_err(failure)?;
    let item = snapshot
        .divisions
        .iter()
        .find(|row| row.division.id == division)
        .ok_or("operator.assignment.missing")?;
    let roster = champ_mat::Roster::build(
        &item.division,
        &snapshot.entries,
        &snapshot.teams,
        &snapshot.delegations,
    );
    let bracket = item
        .bracket
        .as_ref()
        .map(|b| champ_mat::views::printable_bracket(b, &roster));
    let entries: Vec<_> = if bracket.is_some() {
        Vec::new()
    } else {
        item.division
            .entrants
            .iter()
            .map(|e| roster.participant(e.id))
            .collect()
    };
    Ok(serde_json::json!({"bracket": bracket, "entries": entries, "mat": item.mat}))
}

pub(crate) fn for_client(mut overview: Overview, mat: u16) -> Overview {
    overview.client = true;
    overview.current_mat = Some(mat);
    overview.divisions.retain(|d| d.mat.is_some());
    for row in &mut overview.divisions {
        if row.mat != Some(mat) && row.pending_to != Some(mat) {
            row.pending_to = None;
        }
        row.transfer = row
            .transfer
            .take()
            .filter(|t| t.to_mat == mat || t.from_mat == mat);
        row.secretary = None;
        row.bout_format = None;
        row.format_locked = true;
    }
    overview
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
    claim: bool,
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
        || (claim && category.assignment_revision.as_deref() != revision)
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
    validate_assignment(path, id, mat, confirmed, expected, revision, false)?;
    crate::lan::change_assignment_by(path, id, mat, Some(0), || {
        write_assignment(path, id, mat, expected, revision, 0)
    })
}

/// Caller has authenticated the destination mat and holds the secretary action lock.
pub(crate) fn claim(
    path: &Path,
    id: DivisionId,
    mat: u16,
    confirmed: bool,
    source: u16,
    revision: Option<&str>,
) -> Result<Overview, String> {
    if source == mat || !(1..=50).contains(&source) {
        return Err("operator.assignment.stale".into());
    }
    validate_assignment(path, id, Some(mat), confirmed, Some(source), revision, true)?;
    if !confirmed {
        return Err("operator.assignment.confirmClaim".into());
    }
    crate::lan::change_assignment_by(path, id, Some(mat), Some(mat), || {
        write_assignment(path, id, Some(mat), Some(source), revision, mat)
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
    validate_assignment(path, id, mat, confirmed, expected, None, false)?;
    write_assignment(path, id, mat, expected, None, 0)
}

pub(crate) fn write_assignment(
    path: &Path,
    id: DivisionId,
    mat: Option<u16>,
    expected: Option<u16>,
    revision: Option<&str>,
    requested_by: u16,
) -> Result<Overview, String> {
    let mut db = rusqlite::Connection::open(path).map_err(failure)?;
    let _ = db.busy_timeout(std::time::Duration::from_secs(5));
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
    track_assignments(&tx).map_err(failure)?;
    let previous_revision: Option<String> = tx
        .query_row(
            "SELECT (SELECT revision FROM host_assignment_revision WHERE division_id=?1)",
            [id.0],
            |row| row.get(0),
        )
        .map_err(failure)?;
    if tx
        .execute(
            "UPDATE division SET mat_id=?1 WHERE id=?2 AND mat_id IS ?3
             AND (?4 IS NULL OR ?4=COALESCE((SELECT revision FROM host_assignment_revision WHERE division_id=?2),''))",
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
    let event = if mat != expected {
        if tx.execute(
            "INSERT INTO host_category_transfer(at_ms,division_id,from_mat,to_mat,requested_by,revision,previous_revision)
             SELECT ?1,?2,?3,?4,?5,revision,?6 FROM host_assignment_revision WHERE division_id=?2",
            (chrono::Utc::now().timestamp_millis(), id.0, expected.unwrap_or(0), mat.unwrap_or(0), requested_by, previous_revision)
        ).map_err(failure)? != 1 {
            return Err("operator.assignment.failed".into());
        }
        let event = transfers(&tx, None, 0, 1)
            .map_err(failure)?
            .pop()
            .ok_or("operator.assignment.failed")?;
        if tx
            .table_exists(None, "lan_assignment_release")
            .map_err(failure)?
        {
            tx.execute(
                "DELETE FROM lan_assignment_release WHERE division_id=?1",
                [id.0],
            )
            .map_err(failure)?;
        }
        Some(event)
    } else {
        None
    };
    tx.commit().map_err(failure)?;
    if let Some(event) = event {
        event.log(0);
    }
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
    fn secretary_transfer_uses_the_group_key_and_rejects_another_file_or_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.champ");
        let other = dir.path().join("other.champ");
        let id = tournament(&first);
        assert_eq!(id, tournament(&other));
        let store = Store::open(&first).unwrap();
        let key = crate::secretary_groups::key(&store.load_division(id).unwrap().0);
        let view = secretary_overview(&first).unwrap();
        let row = view.divisions.iter().find(|r| r.id == id.0).unwrap();
        let transfer = row.secretary.as_ref().unwrap();
        assert_eq!(transfer.key, key);
        let version = transfer.version.clone();
        let original = row.mat;
        check_secretary_version(&first, id, &version).unwrap();
        assert_eq!(
            check_secretary_version(&other, id, &version).unwrap_err(),
            "operator.assignment.stale"
        );
        assert!(for_client(view, 1)
            .divisions
            .iter()
            .all(|row| row.secretary.is_none()));
        move_from(&first, id, Some(2), false, original, None).unwrap();
        move_from(&first, id, original, false, Some(2), None).unwrap();
        assert_eq!(
            check_secretary_version(&first, id, &version).unwrap_err(),
            "operator.assignment.stale"
        );
    }

    #[test]
    fn secretary_reloads_pairing_for_existing_files_without_persisting_the_badge() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paired.champ");
        tournament(&path);
        let live = || {
            serde_json::to_value(crate::secretary::load_live_brackets(&path).unwrap().preview)
                .unwrap()
        };
        assert!(live().get("pairedMats").is_none());
        std::fs::write(
            path.with_extension("lan"),
            r#"{"code":"test","mats":{"2":"session"}}"#,
        )
        .unwrap();
        assert_eq!(live()["pairedMats"], true);
        assert!(!crate::secretary::load(&path).unwrap().preview.paired_mats);
        std::fs::write(path.with_extension("lan"), r#"{"code":"test","mats":{}}"#).unwrap();
        assert!(live().get("pairedMats").is_none());
    }

    #[test]
    fn unreadable_pairing_cannot_unlock_a_remote_assignment_on_the_secretary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paired.champ");
        let id = tournament(&path);
        let store = Store::open(&path).unwrap();
        let source = store.division_mat(id).unwrap().unwrap();
        assert!(!crate::lan::was_shared(&path, source));
        std::fs::write(path.with_extension("lan"), "{broken").unwrap();
        assert!(crate::lan::was_shared(&path, source));
        assert_eq!(
            move_from(&path, id, Some(2), false, Some(source), None)
                .err()
                .unwrap(),
            "operator.assignment.unavailable"
        );
        assert_eq!(store.division_mat(id).unwrap(), Some(source));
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
            write_assignment(&path, id, Some(3), Some(2), None, 0)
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
            write_assignment(&path, id, start, Some(2), Some(revision), 0)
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
