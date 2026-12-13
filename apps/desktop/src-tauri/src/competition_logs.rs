//! Tournament-only diagnostics. The source of truth is always the append-only files on
//! the mat. Transfer cursors are disposable; after a restart we verify the existing prefix.
//! Nothing in this module can acknowledge or mutate a tournament result.
use crate::{logging, mat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

// Maximum payload per exchange, not a limit on the file or the competition.
const BLOCK: usize = 128 * 1024;
type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    Pending,
    Ready,
    Failed,
}

#[derive(Default, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub(crate) ready: Vec<u16>,
    pub(crate) pending: Vec<u16>,
    pub(crate) failed: Vec<u16>,
    pub(crate) local_error: bool,
}
impl Collection {
    pub(crate) fn add(&mut self, mat: u16, report: Option<&(Instant, Progress)>) {
        match report {
            Some((_, Progress::Failed)) => self.failed.push(mat),
            Some((at, Progress::Ready)) if at.elapsed() < Duration::from_secs(10) => {
                self.ready.push(mat)
            }
            _ => self.pending.push(mat),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Frame {
    Report(String, Progress),
    Probe {
        source: String,
        file: String,
    },
    Append {
        source: String,
        file: String,
        at: u64,
        bytes: Vec<u8>,
    },
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Receipt {
    len: u64,
    hash: Option<[u8; 32]>,
}

fn hex(name: &str) -> bool {
    name.len() == 32
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn app_log(name: &str) -> bool {
    name.strip_prefix("app-")
        .and_then(|s| s.strip_suffix(".log"))
        .is_some_and(hex)
}
fn division(name: &str) -> bool {
    name.parse::<i64>().is_ok_and(|v| v.to_string() == name)
}
fn journal(name: &str) -> bool {
    name.len() <= 128
        && name.starts_with("bout-")
        && (name.ends_with(".jnl")
            || name.ends_with(".jnl.damaged")
            || name
                .split_once(".jnl.damaged-")
                .is_some_and(|(_, n)| n.parse::<u32>().is_ok()))
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
fn allowed(key: &str) -> bool {
    app_log(key)
        || key
            .strip_prefix("journals/")
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(id, name)| division(id) && journal(name))
}

// Reject symlinks, directory junctions and other reparse points at *each* level.
// We must never upload a sibling database, .lan/.mat credentials or an arbitrary path.
fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}
fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) if linked(&m) => Err("Linked log path".into()),
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(err(e)),
    }
}
pub(crate) fn ensure_dir(path: &Path) -> Result<()> {
    if metadata(path)?.is_none() {
        if let Err(e) = fs::create_dir(path) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(err(e));
            }
        }
    }
    if !metadata(path)?.is_some_and(|m| m.is_dir()) {
        return Err("Invalid log directory".into());
    }
    Ok(())
}
fn entries(path: &Path) -> Result<Vec<(String, PathBuf)>> {
    if metadata(path)?.is_none() {
        return Ok(Vec::new());
    }
    fs::read_dir(path)
        .map_err(err)?
        .map(|e| {
            let entry = e.map_err(err)?;
            Ok((
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            ))
        })
        .collect()
}
#[derive(Clone, PartialEq, Eq)]
struct Source {
    modified: Option<std::time::SystemTime>,
    path: PathBuf,
    len: u64,
}
type Files = BTreeMap<String, Source>;
fn collect_files(logs: &Path, journals: &Path) -> Result<Files> {
    let mut files = Files::new();
    let mut add = |key: String, path: PathBuf| -> Result<()> {
        if let Some(m) = metadata(&path)? {
            if !m.is_file() || !allowed(&key) {
                return Err("Invalid log".into());
            }
            files.insert(
                key,
                Source {
                    path,
                    len: m.len(),
                    modified: m.modified().ok(),
                },
            );
        }
        Ok(())
    };
    for (name, file) in entries(logs)? {
        if app_log(&name) {
            add(name, file)?;
        }
    }
    for (id, group) in entries(journals)? {
        if division(&id) {
            for (name, file) in entries(&group)? {
                if journal(&name) {
                    add(format!("journals/{id}/{name}"), file)?;
                }
            }
        }
    }
    Ok(files)
}
fn sources(db: &Path) -> Result<Files> {
    collect_files(&logging::tournament_log_dir(db), &mat::journals_dir(db))
}

