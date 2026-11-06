//! The public store: opening, one transaction per write, core operations applied in place.

use std::path::Path;

use champ_core::{
    AthleteEntry, Attempt, BoutKey, Bracket, CategoryScheme, Delegation, Division, DivisionEntryId,
    DivisionId, SchemeId, ScoredList, Side, StrikeResult, Team, TournamentSettings,
    TulMeetingStatus, TulPass,
};
use rusqlite::{Connection, TransactionBehavior};
use thiserror::Error;

use crate::{mapping, migrations};

#[derive(Debug, Error)]
pub enum StoreError {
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
}

/// The tables `next_id` serves (ruling P17).
const ID_TABLES: [&str; 9] = [
    "category_scheme",
    "age_group",
    "category",
    "mat",
    "delegation",
    "athlete_entry",
    "team",
    "division",
    "division_entry",
];

#[derive(Debug)]
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Creates the file if needed, sets WAL, foreign keys and full sync, migrates. A file from a
    /// newer version is refused before anything in it changes.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        Store::prepare(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Store, StoreError> {
        Store::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut conn: Connection) -> Result<Store, StoreError> {
        migrations::check_supported(&conn)?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        migrations::apply(&mut conn)?;
        Ok(Store { conn })
    }

    pub fn schema_version(&self) -> Result<u32, StoreError> {
        migrations::user_version(&self.conn)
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
        let tx = self.conn.unchecked_transaction()?;
        work(&tx)
    }

    pub fn save_settings(&mut self, s: &TournamentSettings) -> Result<(), StoreError> {
        self.write(|c| mapping::write_settings(c, s))
    }

    pub fn load_settings(&self) -> Result<TournamentSettings, StoreError> {
        self.read(mapping::read_settings)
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

    pub fn load_entries(&self) -> Result<Vec<AthleteEntry>, StoreError> {
        self.read(mapping::read_entries)
    }

    pub fn save_teams(&mut self, t: &[Team]) -> Result<(), StoreError> {
        self.write(|c| mapping::write_teams(c, t))
    }

    pub fn load_teams(&self) -> Result<Vec<Team>, StoreError> {
        self.read(mapping::read_teams)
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

    pub fn list_divisions(&self) -> Result<Vec<DivisionId>, StoreError> {
        self.read(mapping::read_division_ids)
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

    /// As `record_attempt`, with the division's `tuls_per_meeting` as the default count (ruling
    /// P25).
    pub fn record_tul_pass(
        &mut self,
        id: DivisionId,
        key: BoutKey,
        seq: u8,
        pass: TulPass,
    ) -> Result<TulMeetingStatus, StoreError> {
        self.write(|c| {
            let per_meeting = mapping::read_division(c, id)?.tuls_per_meeting;
            let mut bracket = existing_bracket(c, id)?;
            let status = bracket.record_tul_pass(key, seq, pass, per_meeting)?;
            mapping::write_bracket(c, id, Some(&bracket))?;
            Ok(status)
        })
    }

    /// Loads the list, applies the core operation and saves, in one transaction.
    pub fn set_strike(
        &mut self,
        id: DivisionId,
        entrant: DivisionEntryId,
        round_no: u16,
        strike_no: u8,
        r: StrikeResult,
    ) -> Result<(), StoreError> {
        self.write(|c| {
            let mut list = mapping::read_scored(c, id)?
                .ok_or_else(|| StoreError::NotFound(format!("scored list of division {}", id.0)))?;
            list.set_strike(entrant, round_no, strike_no, r)?;
            mapping::write_scored(c, id, Some(&list))
        })
    }

    /// `max(id) + 1` of a table in `ID_TABLES`; any other name is `NotFound` and never reaches SQL.
    pub fn next_id(&mut self, table: &str) -> Result<i64, StoreError> {
        let table = ID_TABLES
            .iter()
            .find(|known| **known == table)
            .ok_or_else(|| StoreError::NotFound(format!("table {table}")))?;
        self.read(|c| {
            let sql = format!("SELECT COALESCE(MAX(id), 0) + 1 FROM {table}");
            Ok(c.query_row(&sql, [], |row| row.get(0))?)
        })
    }
}

fn division_not_found(id: DivisionId) -> StoreError {
    StoreError::NotFound(format!("division {}", id.0))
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
