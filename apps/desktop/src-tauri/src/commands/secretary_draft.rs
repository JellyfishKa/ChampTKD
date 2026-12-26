//! A portable draft has no bracket, result tables or running mat. Its application
//! ID distinguishes it from a tournament before the store gets a chance to migrate it.
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::path::Path;

const APP_ID: i32 = i32::from_be_bytes(*b"CTKD");
const VERSION: i32 = 1;
const LIMIT: usize = 64 * 1024 * 1024;
const INVALID: &str = "secretary.errors.draftInvalid";
const PROTECTED: &str = "secretary.errors.draftProtected";
const FAILED: &str = "secretary.errors.failed";

fn validate(payload: &str) -> Result<(), String> {
    if payload.len() > LIMIT {
        return Err("secretary.errors.tooLong".into());
    }
    // Only check the saved data shape. Incomplete signups and an empty name
    // are expected while editing. Keep the original JSON including UI state.
    #[derive(serde::Deserialize)]
    struct Envelope {
        #[serde(rename = "input")]
        _input: crate::secretary::SecretaryInput,
    }
    serde_json::from_str::<Envelope>(payload)
        .map(|_| ())
        .map_err(|_| INVALID.to_owned())
}

fn is_draft(db: &Connection) -> Result<bool, String> {
    let id: i32 = db
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .map_err(|_| INVALID)?;
    if id != APP_ID {
        return Ok(false);
    }
    let version: i32 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|_| INVALID)?;
    let single_table: bool = db.query_row(
        "SELECT count(*) = 1 AND max(type='table' AND name='secretary_draft') FROM sqlite_schema",
        [],
        |row| row.get(0),
    ).map_err(|_| INVALID)?;
    if version != VERSION || !single_table {
        return Err(INVALID.into());
    }
    Ok(true)
}

pub(super) fn read(path: &Path) -> Result<Option<String>, String> {
    let db =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| FAILED)?;
    if !is_draft(&db)? {
        return Ok(None);
    }
    let payload: String = db.query_row(
        "SELECT payload FROM secretary_draft WHERE id = 1 AND length(CAST(payload AS BLOB)) <= ?1",
        [LIMIT as i64],
        |row| row.get(0),
    ).map_err(|_| INVALID)?;
    validate(&payload)?;
    Ok(Some(payload))
}

pub(super) fn save(path: &Path, payload: &str) -> Result<(), String> {
    validate(payload)?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("champ"))
    {
        return Err(PROTECTED.into());
    }
    if path.try_exists().map_err(|_| FAILED)? {
        // Check the type again under the write lock. Opening without CREATE
        // prevents overwriting a live database or replacing a missing file.
        let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|_| PROTECTED)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| PROTECTED)?;
        if !is_draft(&tx).map_err(|_| PROTECTED)? {
            return Err(PROTECTED.into());
        }
        let changed = tx
            .execute(
                "UPDATE secretary_draft SET payload=?1 WHERE id=1",
                [payload],
            )
            .map_err(|_| FAILED)?;
        if changed != 1 {
            return Err(INVALID.into());
        }
        return tx.commit().map_err(|_| FAILED.into());
    }

    let tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or(FAILED)?).map_err(|_| FAILED)?;
    {
        let db = Connection::open(tmp.path()).map_err(|_| FAILED)?;
        db.pragma_update(None, "application_id", APP_ID)
            .map_err(|_| FAILED)?;
        db.pragma_update(None, "user_version", VERSION)
            .map_err(|_| FAILED)?;
        db.execute_batch("CREATE TABLE secretary_draft (id INTEGER PRIMARY KEY CHECK(id=1), payload TEXT NOT NULL)").map_err(|_| FAILED)?;
        db.execute("INSERT INTO secretary_draft VALUES(1,?1)", [payload])
            .map_err(|_| FAILED)?;
    }
    tmp.persist_noclobber(path).map_err(|_| FAILED)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const EMPTY: &str = r#"{"input":{"name":"","signups":""},"tab":"entries"}"#;
    const EDITED: &str =
        r#"{"input":{"name":"Кубок","signups":"incomplete","matByDivision":{"A":2}},"tab":"plan"}"#;

    #[test]
    fn secretary_draft_roundtrip_before_draw_and_after_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("Новый турнир.champ");
        save(&path, EMPTY).unwrap();
        assert_eq!(read(&path).unwrap().as_deref(), Some(EMPTY));
        save(&path, EDITED).unwrap();
        assert!(save(&path, r#"{"input":{}}"#).is_err());
        assert_eq!(read(&path).unwrap().as_deref(), Some(EDITED));
        let opened = super::super::OpenedTournament::Draft {
            draft_path: "draft.champ".into(),
            draft_payload: EDITED.into(),
        };
        let json = serde_json::to_value(opened).unwrap();
        assert_eq!(json["draftPayload"], EDITED);
        assert_eq!(json["draftPath"], "draft.champ");
    }

    #[test]
    fn secretary_draft_preserves_existing_database_and_unknown_files() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("results.champ");
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE results (winner TEXT); INSERT INTO results VALUES ('red');",
            )
            .unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(read(&path).unwrap().is_none());
        assert_eq!(save(&path, EDITED).unwrap_err(), PROTECTED);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::write(&path, b"not a database").unwrap();
        assert!(save(&path, EMPTY).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"not a database");
    }

    #[test]
    fn secretary_draft_unknown_version_is_never_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("newer.champ");
        save(&path, EDITED).unwrap();
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 2)
            .unwrap();
        assert!(read(&path).is_err());
        assert!(save(&path, EMPTY).is_err());
    }
}
