//! Portable single-file `.zip` backup archives combining a SQLite `.champ` database, all bout
//! journals, and a verification manifest.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::{Store, StoreError};

const MANIFEST_ENTRY: &str = "manifest.json";
const DB_ENTRY: &str = "tournament.champ";
const JOURNALS_PREFIX: &str = "journals/";

const MAX_ENTRIES: usize = 10_000;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_DB_BYTES: u64 = 512 * 1024 * 1024;
const MAX_JOURNAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_DIR_DEPTH: usize = 4;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_suffix() -> String {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{seq}", std::process::id())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub format: u32,
    pub schema_version: u32,
    pub db_bytes: u64,
    pub journal_files: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal_paths: Option<Vec<String>>,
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

    let suffix = unique_suffix();
    let tmp_db = parent.join(format!(".champtkd-snap-{suffix}.champ"));
    let tmp_zip = parent.join(format!(".champtkd-bak-{suffix}.zip.tmp"));

    let store = Store::open(db_path)?;
    let schema_version = store.schema_version()?;
    store.vacuum_into(&tmp_db)?;
    drop(store);

    let result = (|| -> Result<BackupManifest, StoreError> {
        let db_bytes = fs::metadata(&tmp_db)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?
            .len();

        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_zip)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        writer
            .start_file(DB_ENTRY, options)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        copy_file_into(&tmp_db, &mut writer)?;

        let mut journal_files = 0usize;
        let mut journal_paths = Vec::new();
        if let Some(dir) = journals_dir.filter(|d| d.is_dir()) {
            let mut entries = Vec::new();
            collect_files(dir, dir, 0, &mut entries)?;
            entries.sort();
            for (rel, full) in entries {
                let archive_name = format!("{JOURNALS_PREFIX}{rel}");
                writer
                    .start_file(&archive_name, options)
                    .map_err(|e| StoreError::Corrupt(e.to_string()))?;
                copy_file_into(&full, &mut writer)?;
                journal_paths.push(rel);
                journal_files += 1;
            }
        }

        let manifest = BackupManifest {
            format: 1,
            schema_version,
            db_bytes,
            journal_files,
            journal_paths: Some(journal_paths),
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
/// Uses a staging directory so any failure leaves no partial files behind, enforces strict
/// decompression bounds (zip-bomb defense) and Windows-safe paths, and verifies SQLite readability.
pub fn unpack_archive(
    zip_path: &Path,
    dest_db: &Path,
    dest_journals: &Path,
) -> Result<BackupManifest, StoreError> {
    unpack_archive_with_limits(
        zip_path,
        dest_db,
        dest_journals,
        MAX_DB_BYTES,
        MAX_JOURNAL_BYTES,
        MAX_TOTAL_BYTES,
    )
}

fn unpack_archive_with_limits(
    zip_path: &Path,
    dest_db: &Path,
    dest_journals: &Path,
    max_db_bytes: u64,
    max_journal_bytes: u64,
    max_total_bytes: u64,
) -> Result<BackupManifest, StoreError> {
    if dest_db.exists() || dest_journals.exists() {
        return Err(StoreError::Corrupt(
            "backup destination already exists".into(),
        ));
    }

    let file = File::open(zip_path).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    let mut archive = ZipArchive::new(file).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    if archive.len() > MAX_ENTRIES {
        return Err(StoreError::Corrupt(format!(
            "backup archive has too many entries ({})",
            archive.len()
        )));
    }

    let parent = dest_db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| StoreError::Corrupt(e.to_string()))?;

    let stage = parent.join(format!(".champtkd-unpack-{}", unique_suffix()));
    fs::create_dir(&stage).map_err(|e| StoreError::Corrupt(e.to_string()))?;

    let staged_db = stage.join(DB_ENTRY);
    let staged_journals = stage.join("journals");

    let result = (|| -> Result<BackupManifest, StoreError> {
        let mut extracted_db = false;
        let mut journal_files = 0usize;
        let mut total_bytes = 0u64;
        let mut seen_paths = HashSet::<String>::new();
        let mut extracted_paths = Vec::<String>::new();
        let mut manifest: Option<BackupManifest> = None;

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
                if manifest.is_some() {
                    return Err(StoreError::Corrupt(
                        "duplicate manifest.json entry in backup archive".into(),
                    ));
                }
                let mut raw = Vec::new();
                copy_bounded(
                    &mut entry,
                    &mut raw,
                    MAX_MANIFEST_BYTES,
                    &mut total_bytes,
                    max_total_bytes,
                )?;
                let parsed: BackupManifest =
                    serde_json::from_slice(&raw).map_err(|e| StoreError::Corrupt(e.to_string()))?;
                if parsed.format != 1 {
                    return Err(StoreError::Corrupt(format!(
                        "unsupported backup manifest format {}",
                        parsed.format
                    )));
                }
                manifest = Some(parsed);
            } else if name == DB_ENTRY {
                if extracted_db {
                    return Err(StoreError::Corrupt(
                        "duplicate tournament.champ entry in backup archive".into(),
                    ));
                }
                let mut out = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&staged_db)
                    .map_err(|e| StoreError::Corrupt(e.to_string()))?;
                copy_bounded(
                    &mut entry,
                    &mut out,
                    max_db_bytes,
                    &mut total_bytes,
                    max_total_bytes,
                )?;
                out.sync_all()
                    .map_err(|e| StoreError::Corrupt(e.to_string()))?;
                extracted_db = true;
            } else if let Some(rel) = name.strip_prefix(JOURNALS_PREFIX) {
                let safe = safe_relative_path(rel)?;
                let key = safe
                    .to_string_lossy()
                    .replace('\\', "/")
                    .to_ascii_lowercase();
                if !seen_paths.insert(key) {
                    return Err(StoreError::Corrupt(format!(
                        "duplicate journal path in backup archive: {rel}"
                    )));
                }
                let target = staged_journals.join(safe);
                if let Some(p) = target.parent() {
                    fs::create_dir_all(p).map_err(|e| StoreError::Corrupt(e.to_string()))?;
                }
                let mut out = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .map_err(|e| StoreError::Corrupt(e.to_string()))?;
                copy_bounded(
                    &mut entry,
                    &mut out,
                    max_journal_bytes,
                    &mut total_bytes,
                    max_total_bytes,
                )?;
                extracted_paths.push(rel.to_string());
                journal_files += 1;
            }
        }

        if !extracted_db {
            return Err(StoreError::Corrupt(
                "backup archive does not contain tournament.champ".into(),
            ));
        }

        // Integrity check BEFORE publishing to destination paths.
        let db_bytes = fs::metadata(&staged_db)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?
            .len();
        if db_bytes == 0 {
            return Err(StoreError::Corrupt(
                "backup archive contains an empty tournament.champ".into(),
            ));
        }
        let verified = Store::open_read_only(&staged_db)?;
        let schema_version = verified.schema_version()?;
        drop(verified);
        if schema_version == 0 {
            return Err(StoreError::Corrupt(
                "backup archive tournament.champ has uninitialized schema".into(),
            ));
        }
        let check_conn = rusqlite::Connection::open_with_flags(
            &staged_db,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let quick_check: String = check_conn
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
            .map_err(|e| StoreError::Corrupt(format!("SQLite integrity check failed: {e}")))?;
        drop(check_conn);
        if quick_check != "ok" {
            return Err(StoreError::Corrupt(format!(
                "corrupted SQLite database in backup archive: {quick_check}"
            )));
        }

        if let Some(declared) = manifest {
            if declared.db_bytes > 0 && declared.db_bytes != db_bytes {
                return Err(StoreError::Corrupt(format!(
                    "backup archive database size mismatch: manifest declares {} bytes, found {}",
                    declared.db_bytes, db_bytes
                )));
            }
            if declared.schema_version != schema_version {
                return Err(StoreError::Corrupt(format!(
                    "backup archive schema mismatch: manifest declares v{}, found v{}",
                    declared.schema_version, schema_version
                )));
            }
            if let Some(expected_paths) = declared.journal_paths {
                let missing: Vec<&str> = expected_paths
                    .iter()
                    .filter(|p| !seen_paths.contains(&p.replace('\\', "/").to_ascii_lowercase()))
                    .map(String::as_str)
                    .collect();
                if !missing.is_empty() {
                    return Err(StoreError::Corrupt(format!(
                        "backup archive is missing {} journal file(s): {}",
                        missing.len(),
                        missing.join(", ")
                    )));
                }
            }
            if declared.journal_files != journal_files {
                return Err(StoreError::Corrupt(format!(
                    "backup archive journal count mismatch: manifest declares {}, found {}",
                    declared.journal_files, journal_files
                )));
            }
        }

        if journal_files > 0 {
            if let Some(jp) = dest_journals.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(jp).map_err(|e| StoreError::Corrupt(e.to_string()))?;
            }
            fs::rename(&staged_journals, dest_journals)
                .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        }
        if let Err(err) = fs::rename(&staged_db, dest_db) {
            if journal_files > 0 {
                let _ = fs::remove_dir_all(dest_journals);
            }
            return Err(StoreError::Corrupt(err.to_string()));
        }

        extracted_paths.sort();
        Ok(BackupManifest {
            format: 1,
            schema_version,
            db_bytes,
            journal_files,
            journal_paths: Some(extracted_paths),
        })
    })();

    let _ = fs::remove_dir_all(&stage);
    result
}