fn hash_prefix(file: &mut File, n: u64) -> Result<[u8; 32]> {
    file.rewind().map_err(err)?;
    let mut sha = Sha256::new();
    let len = io::copy(&mut file.take(n), &mut sha).map_err(err)?;
    if len != n {
        return Err("Short log read".into());
    }
    Ok(sha.finalize().into())
}

fn mark_pending(marker: &Path) -> Result<()> {
    if metadata(marker)?.is_none() {
        File::create_new(marker).map_err(err)?;
    }
    Ok(())
}

fn remote_directory(db: &Path, mat: u16, source: &str) -> Result<PathBuf> {
    if !hex(source) || !(1..=50).contains(&mat) {
        return Err("Invalid log source".into());
    }
    let mut path = logging::tournament_log_dir(db);
    ensure_dir(&path)?;
    for segment in ["remote", &format!("mat-{mat}"), source] {
        path.push(segment);
        ensure_dir(&path)?;
    }
    Ok(path)
}

pub(crate) fn receive(db: &Path, mat: u16, frame: Frame) -> Result<(Receipt, Progress)> {
    let (source, key, write) = match frame {
        Frame::Report(source, progress) => {
            let path = remote_directory(db, mat, &source)?;
            let marker = path.join("pending");
            if progress == Progress::Ready {
                if metadata(&marker)?.is_some() {
                    fs::remove_file(marker).map_err(err)?;
                }
                // Changing laptops must not hide an unfinished upload from the old copy.
                for (id, folder) in entries(path.parent().ok_or("Missing mat folder")?)? {
                    if hex(&id)
                        && id != source
                        && metadata(&folder)?.is_some()
                        && metadata(&folder.join("pending"))?.is_some()
                    {
                        return Ok((Receipt::default(), Progress::Failed));
                    }
                }
            } else {
                mark_pending(&marker)?;
            }
            return Ok((Receipt::default(), progress));
        }
        Frame::Probe { source, file } => (source, file, None),
        Frame::Append {
            source,
            file,
            at,
            bytes,
        } => (source, file, Some((at, bytes))),
    };
    if !allowed(&key) {
        return Err("Invalid log address".into());
    }
    let mut path = remote_directory(db, mat, &source)?;
    mark_pending(&path.join("pending"))?;
    let mut parts = key.split('/').peekable();
    while let Some(segment) = parts.next() {
        path.push(segment);
        if parts.peek().is_some() {
            ensure_dir(&path)?;
        }
    }
    let len = metadata(&path)?.map_or(0, |m| m.len());
    let receipt = if let Some((at, bytes)) = write {
        if bytes.is_empty() || bytes.len() > BLOCK || at != len {
            return Err("Log offset mismatch".into());
        }
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(err)?;
        f.write_all(&bytes).map_err(err)?;
        f.sync_data().map_err(err)?;
        Receipt {
            len: at + bytes.len() as u64,
            hash: None,
        }
    } else {
        if len == 0 {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(err)?;
        }
        let hash = if len > 0 {
            Some(hash_prefix(&mut File::open(path).map_err(err)?, len)?)
        } else {
            None
        };
        Receipt { len, hash }
    };
    Ok((receipt, Progress::Pending))
}

