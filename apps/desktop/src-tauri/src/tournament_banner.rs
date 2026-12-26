//! One banner per tournament. The filtered LAN copy retains this table, and
//! subsequent assignment polls exchange only the revision until it changes.
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Banner {
    pub revision: String,
    pub data_url: Option<String>,
    pub date: Option<String>,
}

fn message(err: impl std::fmt::Display) -> String {
    err.to_string()
}

fn validate(image: Option<&str>, date: Option<&str>) -> Result<(), String> {
    if date.is_some_and(|s| s.len() > 32 || s.chars().any(char::is_control)) {
        return Err("Invalid tournament date".into());
    }
    let Some(url) = image else { return Ok(()) };
    let (mime, data) = url.split_once(";base64,").ok_or("Invalid banner")?;
    if !matches!(
        mime,
        "data:image/png" | "data:image/jpeg" | "data:image/webp" | "data:image/gif"
    ) || data.is_empty()
        || data.len() > 2_000_000
        || data.len() % 4 != 0
        || data.ends_with("===")
        || !data
            .trim_end_matches('=')
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
    {
        return Err("Invalid banner".into());
    }
    Ok(())
}

fn digest(image: Option<&str>, date: Option<&str>) -> String {
    let mut sha = Sha256::new();
    sha.update(date.unwrap_or_default());
    sha.update([0]);
    sha.update(image.unwrap_or_default());
    format!("{:x}", sha.finalize())
}

fn start_date(db: &Connection) -> Result<Option<String>, String> {
    db.query_row(
        "SELECT strftime('%d.%m.%Y', start_date) FROM tournament WHERE id=1",
        [],
        |row| row.get(0),
    )
    .map_err(message)
}

pub(crate) fn revision(db: &Connection) -> Result<String, String> {
    if db
        .table_exists(None, "tournament_banner")
        .map_err(message)?
    {
        if let Some(rev) = db
            .query_row(
                "SELECT revision FROM tournament_banner WHERE id=1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(message)?
        {
            return Ok(rev);
        }
    }
    Ok(digest(None, start_date(db)?.as_deref()))
}

pub(crate) fn changed(db: &Connection, known: Option<&str>) -> Result<Option<Banner>, String> {
    let tx = db.unchecked_transaction().map_err(message)?;
    let revision = revision(&tx)?;
    if known == Some(&revision) {
        return Ok(None);
    }
    let row: Option<(Option<String>, Option<String>)> = if tx
        .table_exists(None, "tournament_banner")
        .map_err(message)?
    {
        tx.query_row("SELECT data_url,date FROM tournament_banner WHERE id=1 AND length(COALESCE(data_url,''))<=2000100", [], |r| Ok((r.get(0)?,r.get(1)?))).optional().map_err(message)?
    } else {
        None
    };
    let (data_url, date) = match row {
        Some(row) => row,
        None => (None, start_date(&tx)?),
    };
    validate(data_url.as_deref(), date.as_deref())?;
    if revision != digest(data_url.as_deref(), date.as_deref()) {
        return Err("Damaged banner".into());
    }
    Ok(Some(Banner {
        revision,
        data_url,
        date,
    }))
}

pub(crate) fn save(path: &Path, image: Option<&str>, date: Option<&str>) -> Result<(), String> {
    validate(image, date)?;
    let mut db =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(message)?;
    let _ = db.busy_timeout(std::time::Duration::from_secs(5));
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(message)?;
    let stored = start_date(&tx)?;
    let date = date.or(stored.as_deref());
    let revision = digest(image, date);
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS tournament_banner (
        id INTEGER PRIMARY KEY CHECK(id=1), revision TEXT NOT NULL, data_url TEXT, date TEXT
    )",
    )
    .map_err(message)?;
    tx.execute(
        "INSERT OR REPLACE INTO tournament_banner(id,revision,data_url,date) VALUES(1,?1,?2,?3)",
        (&revision, image, date),
    )
    .map_err(message)?;
    tx.commit().map_err(message)
}
