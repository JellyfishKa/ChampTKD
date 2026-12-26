//! The public store: opening, one transaction per write, core operations applied in place.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use champ_bout::UnixMillis;
use champ_core::{
    apply_protest_decision, record_protest_on_scored, AthleteEntry, Attempt, AutoPlacement,
    BoutKey, Bracket, Brigade, CategoryScheme, Correction, Delegation, Disqualification, Division,
    DivisionEntryId, DivisionId, DqEffect, DqScope, DqWorld, Judge, LdjFile, Mat, MedicalAdmission,
    Participant, Protest, ProtestDecision, ProtestEffect, ProtestError, ProtestId, ReroundBasis,
    SchemeId, ScoredList, Side, StrikeResult, Team, Timestamp, TournamentSettings,
    TulMeetingStatus, TulPass, WeighIn,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use thiserror::Error;

use crate::{mapping, migrations};

/// Officials named in the tournament's printed and exported reports.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportOfficials {
    pub chief_judge: String,
    pub chief_secretary: String,
}

impl ReportOfficials {
    pub fn is_complete(&self) -> bool {
        !self.chief_judge.trim().is_empty() && !self.chief_secretary.trim().is_empty()
    }
}

/// A report reads every aggregate in one SQLite snapshot, even while a mat writes results.
pub struct ResultsSnapshot {
    /// Last durable outbox position in the same database snapshot as the results.
    pub revision: i64,
    pub settings: TournamentSettings,
    pub officials: ReportOfficials,
    pub entries: Vec<AthleteEntry>,
    pub teams: Vec<Team>,
    pub delegations: Vec<Delegation>,
    pub divisions: Vec<ResultsDivision>,
}

#[path = "secretary_protests.rs"]
mod secretary_protests;
pub use secretary_protests::{SecretaryProtestImpact, SecretaryProtestRecord};

