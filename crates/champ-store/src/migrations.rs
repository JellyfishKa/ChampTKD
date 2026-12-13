//! Schema versions, kept in `user_version`.

use rusqlite::{Connection, TransactionBehavior};

use crate::store::StoreError;

pub const SCHEMA_VERSION: u32 = 6;

const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../migrations/0001_initial.sql")),
    (
        2,
        include_str!("../migrations/0002_mandate_and_judging.sql"),
    ),
    (3, include_str!("../migrations/0003_mat.sql")),
    (4, include_str!("../migrations/0004_category_code.sql")),
    (5, include_str!("../migrations/0005_scored_closed.sql")),
    (6, include_str!("../migrations/0006_stage_format.sql")),
];

pub(crate) fn user_version(conn: &Connection) -> Result<u32, StoreError> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// `NewerSchema` when the file comes from a later version of the program.
pub(crate) fn check_supported(conn: &Connection) -> Result<u32, StoreError> {
    let found = user_version(conn)?;
    if found > SCHEMA_VERSION {
        return Err(StoreError::NewerSchema {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(found)
}

/// Runs every migration above `user_version` in one transaction.
pub(crate) fn apply(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found = check_supported(&tx)?;
    for (version, sql) in MIGRATIONS.iter().filter(|(version, _)| *version > found) {
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
    }
    tx.commit()?;
    Ok(())
}
