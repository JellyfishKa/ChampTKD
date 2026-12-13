//! Local recovery point before detaching a mat, including its unsent outbox.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

/// Keep the source and its pairing sidecars in place. The copy may later be opened
/// on another machine and must not authenticate as the original mat.
pub(super) fn create(source: &Path, data_dir: &Path, mat: Option<u16>) -> Result<PathBuf, String> {
    let root = data_dir.join("mat-backups");
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    if !fs::symlink_metadata(&root)
        .map_err(|e| e.to_string())?
        .is_dir()
    {
        return Err("Invalid mat backup directory".into());
    }

    // The exclusive directory also protects against same-second resets. Only
    // this attempt's files are cleaned up if copying or verification fails.
    let prefix = chrono::Local::now().format("%Y%m%d-%H%M%S-").to_string();
    let folder = tempfile::Builder::new()
        .prefix(&prefix)
        .tempdir_in(&root)
        .map_err(|e| e.to_string())?;
    let name = mat.map_or_else(|| "mat.champ".to_owned(), |id| format!("mat-{id}.champ"));
    let target = folder.path().join(name);
    let report = super::copy_tournament_with_journals(source, &target)?;
    let db = Connection::open_with_flags(&target, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    let check: String = db
        .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if check != "ok" {
        return Err("Failed mat backup integrity check".into());
    }
    drop(db);
    fs::OpenOptions::new()
        .write(true)
        .open(&target)
        .and_then(|file| file.sync_all())
        .map_err(|e| e.to_string())?;
    // The host can send results without their original bout journals. Retain
    // those rows too, and distinguish this from a failed local file copy.
    if report.missing_journals > 0 {
        tracing::warn!(
            missing_journals = report.missing_journals,
            "Some mat result journals were not present on this laptop"
        );
    }
    let _ = folder.keep();
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mat::journals_dir;
    use champ_store::Store;

    #[test]
    fn keeps_pending_results_receipts_and_available_journals_but_no_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.champ");
        let store = Store::open(&source).unwrap();
        // Keep the WAL open, as it is when the operator requests the reset.
        let db = Connection::open(&source).unwrap();
        db.execute_batch(
            "INSERT INTO mat_outbox VALUES
                (1, 'sent', 10, 17, '1:1', 1, 'remote.jnl', '{}'),
                (2, 'pending', 11, 17, '1:2', 1, 'local.jnl', '{}');
             CREATE TABLE lan_result_receipt(id TEXT PRIMARY KEY);
             INSERT INTO lan_result_receipt VALUES ('sent');",
        )
        .unwrap();
        let journal = journals_dir(&source).join("17");
        fs::create_dir_all(&journal).unwrap();
        fs::write(journal.join("local.jnl"), b"bout data").unwrap();
        for ext in ["lan", "mat"] {
            fs::write(source.with_extension(ext), b"private").unwrap();
        }

        let first = create(&source, dir.path(), Some(2)).unwrap();
        let second = create(&source, dir.path(), Some(2)).unwrap();
        assert_ne!(first.parent(), second.parent());
        assert!(first.starts_with(dir.path().join("mat-backups")));
        assert!(second.is_file());
        let backup = Store::open_read_only(&first).unwrap();
        assert_eq!(backup.load_outbox().unwrap(), store.load_outbox().unwrap());
        assert!(backup.is_foreign_result_receipt("sent").unwrap());
        assert!(!backup.is_foreign_result_receipt("pending").unwrap());
        assert_eq!(
            fs::read(journals_dir(&first).join("17/local.jnl")).unwrap(),
            b"bout data"
        );
        for ext in ["lan", "mat"] {
            assert!(!first.with_extension(ext).exists());
            assert_eq!(fs::read(source.with_extension(ext)).unwrap(), b"private");
        }
        assert_eq!(fs::read(journal.join("local.jnl")).unwrap(), b"bout data");
    }

    #[test]
    fn failed_reset_backup_leaves_source_and_earlier_backups_alone() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("local.champ");
        let root = dir.path().join("mat-backups");
        Store::open(&source).unwrap();
        fs::write(&root, b"occupied").unwrap();
        assert!(create(&source, dir.path(), None).is_err());
        assert_eq!(fs::read(&root).unwrap(), b"occupied");
        fs::remove_file(&root).unwrap();
        let good = create(&source, dir.path(), None).unwrap();
        let damaged = dir.path().join("damaged.champ");
        fs::write(&damaged, b"damaged").unwrap();
        assert!(create(&damaged, dir.path(), None).is_err());
        assert_eq!(fs::read(&damaged).unwrap(), b"damaged");
        assert!(good.is_file());
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }
}