pub type AssignmentDivision = (Division, Option<Bracket>, Option<ScoredList>, (i64, String));

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AssignmentMetadata {
    pub id: DivisionId,
    pub code: Option<String>,
    pub seq: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

pub struct ResultsDivision {
    pub division: Division,
    pub mat: Option<u16>,
    pub bracket: Option<Bracket>,
    pub scored: Option<ScoredList>,
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("{0}")]
    SecretaryProtest(&'static str),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("schema version {found} is newer than supported {supported}")]
    NewerSchema { found: u32, supported: u32 },
    #[error("not found: {0}")]
    NotFound(String),
    #[error(transparent)]
    Domain(#[from] champ_core::BracketError),
    #[error(transparent)]
    Division(#[from] champ_core::DivisionError),
    #[error(transparent)]
    Scored(#[from] champ_core::ScoredError),
    #[error(transparent)]
    Protest(#[from] champ_core::ProtestError),
    #[error(transparent)]
    Mandate(#[from] champ_core::MandateError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// A stored value the core does not accept, or an aggregate the schema cannot hold. The text
    /// names the column, never the value: values may be personal data.
    #[error("corrupt data: {0}")]
    Corrupt(String),
    #[error(transparent)]
    Tournament(#[from] champ_core::TournamentError),
    /// The journal id is taken by a row with other content; the journal never changes a row.
    #[error("journal id {0} is taken by another record")]
    DuplicateJournalId(i64),
    /// An outbox id is stored with other content: two results would share a row.
    #[error("outbox id {0} is taken by another result")]
    DuplicateOutboxId(String),
    #[error("the mat's retained history conflicts with the secretary's assignment")]
    AssignmentHistoryConflict,
    #[error("the category has already started")]
    DivisionAlreadyStarted,
    /// SQLite answers with the mode it really took, so a file that cannot run WAL is seen here.
    #[error("journal mode is {found}, expected {expected}")]
    JournalMode {
        found: String,
        expected: &'static str,
    },
}

/// The tables `next_id` serves (ruling P17).
const ID_TABLES: [&str; 17] = [
    "category_scheme",
    "age_group",
    "category",
    "mat",
    "delegation",
    "athlete_entry",
    "team",
    "division",
    "division_entry",
    "weigh_in",
    "medical_admission",
    "entry_correction",
    "protest",
    "disqualification",
    "judge",
    "brigade",
    "ldj_file",
];

/// `(table, source, column, filter)`: `source.column` keeps ids of `table` with no foreign key, so
/// it can outlive the row. Such an id must not be issued again, or a new row would inherit the old
/// records (ruling P42). `filter` picks the rows whose column means this table.
const UNKEYED_REFERENCES: [(&str, &str, &str, &str); 11] = [
    ("division", "protest", "division_id", ""),
    ("division", "disqualification", "origin_division_id", ""),
    ("athlete_entry", "medical_admission", "entry_id", ""),
    ("athlete_entry", "entry_correction", "entry_id", ""),
    ("athlete_entry", "disqualification", "entry_id", ""),
    (
        "athlete_entry",
        "division_entry",
        "participant_id",
        "WHERE participant_kind = 'athlete'",
    ),
    (
        "team",
        "division_entry",
        "participant_id",
        "WHERE participant_kind = 'team'",
    ),
    ("ldj_file", "athlete_entry", "source_file_id", ""),
    (
        "athlete_entry",
        "auto_placement",
        "participant_id",
        "WHERE participant_kind = 'athlete'",
    ),
    (
        "team",
        "auto_placement",
        "participant_id",
        "WHERE participant_kind = 'team'",
    ),
    ("category", "auto_placement", "chosen_category_id", ""),
];

/// What SQLite reports for a file opened in WAL, and for a database in memory, which has no WAL.
const JOURNAL_MODE_FILE: &str = "wal";
const JOURNAL_MODE_MEMORY: &str = "memory";

/// The bracket a division that has neither bracket nor list stands in with: it holds nobody, so the
/// core reports the person as `not_drawn` and changes nothing. It is never written.
const DRAFT_BRACKET_DEPTH: u8 = 1;

#[derive(Debug)]
pub struct Store {
    conn: Connection,
    /// Every read fails while set, for the tests of crates that read the store.
    #[cfg(any(test, feature = "test-support"))]
    fail_reads: std::cell::Cell<bool>,
}

const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

impl Store {
    /// Creates the file if needed, sets WAL, foreign keys and full sync, migrates. A file from a
    /// newer version is refused before anything in it changes.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        Store::prepare(Connection::open(path)?, JOURNAL_MODE_FILE)
    }

    /// Opens an existing tournament without creating or migrating the file.
    pub fn open_read_only(path: &Path) -> Result<Store, StoreError> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        migrations::check_supported(&conn)?;
        Ok(Store {
            conn,
            #[cfg(any(test, feature = "test-support"))]
            fail_reads: std::cell::Cell::new(false),
        })
    }

    pub fn open_in_memory() -> Result<Store, StoreError> {
        Store::prepare(Connection::open_in_memory()?, JOURNAL_MODE_MEMORY)
    }

    fn prepare(mut conn: Connection, expected_mode: &'static str) -> Result<Store, StoreError> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        migrations::check_supported(&conn)?;
        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
        if mode != expected_mode {
            return Err(StoreError::JournalMode {
                found: mode,
                expected: expected_mode,
            });
        }
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        migrations::apply(&mut conn)?;
        Ok(Store {
            conn,
            #[cfg(any(test, feature = "test-support"))]
            fail_reads: std::cell::Cell::new(false),
        })
    }

    pub fn schema_version(&self) -> Result<u32, StoreError> {
        migrations::user_version(&self.conn)
    }

    /// Writes a self-contained, consistent copy of this database to `target` using `VACUUM INTO`.
    pub fn vacuum_into(&self, target: &Path) -> Result<(), StoreError> {
        let dest = target
            .to_str()
            .ok_or_else(|| StoreError::Corrupt("non-UTF-8 backup destination path".into()))?;
        self.conn.execute("VACUUM INTO ?1", [dest])?;
        Ok(())
    }

    /// One write transaction. Foreign keys are checked at its commit, so a list can be replaced
    /// whole; a row removed while others still point at it fails the commit and changes nothing.
    fn write<T>(
        &mut self,
        work: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.pragma_update(None, "defer_foreign_keys", true)?;
        let value = work(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    /// One read transaction, so that an aggregate read over several tables is consistent.
    fn read<T>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        #[cfg(any(test, feature = "test-support"))]
        if self.fail_reads.get() {
            return Err(StoreError::Corrupt("reads made to fail".into()));
        }
        let tx = self.conn.unchecked_transaction()?;
        work(&tx)
    }

    /// Makes every read fail, or read again.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_reads(&self, on: bool) {
        self.fail_reads.set(on);
    }

    /// Settings that do not validate are refused and nothing changes.
    pub fn save_settings(&mut self, s: &TournamentSettings) -> Result<(), StoreError> {
        s.validate()?;
        self.write(|c| mapping::write_settings(c, s))
    }

    pub fn load_settings(&self) -> Result<TournamentSettings, StoreError> {
        self.read(mapping::read_settings)
    }

    pub fn save_report_officials(&mut self, officials: &ReportOfficials) -> Result<(), StoreError> {
        self.write(|connection| {
            // An additive extension. Older builds can still open this file.
            connection.execute_batch(
                "CREATE TABLE IF NOT EXISTS tournament_report_officials (
                     id INTEGER PRIMARY KEY CHECK (id = 1),
                     chief_judge TEXT NOT NULL,
                     chief_secretary TEXT NOT NULL
                 );",
            )?;
            connection.execute(
                "INSERT INTO tournament_report_officials (id, chief_judge, chief_secretary)
                 VALUES (1, ?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET chief_judge = excluded.chief_judge,
                     chief_secretary = excluded.chief_secretary",
                (
                    officials.chief_judge.trim(),
                    officials.chief_secretary.trim(),
                ),
            )?;
            Ok(())
        })
    }

    pub fn load_report_officials(&self) -> Result<ReportOfficials, StoreError> {
        self.read(read_report_officials)
    }

    pub fn save_scheme(&mut self, s: &CategoryScheme) -> Result<(), StoreError> {
        self.write(|c| mapping::write_scheme(c, s))
    }

    pub fn load_scheme(&self, id: SchemeId) -> Result<CategoryScheme, StoreError> {
        self.read(|c| mapping::read_scheme(c, id))
    }

    pub fn save_delegations(&mut self, d: &[Delegation]) -> Result<(), StoreError> {
        self.write(|c| mapping::write_delegations(c, d))
    }

    pub fn load_delegations(&self) -> Result<Vec<Delegation>, StoreError> {
        self.read(mapping::read_delegations)
    }

    pub fn save_entries(&mut self, e: &[AthleteEntry]) -> Result<(), StoreError> {
        self.write(|c| mapping::write_entries(c, e))
    }

    /// Save secretary corrections and their displayed audit history together.
    pub fn save_entries_with_secretary_document(
        &mut self,
        entries: &[AthleteEntry],
        document: &str,
    ) -> Result<(), StoreError> {
        self.write(|connection| {
            mapping::write_entries(connection, entries)?;
            connection.execute(
                "UPDATE secretary_document SET json = ?1 WHERE id = 1",
                [document],
            )?;
            Ok(())
        })
    }

    pub fn load_entries(&self) -> Result<Vec<AthleteEntry>, StoreError> {
        self.read(mapping::read_entries)
    }

    pub fn save_teams(&mut self, t: &[Team]) -> Result<(), StoreError> {
        self.write(|c| mapping::write_teams(c, t))
    }

    pub fn load_teams(&self) -> Result<Vec<Team>, StoreError> {
        self.read(mapping::read_teams)
    }

    /// The whole list: the rows of the last `assign` replace those of the one before.
    pub fn save_auto_placements(&mut self, list: &[AutoPlacement]) -> Result<(), StoreError> {
        self.write(|c| mapping::write_auto_placements(c, list))
    }

    /// In the order saved.
    pub fn load_auto_placements(&self) -> Result<Vec<AutoPlacement>, StoreError> {
        self.read(mapping::read_auto_placements)
    }

    /// Replaces the bracket and scored rows of this division; an existing `mat_id` stays (ruling
    /// P18).
    pub fn save_division(
        &mut self,
        d: &Division,
        b: Option<&Bracket>,
        s: Option<&ScoredList>,
    ) -> Result<(), StoreError> {
        self.write(|c| {
            mapping::write_division(c, d)?;
            mapping::write_bracket(c, d.id, b)?;
            mapping::write_scored(c, d.id, s)
        })
    }

    pub fn load_division(
        &self,
        id: DivisionId,
    ) -> Result<(Division, Option<Bracket>, Option<ScoredList>), StoreError> {
        self.read(|c| {
            Ok((
                mapping::read_division(c, id)?,
                mapping::read_bracket(c, id)?,
                mapping::read_scored(c, id)?,
            ))
        })
    }

    /// Publish a secretary bracket edit and its displayed document in the same transaction.
    pub fn save_division_with_secretary_document(
        &mut self,
        division: &Division,
        bracket: &Bracket,
        document: &str,
        roster: Option<(&[AthleteEntry], &[Delegation])>,
        expected: (&Division, &Bracket),
    ) -> Result<(), StoreError> {
        self.write(|connection| {
            if connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM mat_state WHERE division_id=?1 AND on_board=1)",
                [division.id.0],
                |row| row.get::<_, bool>(0),
            )? {
                return Err(StoreError::DivisionAlreadyStarted);
            }
            if mapping::read_division(connection, division.id)? != *expected.0
                || mapping::read_bracket(connection, division.id)?.as_ref() != Some(expected.1)
            {
                return Err(StoreError::Corrupt(
                    "category changed during secretary edit; reload and retry".into(),
                ));
            }
            if let Some((entries, delegations)) = roster {
                mapping::write_delegations(connection, delegations)?;
                mapping::write_entries(connection, entries)?;
            }
            mapping::write_division(connection, division)?;
            mapping::write_bracket(connection, division.id, Some(bracket))?;
            advance_bracket_revision(connection, division.id)?;
            connection.execute(
                "UPDATE secretary_document SET json = ?1 WHERE id = 1",
                [document],
            )?;
            Ok(())
        })
    }

    /// Save the changed timing/count fields. Publish the whole batch and its network revisions
    /// together, while leaving the draw and roster physically untouched.
    pub fn save_bout_formats_with_secretary_document(
        &mut self,
        divisions: &[Division],
        document: &str,
    ) -> Result<(), StoreError> {
        self.write(|connection| {
            for division in divisions {
                let recorded: bool = connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM mat_state WHERE division_id = ?1 AND on_board = 1)
                        OR EXISTS(SELECT 1 FROM mat_outbox WHERE division_id = ?1)",
                    [division.id.0],
                    |row| row.get(0),
                )?;
                let bracket = mapping::read_bracket(connection, division.id)?;
                if recorded
                    || bracket
                        .as_ref()
                        .is_some_and(|bracket| bracket.has_played_bouts())
                {
                    return Err(StoreError::DivisionAlreadyStarted);
                }
                mapping::write_bout_format(connection, division)?;
                if bracket.is_some() {
                    advance_bracket_revision(connection, division.id)?;
                }
            }
            connection.execute(
                "UPDATE secretary_document SET json = ?1 WHERE id = 1",
                [document],
            )?;
            Ok(())
        })
    }

    /// The draw version rises on structural secretary edits, never on ordinary results.
    pub fn bracket_revision(&self, division: DivisionId) -> Result<(i64, String), StoreError> {
        self.read(|connection| read_bracket_revision(connection, division))
    }

    /// Update only the announced brackets. Leave the mat queue, journals and outbox intact.
    pub fn receive_brackets(
        &mut self,
        received: &[(Division, Bracket, (i64, String))],
    ) -> Result<(), StoreError> {
        self.write(|connection| {
            if connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM mat_state WHERE on_board = 1)",
                [],
                |row| row.get::<_, bool>(0),
            )? {
                return Err(StoreError::Corrupt(
                    "an active bout cannot receive a new bracket".into(),
                ));
            }
            for (division, bracket, revision) in received {
                if revision.0 > read_bracket_revision(connection, division.id)?.0 {
                    mapping::write_division(connection, division)?;
                    mapping::write_bracket(connection, division.id, Some(bracket))?;
                    write_bracket_revision(connection, division.id, revision)?;
                }
            }
            Ok(())
        })
    }

    pub fn list_divisions(&self) -> Result<Vec<DivisionId>, StoreError> {
        self.read(mapping::read_division_ids)
    }

    /// Includes unassigned categories, in their planned order within each mat.
    pub fn list_divisions_in_queue_order(&self) -> Result<Vec<DivisionId>, StoreError> {
        self.read(|connection| {
            let mut query =
                connection.prepare("SELECT id FROM division ORDER BY mat_id, seq, id")?;
            let ids = query.query_map([], |row| row.get(0).map(DivisionId))?;
            Ok(ids.collect::<Result<_, _>>()?)
        })
    }

    pub fn assignment_metadata(&self, mat: u16) -> Result<Vec<AssignmentMetadata>, StoreError> {
        self.read(|c| {
            let mut statement = c.prepare(
                "SELECT id, code, seq, name FROM division WHERE mat_id = ?1 ORDER BY seq, id",
            )?;
            let rows = statement.query_map([mat], |row| {
                Ok(AssignmentMetadata {
                    id: DivisionId(row.get(0)?),
                    code: row.get(1)?,
                    seq: row.get(2)?,
                    name: row.get(3)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Non-owned categories can still have a historical copy on this mat after a release.
    pub fn cached_assignment_codes(
        &self,
        mat: u16,
    ) -> Result<Vec<(DivisionId, String)>, StoreError> {
        self.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT id, code FROM division WHERE mat_id IS NOT ?1 AND code IS NOT NULL",
            )?;
            let rows =
                statement.query_map([mat], |row| Ok((DivisionId(row.get(0)?), row.get(1)?)))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn division_code(
        &self,
        division: DivisionId,
    ) -> Result<Option<Option<String>>, StoreError> {
        self.read(|connection| {
            Ok(connection
                .query_row(
                    "SELECT code FROM division WHERE id = ?1",
                    [division.0],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    /// A released remote assignment changes the queue and retains the history and outbox.
    /// Plan metadata updates only the code and position of categories already on this mat.
    /// Incoming corrected categories include the secretary's complete, ordered history.
    #[allow(clippy::too_many_arguments)]
    pub fn receive_assignments(
        &mut self,
        mat: u16,
        removed: &[DivisionId],
        incoming: &[AssignmentDivision],
        metadata: &[AssignmentMetadata],
        stale_codes: &[(DivisionId, String)],
        roster: (&[Delegation], &[AthleteEntry], &[Team]),
        canonical_history: &[(DivisionId, Vec<OutboxItem>)],
    ) -> Result<(), StoreError> {
        self.receive_assignments_with_marks(
            mat,
            removed,
            incoming,
            metadata,
            stale_codes,
            roster,
            canonical_history,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn receive_assignments_with_marks(
        &mut self,
        mat: u16,
        removed: &[DivisionId],
        incoming: &[AssignmentDivision],
        metadata: &[AssignmentMetadata],
        stale_codes: &[(DivisionId, String)],
        roster: (&[Delegation], &[AthleteEntry], &[Team]),
        canonical_history: &[(DivisionId, Vec<OutboxItem>)],
        marks: Option<&[crate::attendance::Mark]>,
    ) -> Result<(), StoreError> {
        self.write(|c| {
            let on_board_div: Option<i64> = c
                .query_row(
                    "SELECT division_id FROM mat_state WHERE on_board=1 LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            let pure_removal = !removed.is_empty() && incoming.is_empty() && metadata.is_empty();
            if let Some(active_div) = on_board_div {
                if !pure_removal || removed.contains(&DivisionId(active_div)) {
                    return Err(StoreError::Corrupt(
                        "active bout cannot change assignments".into(),
                    ));
                }
            }
            receive_assignment_history(c, incoming, canonical_history)?;
            if !incoming.is_empty() {
                let mut delegations = mapping::read_delegations(c)?;
                let mut entries = mapping::read_entries(c)?;
                let mut teams = mapping::read_teams(c)?;
                let mut athletes = std::collections::BTreeSet::new();
                let mut needed_teams = std::collections::BTreeSet::new();
                for (division,_,_,_) in incoming { for entrant in &division.entrants {
                    match entrant.participant { champ_core::Participant::Athlete(id) => {athletes.insert(id);}, champ_core::Participant::Team(id) => {needed_teams.insert(id);} }
                }}
                for team in roster.2.iter().filter(|t| needed_teams.contains(&t.id)) { athletes.extend(team.members.iter().map(|m|m.entry_id)); }
                let mut needed_delegations = std::collections::BTreeSet::new();
                for entry in roster.1.iter().filter(|e| athletes.contains(&e.id)) {
                    needed_delegations.insert(entry.delegation_id);
                    entries.retain(|e| e.id != entry.id); entries.push(entry.clone());
                }
                for team in roster.2.iter().filter(|t| needed_teams.contains(&t.id)) {
                    needed_delegations.insert(team.delegation_id);
                    teams.retain(|t|t.id != team.id); teams.push(team.clone());
                }
                for delegation in roster.0.iter().filter(|d|needed_delegations.contains(&d.id)) {
                    delegations.retain(|d|d.id != delegation.id); delegations.push(delegation.clone());
                }
                mapping::write_delegations(c,&delegations)?;
                mapping::write_entries(c,&entries)?;
                mapping::write_teams(c,&teams)?;
            }
            // The host may prove that a cached row has since lost its public code.
            // Clear it only if this transaction actually claims that code for a different
            // category and the local row still has the exact old value and is not owned.
            for (id, code) in stale_codes {
                if incoming.iter().any(|(division, _, _, _)| {
                    division.id != *id && division.code.as_deref() == Some(code.as_str())
                }) || metadata.iter().any(|item| {
                    item.id != *id && item.code.as_deref() == Some(code.as_str())
                }) {
                    c.execute(
                        "UPDATE division SET code = NULL WHERE id = ?1 AND code = ?2 AND mat_id IS NOT ?3",
                        (id.0, code, mat),
                    )?;
                }
            }
            // Public codes are unique. Clear both sides of a renumbering before writing
            // their new values, inside the same transaction as the assignment changes.
            for item in metadata {
                let updated = c.execute(
                    "UPDATE division SET code = NULL WHERE id = ?1 AND mat_id = ?2",
                    (item.id.0, mat),
                )?;
                if updated != 1 {
                    return Err(StoreError::Corrupt("plan update for an unowned category".into()));
                }
            }
            for (division, _, _, _) in incoming {
                // The local copy may already have the previous version of this category.
                c.execute("UPDATE division SET code = NULL WHERE id = ?1", [division.id.0])?;
            }
            for id in removed {
                c.execute("UPDATE division SET mat_id=NULL WHERE id=?1 AND mat_id=?2", (id.0, mat))?;
                c.execute("DELETE FROM mat_state WHERE division_id=?1 AND on_board=0", [id.0])?;
            }
            for (division, bracket, scored, revision) in incoming {
                let already_here = c.query_row("SELECT EXISTS(SELECT 1 FROM division WHERE id=?1 AND mat_id=?2)",
                    (division.id.0, mat), |r| r.get::<_,bool>(0))?;
                mapping::write_division(c, division)?;
                if let Some(rows) = marks.filter(|_| !already_here) {
                    crate::attendance::receive(c, division.id.0, rows)?;
                }
                mapping::write_bracket(c, division.id, bracket.as_ref())?;
                mapping::write_scored(c, division.id, scored.as_ref())?;
                if revision.0 > 0 {
                    write_bracket_revision(c, division.id, revision)?;
                } else if c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='lan_bracket_revision')", [], |r| r.get::<_,bool>(0))? {
                    c.execute("DELETE FROM lan_bracket_revision WHERE division_id=?1", [division.id.0])?;
                }
                c.execute("INSERT OR IGNORE INTO mat(id,name,seq) VALUES(?1,?2,?1)", (mat, format!("Ковёр {mat}")))?;
                c.execute("UPDATE division SET mat_id=?1 WHERE id=?2", (mat, division.id.0))?;
            }
            for item in metadata {
                c.execute(
                    "UPDATE division SET code = ?1, seq = ?2, name = COALESCE(?5, name) WHERE id = ?3 AND mat_id = ?4",
                    (&item.code, item.seq, item.id.0, mat, &item.name),
                )?;
            }
            Ok(())
        })
    }

    /// Which owned categories have received the secretary's complete history for this revision.
    #[allow(clippy::type_complexity)]
    pub fn received_assignment_history(
        &self,
        mat: u16,
    ) -> Result<Vec<(i64, (i64, String))>, StoreError> {
        self.read(|connection| {
            let exists: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='lan_assignment_history')",
                [],
                |row| row.get(0),
            )?;
            if !exists {
                return Ok(Vec::new());
            }
            let mut statement = connection.prepare(
                "SELECT h.division_id, h.ordinal, h.fingerprint FROM lan_assignment_history h
                 JOIN division d ON d.id=h.division_id WHERE d.mat_id=?1 ORDER BY h.division_id",
            )?;
            let rows = statement.query_map([mat], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?;
            let mut current = Vec::new();
            for row in rows {
                let (division, revision) = row?;
                if read_bracket_revision(connection, DivisionId(division))? == revision {
                    current.push((division, revision));
                }
            }
            Ok(current)
        })
    }

    pub fn load_results_snapshot(&self) -> Result<ResultsSnapshot, StoreError> {
        self.read(|c| {
            let settings = mapping::read_settings(c)?;
            let entries = mapping::read_entries(c)?;
            let teams = mapping::read_teams(c)?;
            let delegations = mapping::read_delegations(c)?;
            let divisions = mapping::read_division_ids(c)?
                .into_iter()
                .map(|id| {
                    Ok(ResultsDivision {
                        division: mapping::read_division(c, id)?,
                        mat: c.query_row(
                            "SELECT mat_id FROM division WHERE id = ?1",
                            [id.0],
                            |r| r.get(0),
                        )?,
                        bracket: mapping::read_bracket(c, id)?,
                        scored: mapping::read_scored(c, id)?,
                    })
                })
                .collect::<Result<_, StoreError>>()?;
            Ok(ResultsSnapshot {
                revision: c.query_row(
                    "SELECT COALESCE(MAX(pos), 0) FROM mat_outbox",
                    [],
                    |row| row.get(0),
                )?,
                settings,
                officials: read_report_officials(c)?,
                entries,
                teams,
                delegations,
                divisions,
            })
        })
    }

    pub fn list_divisions_on_mat(&self, mat: u16) -> Result<Vec<DivisionId>, StoreError> {
        self.read(|c| {
            let mut query =
                c.prepare("SELECT id FROM division WHERE mat_id = ?1 ORDER BY seq, id")?;
            let ids = query.query_map([mat], |row| row.get(0).map(DivisionId))?;
            Ok(ids.collect::<Result<_, _>>()?)
        })
    }

    pub fn division_mat(&self, id: DivisionId) -> Result<Option<u16>, StoreError> {
        self.read(|connection| {
            Ok(connection.query_row(
                "SELECT mat_id FROM division WHERE id = ?1",
                [id.0],
                |row| row.get(0),
            )?)
        })
    }

    pub fn delete_division(&mut self, id: DivisionId) -> Result<(), StoreError> {
        self.write(|c| {
            if c.execute("DELETE FROM division WHERE id = ?1", [id.0])? == 0 {
                return Err(division_not_found(id));
            }
            Ok(())
        })
    }

    /// Loads the bracket, applies the core operation and saves, in one transaction. On a core
    /// error nothing changes.
    pub fn record_attempt(
        &mut self,
        id: DivisionId,
        key: BoutKey,
        a: Attempt,
    ) -> Result<Option<Side>, StoreError> {
        self.write(|c| {
            let mut bracket = existing_bracket(c, id)?;
            let winner = bracket.record_attempt(key, a)?;
            mapping::write_bracket(c, id, Some(&bracket))?;
            Ok(winner)
        })
    }

    /// Use the stage default. The bracket applies local overrides and freezes the first count.
    pub fn record_tul_pass(
        &mut self,
        id: DivisionId,
        key: BoutKey,
        seq: u8,
        pass: TulPass,
    ) -> Result<TulMeetingStatus, StoreError> {
        self.write(|c| {
            let division = mapping::read_division(c, id)?;
            let mut bracket = existing_bracket(c, id)?;
            let per_meeting = division.tuls_at(&bracket, key);
            let status = bracket.record_tul_pass(key, seq, pass, per_meeting)?;
            mapping::write_bracket(c, id, Some(&bracket))?;
            Ok(status)
        })
    }

    /// Loads the list, applies the core operation and saves, in one transaction with `row`, the
    /// outbox row of the result (as `save_bout_result` writes it).
    pub fn set_strike(
        &mut self,
        id: DivisionId,
        entrant: DivisionEntryId,
        round_no: u16,
        strike_no: u8,
        r: StrikeResult,
        row: Option<&OutboxItem>,
    ) -> Result<(), StoreError> {
        self.write(|c| {
            let mut list = mapping::read_scored(c, id)?
                .ok_or_else(|| StoreError::NotFound(format!("scored list of division {}", id.0)))?;
            list.set_strike(entrant, round_no, strike_no, r)?;
            mapping::write_scored(c, id, Some(&list))?;
            row.map_or(Ok(false), |row| insert_outbox_row(c, row))
                .map(|_| ())
        })
    }

    /// Opens the next round using the current standings, within the same transaction as the save
    /// and `row`, as in `set_strike`.
    pub fn open_scored_reround(
        &mut self,
        id: DivisionId,
        contested_place: u16,
        basis: ReroundBasis,
        target_boards: Option<u8>,
        row: Option<&OutboxItem>,
    ) -> Result<(), StoreError> {
        self.write(|c| {
            let mut list = mapping::read_scored(c, id)?
                .ok_or_else(|| StoreError::NotFound(format!("scored list of division {}", id.0)))?;
            list.open_reround(contested_place, basis, target_boards)?;
            mapping::write_scored(c, id, Some(&list))?;
            row.map_or(Ok(false), |row| insert_outbox_row(c, row))
                .map(|_| ())
        })
    }

    /// Saves the explicit category state and its synchronization record together.
    pub fn set_scored_closed(
        &mut self,
        id: DivisionId,
        closed: bool,
        row: Option<&OutboxItem>,
    ) -> Result<(), StoreError> {
        self.write(|c| {
            let mut list = mapping::read_scored(c, id)?
                .ok_or_else(|| StoreError::NotFound(format!("scored list of division {}", id.0)))?;
            list.set_closed(closed)?;
            c.execute(
                "UPDATE scored_list SET closed = ?1 WHERE division_id = ?2",
                rusqlite::params![closed, id.0],
            )?;
            row.map_or(Ok(false), |row| insert_outbox_row(c, row))
                .map(|_| ())
        })
    }

    pub fn save_weigh_in(&mut self, w: &WeighIn) -> Result<(), StoreError> {
        self.write(|c| mapping::write_weigh_in(c, w))
    }

    pub fn load_weigh_ins(&self) -> Result<Vec<WeighIn>, StoreError> {
        self.read(mapping::read_weigh_ins)
    }

    pub fn save_medical(&mut self, m: &MedicalAdmission) -> Result<(), StoreError> {
        self.write(|c| mapping::write_medical(c, m))
    }

    pub fn load_medical(&self) -> Result<Vec<MedicalAdmission>, StoreError> {
        self.read(mapping::read_medical)
    }

    /// The journal has no update and no delete: a repeated id is refused and the first row stays.
    pub fn append_correction(&mut self, c: &Correction) -> Result<(), StoreError> {
        self.write(|conn| mapping::insert_correction(conn, c))
    }

    /// In id order.
    pub fn load_corrections(&self) -> Result<Vec<Correction>, StoreError> {
        self.read(mapping::read_corrections)
    }

    /// A stored protest that holds a ruling takes no change (ruling P41): a different copy is
    /// `AlreadyDecided` and an equal one does nothing.
    pub fn save_protest(&mut self, p: &Protest) -> Result<(), StoreError> {
        self.write(|c| {
            match mapping::read_protest(c, p.id)? {
                Some(stored) if stored.ruling.is_some() && stored == *p => return Ok(()),
                Some(stored) if stored.ruling.is_some() => {
                    return Err(ProtestError::AlreadyDecided(p.id).into());
                }
                _ => {}
            }
            mapping::write_protest(c, p)
        })
    }

    pub fn load_protests(&self) -> Result<Vec<Protest>, StoreError> {
        self.read(mapping::read_protests)
    }

    /// Loads the protest and its bracket, applies the core decision and saves both, in one
    /// transaction. A protest with no bout is a scored event and has no bracket to touch: nobody
    /// comes back, so `still_disqualified` stays empty. On a core error nothing changes.
    ///
    /// A revert brings a disqualified entrant back into the bracket (ruling P35), so every journaled
    /// `Discipline` and `Tournament` disqualification over this division runs again, and those
    /// entrants are listed in `still_disqualified` (ruling P50). `Bout` scope does not: the protest
    /// is about that bout.
    pub fn decide_protest(
        &mut self,
        id: ProtestId,
        decision: ProtestDecision,
        decided_by: String,
        decider_signed: bool,
        at: Timestamp,
    ) -> Result<ProtestEffect, StoreError> {
        self.write(|c| {
            let mut protest = mapping::read_protest(c, id)?
                .ok_or_else(|| StoreError::NotFound(format!("protest {}", id.0)))?;
            let effect = if protest.bout.is_some() {
                let mut bracket = existing_bracket(c, protest.division_id)?;
                let mut effect = apply_protest_decision(
                    &mut protest,
                    &mut bracket,
                    decision,
                    decided_by,
                    decider_signed,
                    at,
                )?;
                effect.still_disqualified =
                    reapply_disqualifications(c, protest.division_id, &mut bracket)?;
                mapping::write_bracket(c, protest.division_id, Some(&bracket))?;
                effect
            } else {
                record_protest_on_scored(&mut protest, decision, decided_by, decider_signed, at)?
            };
            mapping::write_protest(c, &protest)?;
            Ok(effect)
        })
    }

    /// Loads every division, applies the core operation, then saves the brackets and lists it
    /// changed and the journal row, in one transaction. A division not drawn yet stays as it is and
    /// is reported in `not_drawn`. The same id with equal content applies again and adds no row,
    /// which re-applies it after a revert; with other content it is `DuplicateJournalId`. On any
    /// error nothing changes.
    pub fn apply_disqualification(
        &mut self,
        dq: &Disqualification,
    ) -> Result<DqEffect, StoreError> {
        self.write(|c| {
            let stored = mapping::read_disqualification(c, dq.id)?;
            if stored.as_ref().is_some_and(|row| row != dq) {
                return Err(StoreError::DuplicateJournalId(dq.id.0));
            }
            let mut brackets = Vec::new();
            let mut scored = Vec::new();
            for id in mapping::read_division_ids(c)? {
                let division = mapping::read_division(c, id)?;
                let bracket = mapping::read_bracket(c, id)?;
                let list = mapping::read_scored(c, id)?;
                if bracket.is_none() && list.is_none() {
                    brackets.push((division.clone(), Bracket::empty(DRAFT_BRACKET_DEPTH)));
                }
                if let Some(bracket) = bracket {
                    brackets.push((division.clone(), bracket));
                }
                if let Some(list) = list {
                    scored.push((division, list));
                }
            }
            let teams = mapping::read_teams(c)?;
            let brackets_before = brackets.clone();
            let scored_before = scored.clone();
            let effect = champ_core::apply_disqualification(
                &mut DqWorld {
                    brackets: &mut brackets,
                    scored: &mut scored,
                    teams: &teams,
                },
                dq,
            )?;
            for ((division, bracket), (_, before)) in brackets.iter().zip(&brackets_before) {
                if bracket != before {
                    mapping::write_bracket(c, division.id, Some(bracket))?;
                }
            }
            for ((division, list), (_, before)) in scored.iter().zip(&scored_before) {
                if list != before {
                    mapping::write_scored(c, division.id, Some(list))?;
                }
            }
            if stored.is_none() {
                mapping::insert_disqualification(c, dq)?;
            }
            Ok(effect)
        })
    }

    /// In id order.
    pub fn load_disqualifications(&self) -> Result<Vec<Disqualification>, StoreError> {
        self.read(mapping::read_disqualifications)
    }

    /// The whole list: a mat left out is deleted, and its divisions and brigades lose their mat.
    pub fn save_mats(&mut self, m: &[Mat]) -> Result<(), StoreError> {
        self.write(|c| mapping::write_mats(c, m))
    }

    /// In `seq` order.
    pub fn load_mats(&self) -> Result<Vec<Mat>, StoreError> {
        self.read(mapping::read_mats)
    }

    /// The whole list; a judge still in a brigade cannot be left out.
    pub fn save_judges(&mut self, j: &[Judge]) -> Result<(), StoreError> {
        self.write(|c| mapping::write_judges(c, j))
    }

    /// In id order.
    pub fn load_judges(&self) -> Result<Vec<Judge>, StoreError> {
        self.read(mapping::read_judges)
    }

    /// The whole list.
    pub fn save_brigades(&mut self, b: &[Brigade]) -> Result<(), StoreError> {
        self.write(|c| mapping::write_brigades(c, b))
    }

    /// In id order.
    pub fn load_brigades(&self) -> Result<Vec<Brigade>, StoreError> {
        self.read(mapping::read_brigades)
    }

    /// The whole list.
    pub fn save_ldj_files(&mut self, f: &[LdjFile]) -> Result<(), StoreError> {
        self.write(|c| mapping::write_ldj_files(c, f))
    }

    /// In id order, the rows of a file in `row_no` order.
    pub fn load_ldj_files(&self) -> Result<Vec<LdjFile>, StoreError> {
        self.read(mapping::read_ldj_files)
    }

    /// One above the highest id of a table in `ID_TABLES` and of every `UNKEYED_REFERENCES` column
    /// pointing at it; any other name is `NotFound` and never reaches SQL.
    pub fn next_id(&mut self, table: &str) -> Result<i64, StoreError> {
        let table = ID_TABLES
            .iter()
            .find(|known| **known == table)
            .ok_or_else(|| StoreError::NotFound(format!("table {table}")))?;
        self.read(|c| {
            let highest = |source: &str, column: &str, filter: &str| -> Result<i64, StoreError> {
                let sql = format!("SELECT COALESCE(MAX({column}), 0) FROM {source} {filter}");
                Ok(c.query_row(&sql, [], |row| row.get(0))?)
            };
            let mut top = highest(table, "id", "")?;
            for (_, source, column, filter) in
                UNKEYED_REFERENCES.iter().filter(|(t, ..)| t == table)
            {
                top = top.max(highest(source, column, filter)?);
            }
            Ok(top + 1)
        })
    }
}

fn read_report_officials(connection: &Connection) -> Result<ReportOfficials, StoreError> {
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'tournament_report_officials' AND type = 'table')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(ReportOfficials::default());
    }
    Ok(connection
        .query_row(
            "SELECT chief_judge, chief_secretary FROM tournament_report_officials WHERE id = 1",
            [],
            |row| {
                Ok(ReportOfficials {
                    chief_judge: row.get(0)?,
                    chief_secretary: row.get(1)?,
                })
            },
        )
        .optional()?
        .unwrap_or_default())
}

// Optional in pre-LAN-revision files. Keeping it separate preserves access to unaffected
// tournaments and lets a previous program read a new tournament file.
fn read_bracket_revision(
    connection: &Connection,
    division: DivisionId,
) -> Result<(i64, String), StoreError> {
    use rusqlite::OptionalExtension;
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'lan_bracket_revision' AND type = 'table')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok((0, String::new()));
    }
    Ok(connection
        .query_row(
            "SELECT revision, token FROM lan_bracket_revision WHERE division_id = ?1",
            [division.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .unwrap_or_default())
}

fn advance_bracket_revision(
    connection: &Connection,
    division: DivisionId,
) -> Result<(), StoreError> {
    let (sequence, _) = read_bracket_revision(connection, division)?;
    let next = sequence
        .checked_add(1)
        .ok_or_else(|| StoreError::Corrupt("bracket revision".to_owned()))?;
    // A separate token distinguishes histories forked from the same backup.
    let token = connection.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
    write_bracket_revision(connection, division, &(next, token))
}

fn write_bracket_revision(
    connection: &Connection,
    division: DivisionId,
    revision: &(i64, String),
) -> Result<(), StoreError> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS lan_bracket_revision (
            division_id INTEGER PRIMARY KEY REFERENCES division(id) ON DELETE CASCADE,
            revision INTEGER NOT NULL CHECK (revision > 0),
            token TEXT NOT NULL
        );",
    )?;
    connection.execute(
        "INSERT INTO lan_bracket_revision (division_id, revision, token) VALUES (?1, ?2, ?3)
         ON CONFLICT(division_id) DO UPDATE SET revision = excluded.revision, token = excluded.token",
        rusqlite::params![division.0, revision.0, revision.1],
    )?;
    Ok(())
}

/// One result of a mat, kept for whoever carries results on. `id` is
/// `{division}-{round or 3rd}-{pair}-{attempt_seq}` and stays the same when the bout is replayed.
/// `journal` is the file name of the bout journal the row came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxItem {
    pub id: String,
    pub at: UnixMillis,
    pub division: DivisionId,
    pub bout: BoutKey,
    pub attempt_seq: u8,
    pub journal: String,
    pub payload_json: String,
}

impl OutboxItem {
    /// Equal but for `at`: a replay writes the same row later.
    fn same_row(&self, other: &OutboxItem) -> bool {
        self.id == other.id
            && self.division == other.division
            && self.bout == other.bout
            && self.attempt_seq == other.attempt_seq
            && self.journal == other.journal
            && self.payload_json == other.payload_json
    }
}

/// The bout a mat has selected or on the board, and the journal it writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatState {
    pub division: DivisionId,
    pub bout: BoutKey,
    /// Relative to the mat's journals folder; absolute only for a journal outside it.
    pub journal_path: PathBuf,
    pub on_board: bool,
}

impl Store {
    /// One result: its rows and the bracket after it, in one transaction. A row whose id is stored
    /// with the same content (`at` aside) is a replay and is skipped; when every row is, nothing is
    /// written. A stored id with other content is `DuplicateOutboxId` and nothing changes.
    pub fn save_bout_result(
        &mut self,
        d: &Division,
        b: &Bracket,
        items: &[OutboxItem],
    ) -> Result<(), StoreError> {
        self.write(|c| {
            let known: i64 = c.query_row(
                "SELECT count(*) FROM division WHERE id = ?1",
                [d.id.0],
                |row| row.get(0),
            )?;
            if known == 0 {
                return Err(division_not_found(d.id));
            }
            let mut fresh = false;
            for item in items {
                fresh |= insert_outbox_row(c, item)?;
            }
            if fresh {
                mapping::write_bracket(c, d.id, Some(b))?;
            }
            Ok(())
        })
    }

    /// In the order saved.
    pub fn load_outbox(&self) -> Result<Vec<OutboxItem>, StoreError> {
        self.read(|c| {
            let mut statement = c.prepare(&format!("{OUTBOX_SELECT} ORDER BY pos"))?;
            let mut rows = statement.query([])?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                out.push(outbox_item(row)?);
            }
            Ok(out)
        })
    }

    /// A result acknowledged by the secretary with no receipt proving this mat sent it.
    pub fn is_foreign_result_receipt(&self, id: &str) -> Result<bool, StoreError> {
        self.read(|connection| {
            let table_exists = |table: &str| {
                connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1 AND type='table')",
                    [table],
                    |row| row.get::<_, bool>(0),
                )
            };
            if !table_exists("lan_result_receipt")?
                || !connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM lan_result_receipt WHERE id=?1)",
                    [id],
                    |row| row.get::<_, bool>(0),
                )?
            {
                return Ok(false);
            }
            if !table_exists("lan_local_result_receipt")? {
                return Ok(true);
            }
            Ok(connection.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM lan_local_result_receipt WHERE id=?1)",
                [id],
                |row| row.get(0),
            )?)
        })
    }

    /// `None` clears it.
    pub fn save_mat_state(&mut self, s: Option<&MatState>) -> Result<(), StoreError> {
        self.write(|c| {
            c.execute("DELETE FROM mat_state", [])?;
            if let Some(s) = s {
                let path = s
                    .journal_path
                    .to_str()
                    .ok_or_else(|| StoreError::Corrupt("mat_state.journal_path".to_string()))?;
                c.execute(
                    "INSERT INTO mat_state (id, division_id, bout, journal_path, on_board)
                     VALUES (1, ?1, ?2, ?3, ?4)",
                    rusqlite::params![
                        s.division.0,
                        mapping::format_bout_key(s.bout),
                        path,
                        s.on_board
                    ],
                )?;
            } else {
                let has_clock: bool = c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='mat_rule_clock' AND type='table')",
                    [],
                    |row| row.get(0),
                )?;
                if has_clock {
                    c.execute("DELETE FROM mat_rule_clock", [])?;
                }
            }
            Ok(())
        })
    }

    /// Persists or clears the active bout's rule-timer clock (`RuleClock` JSON) so medical
    /// allowances and paused timers survive a session reopen or crash.
    pub fn save_rule_clock(&mut self, json: Option<&str>) -> Result<(), StoreError> {
        self.write(|c| {
            c.execute_batch(
                "CREATE TABLE IF NOT EXISTS mat_rule_clock(
                     id INTEGER PRIMARY KEY CHECK(id = 1),
                     rule_clock_json TEXT NOT NULL
                 );",
            )?;
            c.execute("DELETE FROM mat_rule_clock", [])?;
            if let Some(json) = json {
                c.execute(
                    "INSERT INTO mat_rule_clock (id, rule_clock_json) VALUES (1, ?1)",
                    [json],
                )?;
            }
            Ok(())
        })
    }

    pub fn load_rule_clock(&self) -> Result<Option<String>, StoreError> {
        self.read(|c| {
            let has_clock: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='mat_rule_clock' AND type='table')",
                [],
                |row| row.get(0),
            )?;
            if !has_clock {
                return Ok(None);
            }
            let mut stmt = c.prepare("SELECT rule_clock_json FROM mat_rule_clock WHERE id = 1")?;
            let mut rows = stmt.query([])?;
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            Ok(Some(row.get(0)?))
        })
    }

    pub fn load_mat_state(&self) -> Result<Option<MatState>, StoreError> {
        self.read(|c| {
            let mut statement = c.prepare(
                "SELECT division_id, bout, journal_path, on_board FROM mat_state WHERE id = 1",
            )?;
            let mut rows = statement.query([])?;
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            Ok(Some(MatState {
                division: DivisionId(row.get("division_id")?),
                bout: mapping::bout_key_col(row, "bout")?,
                journal_path: PathBuf::from(row.get::<_, String>("journal_path")?),
                on_board: row.get("on_board")?,
            }))
        })
    }
}