fn copy_bounded(
    src: &mut impl Read,
    dst: &mut impl Write,
    entry_limit: u64,
    total_written: &mut u64,
    total_limit: u64,
) -> Result<u64, StoreError> {
    let remaining_total = total_limit.saturating_sub(*total_written);
    let effective_limit = entry_limit.min(remaining_total);
    let mut limited = src.take(effective_limit.saturating_add(1));
    let n = io::copy(&mut limited, dst).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    if n > effective_limit {
        return Err(StoreError::Corrupt(
            "backup archive exceeds maximum decompressed size limit".into(),
        ));
    }
    *total_written = total_written.saturating_add(n);
    Ok(n)
}

fn copy_file_into(path: &Path, dst: &mut impl Write) -> Result<(), StoreError> {
    let mut file = File::open(path).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    io::copy(&mut file, dst).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    Ok(())
}

fn collect_files(
    root: &Path,
    dir: &Path,
    depth: usize,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), StoreError> {
    if depth > MAX_DIR_DEPTH {
        return Err(StoreError::Corrupt(
            "journal directory nesting exceeds limit".into(),
        ));
    }
    for entry in fs::read_dir(dir).map_err(|e| StoreError::Corrupt(e.to_string()))? {
        let entry = entry.map_err(|e| StoreError::Corrupt(e.to_string()))?;
        let path = entry.path();
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(".champtkd-"))
        {
            continue;
        }
        let meta = fs::symlink_metadata(&path).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_files(root, &path, depth + 1, out)?;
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

fn is_windows_reserved_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn safe_relative_path(rel: &str) -> Result<PathBuf, StoreError> {
    if rel.contains('\\') || rel.contains(':') || rel.contains('\0') {
        return Err(StoreError::Corrupt(format!(
            "unsafe path in backup archive: {rel}"
        )));
    }
    let mut clean = PathBuf::new();
    let mut depth = 0usize;
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => {
                let s = part
                    .to_str()
                    .ok_or_else(|| StoreError::Corrupt("non-utf8 path in backup archive".into()))?;
                if s.is_empty()
                    || s.ends_with('.')
                    || s.ends_with(' ')
                    || s.chars().any(char::is_control)
                    || is_windows_reserved_name(s)
                {
                    return Err(StoreError::Corrupt(format!(
                        "unsafe path segment in backup archive: {rel}"
                    )));
                }
                depth += 1;
                // Allow up to MAX_DIR_DEPTH nested directories plus 1 filename component,
                // matching `collect_files` on write.
                if depth > MAX_DIR_DEPTH + 1 {
                    return Err(StoreError::Corrupt(format!(
                        "path nested too deeply in backup archive: {rel}"
                    )));
                }
                clean.push(s);
            }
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
    fn rejects_traversal_ads_and_windows_reserved_device_names() {
        for bad in [
            "../escape.jnl",
            "/etc/passwd",
            "1/bout.jnl:ads",
            "1/CON.jnl",
            "NUL",
            "1/COM1.jnl",
            "1/trailing.",
            "1/trailing ",
            "a\\b.jnl",
            "1/2/3/4/5/too-deep.jnl",
        ] {
            assert!(safe_relative_path(bad).is_err(), "{bad} must be rejected");
        }
        assert!(safe_relative_path("1/bout-00001.jnl").is_ok());
        assert!(safe_relative_path("1/2/3/4/at-limit.jnl").is_ok());
    }

    #[test]
    fn rejects_zip_bomb_and_leaves_no_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("bomb.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut w = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            w.start_file(DB_ENTRY, opts).unwrap();
            // 512 KB of zeros deflates to ~600 bytes, exceeding a 64 KB limit.
            w.write_all(&vec![0u8; 512 * 1024]).unwrap();
            w.finish().unwrap();
        }
        let dest_db = dir.path().join("out").join("cup.champ");
        let dest_j = dir.path().join("out").join("cup.champ.journals");
        let err = unpack_archive_with_limits(
            &zip_path,
            &dest_db,
            &dest_j,
            64 * 1024,
            64 * 1024,
            128 * 1024,
        );
        assert!(err.is_err());
        assert!(!dest_db.exists(), "partial db must not be left behind");
        assert!(!dest_j.exists(), "partial journals must not be left behind");
    }

    #[test]
    fn rejects_corrupt_sqlite_inside_zip_and_cleans_up_staging() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("corrupt.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut w = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            w.start_file(DB_ENTRY, opts).unwrap();
            w.write_all(b"not a valid sqlite database").unwrap();
            w.start_file("journals/1/bout-00001.jnl", opts).unwrap();
            w.write_all(b"journal").unwrap();
            w.finish().unwrap();
        }
        let out_dir = dir.path().join("out");
        let dest_db = out_dir.join("cup.champ");
        let dest_j = out_dir.join("cup.champ.journals");
        assert!(unpack_archive(&zip_path, &dest_db, &dest_j).is_err());
        assert!(!dest_db.exists());
        assert!(!dest_j.exists());
        // No leftover `.champtkd-unpack-*` directory either!
        let leftovers: Vec<_> = fs::read_dir(&out_dir).unwrap().collect();
        assert!(
            leftovers.is_empty(),
            "leftover staging files: {leftovers:?}"
        );
    }

    #[test]
    fn rejects_archive_missing_journal_declared_by_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let src_db = dir.path().join("cup.champ");
        let src_j = dir.path().join("cup.champ.journals");
        Store::open(&src_db).unwrap();
        fs::create_dir_all(src_j.join("1")).unwrap();
        fs::write(src_j.join("1").join("bout-00001.jnl"), b"journal-bytes").unwrap();

        let full_zip = dir.path().join("full.zip");
        pack_archive(&src_db, Some(&src_j), &full_zip).unwrap();

        // Build a tampered copy containing manifest.json + tournament.champ, but missing the journal.
        let incomplete_zip = dir.path().join("incomplete.zip");
        {
            let mut reader = ZipArchive::new(File::open(&full_zip).unwrap()).unwrap();
            let mut writer = ZipWriter::new(File::create(&incomplete_zip).unwrap());
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for i in 0..reader.len() {
                let mut e = reader.by_index(i).unwrap();
                let name = e.name().unwrap().to_string();
                if name.starts_with(JOURNALS_PREFIX) {
                    continue;
                }
                writer.start_file(&name, opts).unwrap();
                io::copy(&mut e, &mut writer).unwrap();
            }
            writer.finish().unwrap();
        }

        let dest_db = dir.path().join("restored").join("cup.champ");
        let dest_j = dir.path().join("restored").join("cup.champ.journals");
        let err = unpack_archive(&incomplete_zip, &dest_db, &dest_j).unwrap_err();
        assert!(
            err.to_string().contains("bout-00001.jnl") || err.to_string().contains("journal"),
            "unexpected error: {err}"
        );
        assert!(!dest_db.exists(), "incomplete restore must not publish db");
    }

    #[test]
    fn pack_and_unpack_agree_on_max_directory_depth() {
        let dir = tempfile::tempdir().unwrap();
        let src_db = dir.path().join("cup.champ");
        let src_j = dir.path().join("cup.champ.journals");
        Store::open(&src_db).unwrap();
        let at_limit = src_j.join("a").join("b").join("c").join("d");
        fs::create_dir_all(&at_limit).unwrap();
        fs::write(at_limit.join("bout-00001.jnl"), b"ok").unwrap();

        let zip_path = dir.path().join("depth4.zip");
        pack_archive(&src_db, Some(&src_j), &zip_path).unwrap();

        let dest_db = dir.path().join("out").join("cup.champ");
        let dest_j = dir.path().join("out").join("cup.champ.journals");
        let restored = unpack_archive(&zip_path, &dest_db, &dest_j).unwrap();
        assert_eq!(restored.journal_files, 1);
        assert!(dest_j.join("a/b/c/d/bout-00001.jnl").is_file());

        // Depth 5 must fail on write as well.
        let too_deep = at_limit.join("e");
        fs::create_dir_all(&too_deep).unwrap();
        fs::write(too_deep.join("bout-00002.jnl"), b"too-deep").unwrap();
        let zip_bad = dir.path().join("depth5.zip");
        assert!(pack_archive(&src_db, Some(&src_j), &zip_bad).is_err());
    }
}
