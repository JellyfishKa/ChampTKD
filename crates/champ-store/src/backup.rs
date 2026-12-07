//! Portable single-file `.zip` backup archives combining a SQLite `.champ` database, all bout
//! journals, and a verification manifest.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::{Store, StoreError};

const MANIFEST_ENTRY: &str = "manifest.json";
const DB_ENTRY: &str = "tournament.champ";
const JOURNALS_PREFIX: &str = "journals/";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub format: u32,
    pub schema_version: u32,
    pub db_bytes: u64,
    pub journal_files: usize,
}

/// Packs a consistent SQLite snapshot of `db_path` and every regular file inside `journals_dir`
/// into a portable ZIP archive at `dest_zip` (written atomically via a sibling temp file).
pub fn pack_archive(
    db_path: &Path,
    journals_dir: Option<&Path>,
    dest_zip: &Path,
) -> Result<BackupManifest, StoreError> {
    let parent = dest_zip
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| StoreError::Corrupt(e.to_string()))?;

    let tmp_db = parent.join(format!(".champtkd-snap-{}.champ", std::process::id()));
    let tmp_zip = parent.join(format!(".champtkd-bak-{}.zip.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp_db);
    let _ = fs::remove_file(&tmp_zip);

    let store = Store::open(db_path)?;
    let schema_version = store.schema_version()?;
    store.vacuum_into(&tmp_db)?;
    drop(store);

    let result = (|| -> Result<BackupManifest, StoreError> {
        let db_bytes = fs::metadata(&tmp_db)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?
            .len();

        let file = File::create(&tmp_zip).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        writer
            .start_file(DB_ENTRY, options)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        copy_file_into(&tmp_db, &mut writer)?;

        let mut journal_files = 0usize;
        if let Some(dir) = journals_dir.filter(|d| d.is_dir()) {
            let mut entries = Vec::new();
            collect_files(dir, dir, &mut entries)?;
            entries.sort();
            for (rel, full) in entries {
                let archive_name = format!("{JOURNALS_PREFIX}{rel}");
                writer
                    .start_file(&archive_name, options)
                    .map_err(|e| StoreError::Corrupt(e.to_string()))?;
                copy_file_into(&full, &mut writer)?;
                journal_files += 1;
            }
        }

        let manifest = BackupManifest {
            format: 1,
            schema_version,
            db_bytes,
            journal_files,
        };
        let manifest_bytes =
            serde_json::to_vec_pretty(&manifest).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        writer
            .start_file(MANIFEST_ENTRY, options)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        writer
            .write_all(&manifest_bytes)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;

        let finished = writer
            .finish()
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        finished
            .sync_all()
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        fs::rename(&tmp_zip, dest_zip).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        Ok(manifest)
    })();

    let _ = fs::remove_file(&tmp_db);
    if result.is_err() {
        let _ = fs::remove_file(&tmp_zip);
    }
    result
}

/// Extracts and validates a ChampTKD ZIP archive into `dest_db` and `dest_journals`.
/// Rejects path traversal (`..` / absolute paths) and verifies the extracted SQLite opens cleanly.
pub fn unpack_archive(
    zip_path: &Path,
    dest_db: &Path,
    dest_journals: &Path,
) -> Result<BackupManifest, StoreError> {
    let file = File::open(zip_path).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    let mut archive = ZipArchive::new(file).map_err(|e| StoreError::Corrupt(e.to_string()))?;

    let mut manifest: Option<BackupManifest> = None;
    let mut extracted_db = false;
    let mut journal_files = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| StoreError::Corrupt(e.to_string()))?
            .to_string();
        if entry.is_dir() {
            continue;
        }
        if name == MANIFEST_ENTRY {
            let mut raw = Vec::new();
            entry
                .read_to_end(&mut raw)
                .map_err(|e| StoreError::Corrupt(e.to_string()))?;
            manifest =
                Some(serde_json::from_slice(&raw).map_err(|e| StoreError::Corrupt(e.to_string()))?);
        } else if name == DB_ENTRY {
            if let Some(parent) = dest_db.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent).map_err(|e| StoreError::Corrupt(e.to_string()))?;
            }
            let mut out = File::create(dest_db).map_err(|e| StoreError::Corrupt(e.to_string()))?;
            io::copy(&mut entry, &mut out).map_err(|e| StoreError::Corrupt(e.to_string()))?;
            out.sync_all()
                .map_err(|e| StoreError::Corrupt(e.to_string()))?;
            extracted_db = true;
        } else if let Some(rel) = name.strip_prefix(JOURNALS_PREFIX) {
            let safe = safe_relative_path(rel)?;
            let target = dest_journals.join(safe);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| StoreError::Corrupt(e.to_string()))?;
            }
            let mut out = File::create(&target).map_err(|e| StoreError::Corrupt(e.to_string()))?;
            io::copy(&mut entry, &mut out).map_err(|e| StoreError::Corrupt(e.to_string()))?;
            journal_files += 1;
        }
    }

    if !extracted_db {
        return Err(StoreError::Corrupt(
            "backup archive does not contain tournament.champ".into(),
        ));
    }

    // Integrity check: ensure the extracted SQLite file is valid and readable.
    let verified = Store::open_read_only(dest_db)?;
    let schema_version = verified.schema_version()?;
    let db_bytes = fs::metadata(dest_db)
        .map_err(|e| StoreError::Corrupt(e.to_string()))?
        .len();
    Ok(manifest.unwrap_or(BackupManifest {
        format: 1,
        schema_version,
        db_bytes,
        journal_files,
    }))
}