const OUTBOX_SELECT: &str =
    "SELECT id, \"at\", division_id, bout, attempt_seq, journal, payload_json FROM mat_outbox";

fn receive_assignment_history(
    connection: &Connection,
    incoming: &[AssignmentDivision],
    histories: &[(DivisionId, Vec<OutboxItem>)],
) -> Result<(), StoreError> {
    if histories.is_empty() {
        return Ok(());
    }
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS lan_result_receipt(id TEXT PRIMARY KEY);
         CREATE TABLE IF NOT EXISTS lan_assignment_history(
             division_id INTEGER PRIMARY KEY REFERENCES division(id) ON DELETE CASCADE
                 DEFERRABLE INITIALLY DEFERRED,
             ordinal INTEGER NOT NULL,
             fingerprint TEXT NOT NULL
         );",
    )?;
    let mut receipt =
        connection.prepare("INSERT OR IGNORE INTO lan_result_receipt(id) VALUES(?1)")?;
    let mut position: i64 =
        connection.query_row("SELECT COALESCE(MAX(pos), 0) FROM mat_outbox", [], |row| {
            row.get(0)
        })?;
    let mut divisions = BTreeSet::new();
    for (division, history) in histories {
        let mut matches = incoming
            .iter()
            .filter(|(entry, _, _, _)| entry.id == *division);
        let Some((_, _, _, revision)) = matches.next() else {
            return Err(StoreError::AssignmentHistoryConflict);
        };
        let local_revision = read_bracket_revision(connection, *division)?;
        if !divisions.insert(*division)
            || matches.next().is_some()
            || revision.0 < local_revision.0
            || (revision.0 == local_revision.0 && *revision != local_revision)
        {
            return Err(StoreError::AssignmentHistoryConflict);
        }

        let mut ids = BTreeSet::new();
        for row in history {
            if row.division != *division
                || row.id.is_empty()
                || !ids.insert(row.id.as_str())
                || read_outbox_item(connection, &row.id)?.is_some_and(|local| !local.same_row(row))
            {
                return Err(StoreError::AssignmentHistoryConflict);
            }
        }

        let mut statement = connection.prepare(&format!(
            "{OUTBOX_SELECT} WHERE division_id = ?1 ORDER BY pos"
        ))?;
        let local = statement
            .query_and_then([division.0], outbox_item)?
            .collect::<Result<Vec<_>, _>>()?;
        let mut rows = history.iter();
        if !local
            .iter()
            .all(|row| rows.any(|candidate| row.same_row(candidate)))
        {
            return Err(StoreError::AssignmentHistoryConflict);
        }

        let start = if local
            .iter()
            .zip(history)
            .all(|(row, authority)| row.same_row(authority))
        {
            local.len()
        } else {
            // A cached mat may hold later rows without earlier history from another mat.
            // All retained rows were matched above. Reinstall this division in canonical
            // order without rewinding the outbox position or touching other divisions.
            connection.execute("DELETE FROM mat_outbox WHERE division_id=?1", [division.0])?;
            0
        };
        for row in &history[start..] {
            position = position
                .checked_add(1)
                .ok_or(StoreError::AssignmentHistoryConflict)?;
            write_outbox_row(connection, row, Some(position))?;
        }
        for row in history {
            receipt.execute([&row.id])?;
        }
        connection.execute(
            "INSERT OR REPLACE INTO lan_assignment_history(division_id, ordinal, fingerprint)
             VALUES (?1, ?2, ?3)",
            (division.0, revision.0, &revision.1),
        )?;
    }
    Ok(())
}