#[derive(Default)]
pub(crate) struct Upload {
    epoch: String,
    sent: BTreeMap<String, (u64, Option<std::time::SystemTime>)>,
}
impl Upload {
    pub(crate) fn sync(
        &mut self,
        db: &Path,
        epoch: &str,
        mut send: impl FnMut(Frame) -> Result<Receipt>,
    ) -> Result<()> {
        if self.epoch != epoch {
            self.epoch = epoch.to_owned();
            self.sent.clear();
        }
        // A fresh pairing gets a new .champ name. Resume keeps it even if the IP changes.
        let source = format!(
            "{:x}",
            Sha256::digest(
                db.file_name()
                    .ok_or("Missing tournament")?
                    .as_encoded_bytes()
            )
        )[..32]
            .to_owned();
        let mut incomplete = logging::tournament_log_failed(db);
        let files = match sources(db) {
            Ok(files) => files,
            Err(e) => {
                let _ = send(Frame::Report(source.clone(), Progress::Failed));
                return Err(e);
            }
        };
        let mut failed = None;
        let mut changed = false;
        for (key, file) in &files {
            if self.sent.get(key) == Some(&(file.len, file.modified)) {
                continue;
            }
            changed = true;
            if self.sent.get(key).is_some_and(|(len, _)| *len >= file.len) {
                // Repaired/truncated file: check the whole archived prefix once more.
                self.sent.remove(key);
            }
            if let Err(e) = self.transfer(key, file, &source, &mut send) {
                self.sent.remove(key);
                incomplete = true;
                failed = Some(e);
                // Stop immediately on a connection failure, even with thousands of files.
                send(Frame::Report(source.clone(), Progress::Failed))?;
            }
        }
        incomplete |= logging::tournament_log_failed(db)
            || self.sent.keys().any(|key| !files.contains_key(key));
        let status = if incomplete {
            Progress::Failed
        } else if changed && sources(db)? != files {
            // The first pass may have been a large offline backlog. Don't report ready
            // if a new fight started or the last file grew during that transfer.
            Progress::Pending
        } else {
            Progress::Ready
        };
        send(Frame::Report(source, status))?;
        failed.map_or(Ok(()), Err)
    }

    fn transfer(
        &mut self,
        key: &str,
        file: &Source,
        source: &str,
        send: &mut impl FnMut(Frame) -> Result<Receipt>,
    ) -> Result<()> {
        let mut f = File::open(&file.path).map_err(err)?;
        let mut at = match self.sent.get(key) {
            Some(&(offset, _)) => offset,
            None => {
                let reply = send(Frame::Probe {
                    source: source.into(),
                    file: key.into(),
                })?;
                if reply.len > file.len
                    || (reply.len > 0 && Some(hash_prefix(&mut f, reply.len)?) != reply.hash)
                {
                    return Err("Archived log prefix differs; both copies preserved".into());
                }
                reply.len
            }
        };
        if at > file.len {
            return Err("Local journal shortened".into());
        }
        f.seek(SeekFrom::Start(at)).map_err(err)?;
        while at < file.len {
            let count = (file.len - at).min(BLOCK as u64) as usize;
            let mut bytes = vec![0; count];
            f.read_exact(&mut bytes).map_err(err)?;
            let receipt = send(Frame::Append {
                source: source.into(),
                file: key.into(),
                at,
                bytes,
            })?;
            at += count as u64;
            if receipt.len != at {
                return Err("Log receipt mismatch".into());
            }
        }
        self.sent.insert(key.into(), (at, file.modified));
        Ok(())
    }
}

// Take sizes before writing the ZIP. A new append during export is part of the next
// export. There is no need to block judging or read an entire competition into memory.
fn archive_files(db: &Path) -> Result<Files> {
    let mut files = Files::new();
    for (name, file) in sources(db)? {
        files.insert(format!("head/{name}"), file);
    }
    let logs = logging::tournament_log_dir(db);
    for (folder, path) in entries(&logs.join("remote"))? {
        if !folder
            .strip_prefix("mat-")
            .is_some_and(|s| s.parse::<u16>().is_ok_and(|m| (1..=50).contains(&m)))
        {
            continue;
        }
        for (source, dir) in entries(&path)? {
            if !hex(&source) {
                continue;
            }
            for (name, file) in collect_files(&dir, &dir.join("journals"))? {
                files.insert(format!("{folder}/{source}/{name}"), file);
            }
        }
    }
    Ok(files)
}