fn copy_file_into(path: &Path, dst: &mut impl Write) -> Result<(), StoreError> {
    let mut file = File::open(path).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    io::copy(&mut file, dst).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    Ok(())
}

fn collect_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), StoreError> {
    for entry in fs::read_dir(dir).map_err(|e| StoreError::Corrupt(e.to_string()))? {
        let entry = entry.map_err(|e| StoreError::Corrupt(e.to_string()))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_files(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| StoreError::Corrupt(e.to_string()))?;
            let normalized = rel.to_string_lossy().replace('\\', "/");
            out.push((normalized, path));
        }
    }
    Ok(())
}

fn safe_relative_path(rel: &str) -> Result<PathBuf, StoreError> {
    let mut clean = PathBuf::new();
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            _ => {
                return Err(StoreError::Corrupt(format!(
                    "unsafe path in backup archive: {rel}"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(StoreError::Corrupt("empty path in backup archive".into()));
    }
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_and_unpacks_database_with_journals_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("cup.champ");
        let journals = dir.path().join("cup.champ.journals");
        fs::create_dir_all(journals.join("1")).unwrap();
        fs::write(
            journals.join("1").join("bout-00001.jnl"),
            b"sample-journal-data",
        )
        .unwrap();

        let store = Store::open(&db).unwrap();
        drop(store);

        let zip = dir.path().join("backup.zip");
        let manifest = pack_archive(&db, Some(&journals), &zip).unwrap();
        assert_eq!(manifest.journal_files, 1);
        assert!(manifest.db_bytes > 0);

        let restored_db = dir.path().join("restored").join("cup.champ");
        let restored_journals = dir.path().join("restored").join("cup.champ.journals");
        let unpacked = unpack_archive(&zip, &restored_db, &restored_journals).unwrap();
        assert_eq!(unpacked.journal_files, 1);
        assert_eq!(
            fs::read(restored_journals.join("1").join("bout-00001.jnl")).unwrap(),
            b"sample-journal-data"
        );
    }

    #[test]
    fn rejects_path_traversal_entries() {
        assert!(safe_relative_path("../escape.jnl").is_err());
        assert!(safe_relative_path("/etc/passwd").is_err());
        assert!(safe_relative_path("1/bout-00001.jnl").is_ok());
    }
}