fn outbox_item(row: &rusqlite::Row) -> Result<OutboxItem, StoreError> {
    Ok(OutboxItem {
        id: row.get("id")?,
        at: UnixMillis(row.get("at")?),
        division: DivisionId(row.get("division_id")?),
        bout: mapping::bout_key_col(row, "bout")?,
        attempt_seq: row.get("attempt_seq")?,
        journal: row.get("journal")?,
        payload_json: row.get("payload_json")?,
    })
}

/// Writes `item` unless it is stored already; true when written. A stored id with other content
/// (`at` aside) is `DuplicateOutboxId`.
fn insert_outbox_row(c: &Connection, item: &OutboxItem) -> Result<bool, StoreError> {
    match read_outbox_item(c, &item.id)? {
        Some(stored) if stored.same_row(item) => return Ok(false),
        Some(_) => return Err(StoreError::DuplicateOutboxId(item.id.clone())),
        None => {}
    }
    write_outbox_row(c, item, None)?;
    Ok(true)
}

fn write_outbox_row(c: &Connection, item: &OutboxItem, pos: Option<i64>) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO mat_outbox (pos, id, \"at\", division_id, bout, attempt_seq, journal, payload_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![
            pos,
            item.id,
            item.at.0,
            item.division.0,
            mapping::format_bout_key(item.bout),
            item.attempt_seq,
            item.journal,
            item.payload_json,
        ],
    )?;
    Ok(())
}