#[cfg(test)]
pub(crate) fn export(
    db: &Path,
    destination: &Path,
    events: &Path,
    status: Collection,
) -> Result<Collection> {
    let rows = champ_store::Store::open_read_only(db)
        .map_err(err)?
        .load_outbox()
        .map_err(err)?;
    export_snapshot(db, destination, events, status, &rows)
}

pub(crate) fn export_snapshot(
    db: &Path,
    destination: &Path,
    events: &Path,
    mut status: Collection,
    rows: &[champ_store::OutboxItem],
) -> Result<Collection> {
    if !destination
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
        || destination.try_exists().map_err(err)?
    {
        return Err("Choose a new ZIP file".into());
    }
    let dir = destination.parent().ok_or("Missing destination folder")?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    let mut writer = ZipWriter::new(temp.as_file_mut());
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut files = archive_files(db)?;
    files.insert(
        "events.json".into(),
        Source {
            path: events.to_owned(),
            modified: None,
            len: fs::metadata(events).map_err(err)?.len(),
        },
    );
    let mut present = BTreeSet::new();
    let mut invalid = BTreeSet::new();
    for (name, src) in files {
        if let Some((_, key)) = name.split_once("/journals/") {
            present.insert(key.to_owned());
        }
        writer
            .start_file(&name, opts.large_file(src.len >= u32::MAX as u64))
            .map_err(err)?;
        let mut f = File::open(&src.path).map_err(err)?.take(src.len);
        if io::copy(&mut f, &mut writer).map_err(err)? != src.len {
            return Err("Log changed while exporting".into());
        }
        if name.contains("/journals/") {
            writer
                .start_file(
                    format!("{name}.jsonl"),
                    opts.large_file(src.len >= u32::MAX as u64 / 2),
                )
                .map_err(err)?;
            let input = File::open(&src.path).map_err(err)?.take(src.len);
            if !champ_store::bout_journal::write_json_lines(input, &mut writer).map_err(err)? {
                invalid.insert(name);
            }
        }
    }
    // Includes score-sheet attempts, tie-breaks, corrections, reversals and confirmations.
    // No tournament database, phone/host credentials or other tournaments are copied.
    let mut missing = BTreeSet::new();
    writer.start_file("results.jsonl", opts).map_err(err)?;
    for item in rows {
        if !item.journal.is_empty() {
            let key = format!("{}/{}", item.division.0, item.journal);
            if !present.contains(&key) {
                missing.insert(key);
            }
        }
        let payload = serde_json::from_str::<serde_json::Value>(&item.payload_json)
            .unwrap_or_else(|_| serde_json::Value::String(item.payload_json.clone()));
        let row = serde_json::json!({"id":item.id,"atMs":item.at.0,"division":item.division.0,
            "bout":item.bout,"attempt":item.attempt_seq,"journal":item.journal,"payload":payload});
        serde_json::to_writer(&mut writer, &row).map_err(err)?;
        writer.write_all(b"\n").map_err(err)?;
    }
    status.local_error |= !missing.is_empty();
    for path in &invalid {
        if let Some(mat) = path
            .strip_prefix("mat-")
            .and_then(|s| s.split_once('/'))
            .and_then(|(id, _)| id.parse::<u16>().ok())
        {
            status.ready.retain(|id| *id != mat);
            status.pending.retain(|id| *id != mat);
            if !status.failed.contains(&mat) {
                status.failed.push(mat);
            }
        } else {
            status.local_error = true;
        }
    }
    writer.start_file("manifest.json", opts).map_err(err)?;
    let manifest = serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"exportedAt":chrono::Utc::now().to_rfc3339(),
        "collection":status, "missingJournals":missing,"damagedJournals":invalid,"results":rows.len()});
    serde_json::to_writer_pretty(&mut writer, &manifest).map_err(err)?;
    writer.finish().map_err(err)?.sync_all().map_err(err)?;
    temp.persist_noclobber(destination).map_err(err)?;
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::{BoutState, Journal, Mode, UnixMillis};
    use champ_store::bout_journal::JournalWriter;
    const LOG: &str = "app-00112233445566778899001122334455.log";
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("head.champ");
        let mat = temp.path().join("mat.champ");
        let folder = logging::tournament_log_dir(&mat);
        fs::create_dir(&folder).unwrap();
        (temp, db, mat, folder.join(LOG))
    }

    #[test]
    fn lost_ack_resumes_from_disk_across_both_restarts_without_duplication() {
        let (_temp, db, mat, log) = setup();
        let mut data = vec![42u8; BLOCK * 7 + 83];
        data[BLOCK + 3] = 24;
        fs::write(&log, &data).unwrap();
        let mut upload = Upload::default();
        assert!(upload
            .sync(&mat, "first", |frame| {
                let lost = matches!(frame, Frame::Append { at: 0, .. });
                let (reply, _) = receive(&db, 2, frame)?;
                if lost {
                    Err("lost acknowledgement".into())
                } else {
                    Ok(reply)
                }
            })
            .is_err());
        assert_eq!(
            archive_files(&db).unwrap().values().next().unwrap().len,
            BLOCK as u64
        );
        let mut bytes = 0;
        Upload::default()
            .sync(&mat, "next", |frame| {
                if let Frame::Append { bytes: chunk, .. } = &frame {
                    bytes += chunk.len();
                }
                Ok(receive(&db, 2, frame)?.0)
            })
            .unwrap();
        assert_eq!(bytes, data.len() - BLOCK);
        upload
            .sync(&mat, "next", |frame| Ok(receive(&db, 2, frame)?.0))
            .unwrap();
        let files = archive_files(&db).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(
            fs::read(&files.values().next().unwrap().path).unwrap(),
            data
        );
        // Reconnecting to a restored host must refill even if the old host confirmed.
        let restored = db.with_file_name("recovered.champ");
        upload
            .sync(
                &mat,
                "restored",
                |frame| Ok(receive(&restored, 2, frame)?.0),
            )
            .unwrap();
        assert_eq!(
            archive_files(&restored)
                .unwrap()
                .values()
                .next()
                .unwrap()
                .len,
            data.len() as u64
        );
    }

    #[test]
    fn files_growing_during_sync_stay_pending_and_differences_never_overwrite() {
        let (_temp, db, mat, log) = setup();
        fs::write(&log, b"first").unwrap();
        let mut upload = Upload::default();
        let mut status = Progress::Ready;
        upload
            .sync(&mat, "A", |frame| {
                if matches!(frame, Frame::Append { .. }) {
                    OpenOptions::new()
                        .append(true)
                        .open(&log)
                        .unwrap()
                        .write_all(b"second")
                        .unwrap();
                }
                let (receipt, state) = receive(&db, 1, frame)?;
                status = state;
                Ok(receipt)
            })
            .unwrap();
        assert_eq!(status, Progress::Pending);
        upload
            .sync(&mat, "A", |frame| {
                let (receipt, state) = receive(&db, 1, frame)?;
                status = state;
                Ok(receipt)
            })
            .unwrap();
        assert_eq!(status, Progress::Ready);
        fs::write(&log, b"foreign data").unwrap();
        assert!(Upload::default()
            .sync(&mat, "A", |frame| Ok(receive(&db, 1, frame)?.0))
            .is_err());
        let files = archive_files(&db).unwrap();
        assert_eq!(
            fs::read(&files.values().next().unwrap().path).unwrap(),
            b"firstsecond"
        );
        let different_source = "b".repeat(32);
        assert_eq!(
            receive(&db, 1, Frame::Report(different_source, Progress::Ready))
                .unwrap()
                .1,
            Progress::Failed
        );
    }

    #[test]
    fn archive_limits_paths_and_displays_only_recent_confirmations() {
        let (_temp, db, _, _) = setup();
        for file in [
            "../bad.log",
            "head.mat",
            r"journals/1/bout-..\outside.jnl",
            "journals/2/bout-any/evil.jnl",
            "journals/3/../abc.jnl",
            "journals/0/evil.bat",
            "app-test.log",
        ] {
            assert!(receive(
                &db,
                2,
                Frame::Probe {
                    source: "a".repeat(32),
                    file: file.into()
                }
            )
            .is_err());
        }
        assert!(receive(
            &db,
            3,
            Frame::Probe {
                source: "../..".into(),
                file: LOG.into()
            }
        )
        .is_err());
        assert!(!logging::tournament_log_dir(&db).exists());
        let mut s = Collection::default();
        s.add(
            2,
            Some(&(Instant::now() - Duration::from_secs(30), Progress::Ready)),
        );
        s.add(3, None);
        assert_eq!(s.pending, [2, 3]);
        assert!(s.ready.is_empty());
    }

    #[test]
    fn full_zip_has_raw_and_readable_fights_across_replays_and_keeps_unrelated_files_out() {
        let (temp, db, mat, log) = setup();
        champ_store::Store::open(&db).unwrap();
        fs::write(&log, vec![b'a'; BLOCK * 5]).unwrap();
        fs::write(log.with_file_name("other.txt"), b"unrelated").unwrap();
        fs::write(mat.with_extension("mat"), b"credentials").unwrap();
        let dir = mat::journals_dir(&mat).join("123");
        fs::create_dir_all(&dir).unwrap();
        let mut journal = Journal::new();
        journal.record_snapshot(UnixMillis(1000), BoutState::blank(Mode::Tul));
        for n in 1..=2 {
            let mut writer =
                JournalWriter::create(&dir.join(format!("bout-00001-{n}.jnl"))).unwrap();
            writer.append(&journal.records()[0]).unwrap();
        }
        let mut upload = Upload::default();
        upload
            .sync(&mat, "run", |frame| Ok(receive(&db, 2, frame)?.0))
            .unwrap();
        let events = temp.path().join("events.json");
        fs::write(&events, b"[]").unwrap();
        let path = temp.path().join("archive.zip");
        let state = export(&db, &path, &events, Collection::default()).unwrap();
        assert!(!state.local_error);
        assert!(export(&db, &path, &events, Collection::default()).is_err());
        let mut z = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
        let names: Vec<_> = z
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        assert_eq!(names.len(), 8);
        let name = names.iter().find(|n| n.ends_with(LOG)).unwrap();
        assert_eq!(z.by_name(name).unwrap().size(), (BLOCK * 5) as u64);
        assert_eq!(names.iter().filter(|n| n.ends_with(".jnl")).count(), 2);
        for name in names.iter().filter(|n| n.ends_with(".jnl.jsonl")) {
            let text = io::read_to_string(z.by_name(name).unwrap()).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&text).unwrap(),
                serde_json::to_value(&journal.records()[0]).unwrap()
            );
        }
        let bad = dir.join("bout-00002-4.jnl");
        fs::write(bad, b"short").unwrap();
        upload
            .sync(&mat, "run", |frame| Ok(receive(&db, 2, frame)?.0))
            .unwrap();
        let broken = temp.path().join("broken.zip");
        let status = export(
            &db,
            &broken,
            &events,
            Collection {
                ready: vec![2],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(status.failed, [2]);
        assert!(status.ready.is_empty());
        assert!(!status.local_error);
        let mut z = zip::ZipArchive::new(File::open(broken).unwrap()).unwrap();
        let manifest = io::read_to_string(z.by_name("manifest.json").unwrap()).unwrap();
        assert!(manifest.contains("bout-00002-4.jnl"));
    }
}
