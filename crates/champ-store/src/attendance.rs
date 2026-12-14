//! Call-sheet marks follow a division, never its displayed code. A cleared
//! mark keeps its revision so an old phone cannot silently restore it.
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{path::Path, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AttendanceStatus {
    Called,
    Present,
    Absent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub division: i64,
    pub entry: i64,
    pub participant: i64,
    pub team: bool,
    pub status: Option<AttendanceStatus>,
    pub revision: u64,
    pub changed_ms: u64,
}

fn init(c: &Connection) -> rusqlite::Result<()> {
    // Saving a draw rewrites division_entry rows. Check the participant on
    // read instead of deleting attendance on a harmless draw or name edit.
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS mat_attendance(
            division_id INTEGER NOT NULL REFERENCES division(id) ON DELETE CASCADE,
            entry_id INTEGER NOT NULL, participant INTEGER NOT NULL, team INTEGER NOT NULL,
            status INTEGER, revision INTEGER NOT NULL, changed_ms INTEGER NOT NULL,
            PRIMARY KEY(division_id,entry_id))",
    )
}

fn read(c: &Connection, mat: Option<u16>, division: Option<i64>) -> rusqlite::Result<Vec<Mark>> {
    if !c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='mat_attendance')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(Vec::new());
    }
    let mut statement = c.prepare(
        "SELECT a.division_id,a.entry_id,a.participant,a.team,a.status,a.revision,a.changed_ms
         FROM mat_attendance a JOIN division d ON d.id=a.division_id
         JOIN division_entry e ON e.id=a.entry_id AND e.division_id=d.id
             AND e.participant_id=a.participant AND (e.participant_kind='team')=a.team
         WHERE (?1 IS NULL OR d.mat_id=?1) AND (?2 IS NULL OR d.id=?2)",
    )?;
    let rows = statement.query_map(params![mat, division], |r| {
        Ok(Mark {
            division: r.get(0)?,
            entry: r.get(1)?,
            participant: r.get(2)?,
            team: r.get(3)?,
            status: match r.get::<_, Option<i32>>(4)? {
                None => None,
                Some(1) => Some(AttendanceStatus::Called),
                Some(2) => Some(AttendanceStatus::Present),
                Some(3) => Some(AttendanceStatus::Absent),
                _ => return Err(rusqlite::Error::InvalidQuery),
            },
            revision: u64::try_from(r.get::<_, i64>(5)?)
                .map_err(|_| rusqlite::Error::InvalidQuery)?,
            changed_ms: u64::try_from(r.get::<_, i64>(6)?)
                .map_err(|_| rusqlite::Error::InvalidQuery)?,
        })
    })?;
    rows.collect()
}

pub fn for_division(c: &Connection, division: i64) -> rusqlite::Result<Vec<Mark>> {
    read(c, None, Some(division))
}

fn save(c: &Connection, mark: &Mark) -> rusqlite::Result<()> {
    let status = mark.status.map(|value| match value {
        AttendanceStatus::Called => 1,
        AttendanceStatus::Present => 2,
        AttendanceStatus::Absent => 3,
    });
    c.execute(
        "INSERT OR REPLACE INTO mat_attendance
             (division_id, entry_id, participant, team, status, revision, changed_ms)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            mark.division,
            mark.entry,
            mark.participant,
            mark.team,
            status,
            i64::try_from(mark.revision).map_err(|_| rusqlite::Error::InvalidQuery)?,
            i64::try_from(mark.changed_ms).map_err(|_| rusqlite::Error::InvalidQuery)?
        ],
    )?;
    Ok(())
}

/// A cancelled release may return to its source before the host received its
/// marks. Revisions increase per entrant and clears are explicit tombstones.
/// Read after the roster update so a replacement never inherits a cached mark.
pub(crate) fn receive(c: &Connection, division: i64, marks: &[Mark]) -> rusqlite::Result<()> {
    let cached = for_division(c, division)?;
    install(c, division, marks)?;
    if !cached.is_empty() {
        let revisions: std::collections::BTreeMap<_, _> = for_division(c, division)?
            .into_iter()
            .map(|m| (m.entry, m.revision))
            .collect();
        for mark in cached {
            if mark.revision > revisions.get(&mark.entry).copied().unwrap_or_default() {
                save(c, &mark)?;
            }
        }
    }
    Ok(())
}

/// Called only inside the same transaction as accepting an assignment or release.
pub fn install(c: &Connection, division: i64, marks: &[Mark]) -> rusqlite::Result<()> {
    init(c)?;
    c.execute(
        "DELETE FROM mat_attendance WHERE division_id=?1",
        [division],
    )?;
    for mark in marks.iter().filter(|m| m.division == division) {
        let valid = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM division_entry WHERE
            division_id=?1 AND id=?2 AND participant_id=?3 AND (participant_kind='team')=?4)",
            params![division, mark.entry, mark.participant, mark.team],
            |r| r.get::<_, bool>(0),
        )?;
        if valid && mark.revision > 0 && mark.revision < (1 << 53) {
            save(c, mark)?;
        }
    }
    Ok(())
}

pub fn load(path: &Path, mat: Option<u16>) -> rusqlite::Result<Vec<Mark>> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(Duration::from_millis(100))?;
    read(&c, mat, None)
}

/// None means that the seat, its owner or its revision has changed.
pub fn update(
    path: &Path,
    mat: Option<u16>,
    mark: Mark,
    expected: u64,
) -> rusqlite::Result<Option<Mark>> {
    let mut c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    // Never queue a phone judge's press behind a contended attendance write.
    c.busy_timeout(Duration::ZERO)?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    init(&tx)?;
    let current = tx
        .query_row(
            "SELECT COALESCE(a.revision,0) FROM division_entry e
        JOIN division d ON d.id=e.division_id
        LEFT JOIN mat_attendance a ON a.division_id=d.id AND a.entry_id=e.id
            AND a.participant=e.participant_id AND a.team=(e.participant_kind='team')
        WHERE d.id=?1 AND e.id=?2 AND (?3 IS NULL OR d.mat_id=?3)
            AND e.participant_id=?4 AND (e.participant_kind='team')=?5",
            params![mark.division, mark.entry, mat, mark.participant, mark.team],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    if current.and_then(|v| u64::try_from(v).ok()) != Some(expected) {
        return Ok(None);
    }
    save(&tx, &mark)?;
    tx.commit()?;
    Ok(Some(mark))
}