fn read_outbox_item(c: &Connection, id: &str) -> Result<Option<OutboxItem>, StoreError> {
    let mut statement = c.prepare(&format!("{OUTBOX_SELECT} WHERE id = ?1"))?;
    let mut rows = statement.query([id])?;
    rows.next()?.map(outbox_item).transpose()
}

fn division_not_found(id: DivisionId) -> StoreError {
    StoreError::NotFound(format!("division {}", id.0))
}

/// Runs through the core every journaled disqualification that reaches this division and returns
/// the entrants they name. A `Discipline` row whose origin division is gone says nothing of its
/// discipline and is passed over.
fn reapply_disqualifications(
    c: &Connection,
    id: DivisionId,
    bracket: &mut Bracket,
) -> Result<Vec<DivisionEntryId>, StoreError> {
    let division = mapping::read_division(c, id)?;
    let divisions = mapping::read_division_ids(c)?;
    let mut still_disqualified = BTreeSet::new();
    for dq in mapping::read_disqualifications(c)? {
        let held = division
            .entrants
            .iter()
            .find(|entry| entry.participant == Participant::Athlete(dq.participant));
        let Some(entrant) = held.map(|entry| entry.id) else {
            continue;
        };
        let mut world = vec![(division.clone(), bracket.clone())];
        match (dq.scope, dq.origin) {
            (DqScope::Tournament, _) => {}
            (DqScope::Discipline, Some((origin, _))) if origin == id => {}
            (DqScope::Discipline, Some((origin, _))) if divisions.contains(&origin) => {
                let origin = mapping::read_division(c, origin)?;
                if origin.discipline != division.discipline {
                    continue;
                }
                // Only names the discipline: this run touches no other division.
                world.push((origin, Bracket::empty(DRAFT_BRACKET_DEPTH)));
            }
            _ => continue,
        }
        champ_core::apply_disqualification(
            &mut DqWorld {
                brackets: &mut world,
                scored: &mut [],
                teams: &[],
            },
            &dq,
        )?;
        if let Some((_, after)) = world.into_iter().next() {
            *bracket = after;
        }
        still_disqualified.insert(entrant);
    }
    Ok(still_disqualified.into_iter().collect())
}

fn existing_bracket(c: &Connection, id: DivisionId) -> Result<Bracket, StoreError> {
    mapping::read_bracket(c, id)?
        .ok_or_else(|| StoreError::NotFound(format!("bracket of division {}", id.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_connection_enforces_foreign_keys_and_full_sync() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("t.db")).unwrap();
        let pragma = |name: &str| -> i64 {
            store
                .conn
                .pragma_query_value(None, name, |row| row.get(0))
                .unwrap()
        };
        assert_eq!(pragma("foreign_keys"), 1);
        assert_eq!(pragma("synchronous"), 2);
        let mode: String = store
            .conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }

    #[test]
    fn a_journal_mode_other_than_expected_is_refused() {
        // A database in memory answers "memory" where a file must answer "wal".
        let conn = Connection::open_in_memory().unwrap();
        let err = Store::prepare(conn, JOURNAL_MODE_FILE).unwrap_err();
        assert!(matches!(
            &err,
            StoreError::JournalMode { found, expected: "wal" } if found == "memory"
        ));
        assert_eq!(err.to_string(), "journal mode is memory, expected wal");
        assert!(Store::open_in_memory().is_ok());
    }

    #[test]
    fn reopening_does_not_run_migrations_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let first = Store::open(&path).unwrap();
        first
            .conn
            .execute("INSERT INTO mat (id, name, seq) VALUES (1, 'x', 1)", [])
            .unwrap();
        drop(first);
        let second = Store::open(&path).unwrap();
        assert_eq!(second.schema_version().unwrap(), migrations::SCHEMA_VERSION);
        let mats: i64 = second
            .conn
            .query_row("SELECT count(*) FROM mat", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mats, 1);
    }
}
