//! File logging with size-capped files and a bounded file count.
//!
//! `tracing-appender` rotates by time only, so this module provides a small
//! size-rotating writer. It is used synchronously (no background worker):
//! every record reaches the file before the logging call returns, so a crash
//! or kill loses nothing.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const LOG_MAX_FILES: usize = 10;
pub const LOG_MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;

const PREFIX: &str = "champtkd";
const SUFFIX: &str = "log";

/// Keep alive for the whole process lifetime. Writes are synchronous, so
/// dropping it loses nothing; it is kept so callers need not change.
pub struct LogGuard {
    _private: (),
}

const PANIC_FILE: &str = "panic.log";
const PANIC_MAX_BYTES: u64 = 256 * 1024;

/// Appends `message` to `panic.log` in `dir`, synchronously. The file is
/// restarted when it grows past `PANIC_MAX_BYTES`.
pub fn append_panic(dir: &Path, message: &str) -> io::Result<()> {
    let path = dir.join(PANIC_FILE);
    let too_big = fs::metadata(&path)
        .map(|m| m.len() >= PANIC_MAX_BYTES)
        .unwrap_or(false);
    let mut f = if too_big {
        File::create(&path)?
    } else {
        OpenOptions::new().create(true).append(true).open(&path)?
    };
    f.write_all(message.as_bytes())?;
    f.write_all(
        b"
",
    )?;
    f.sync_all()
}

/// Parses `champtkd.<index>.log` into its numeric index.
fn log_index(name: &str) -> Option<u64> {
    let rest = name.strip_prefix(PREFIX)?.strip_prefix('.')?;
    let num = rest.strip_suffix(SUFFIX)?.strip_suffix('.')?;
    num.parse().ok()
}

/// Log files in `dir`, oldest (lowest index) first.
fn log_files(dir: &Path) -> io::Result<Vec<(u64, PathBuf)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Some(idx) = entry.file_name().to_str().and_then(log_index) {
            files.push((idx, entry.path()));
        }
    }
    files.sort();
    Ok(files)
}

/// Deletes the oldest log files beyond `LOG_MAX_FILES`.
pub fn prune(dir: &Path) -> io::Result<()> {
    let files = log_files(dir)?;
    let excess = files.len().saturating_sub(LOG_MAX_FILES);
    for (_, path) in files.into_iter().take(excess) {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Writer that starts a new numbered file once the current one reaches `max_bytes`.
struct SizeRotatingWriter {
    dir: PathBuf,
    max_bytes: u64,
    index: u64,
    written: u64,
    file: File,
}

impl SizeRotatingWriter {
    fn new(dir: &Path, max_bytes: u64) -> io::Result<Self> {
        let (index, file, written) = match log_files(dir)?.pop() {
            Some((idx, path)) => {
                let len = fs::metadata(&path)?.len();
                if len < max_bytes {
                    (idx, OpenOptions::new().append(true).open(path)?, len)
                } else {
                    (idx + 1, Self::create(dir, idx + 1)?, 0)
                }
            }
            None => (0, Self::create(dir, 0)?, 0),
        };
        Ok(Self {
            dir: dir.to_path_buf(),
            max_bytes,
            index,
            written,
            file,
        })
    }

    fn create(dir: &Path, index: u64) -> io::Result<File> {
        let name = format!("{PREFIX}.{index:06}.{SUFFIX}");
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(name))
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        self.index += 1;
        self.file = Self::create(&self.dir, self.index)?;
        self.written = 0;
        // Pruning is best effort; logging must not fail because of it.
        let _ = prune(&self.dir);
        Ok(())
    }
}

impl Write for SizeRotatingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written >= self.max_bytes {
            self.rotate()?;
        }
        let n = self.file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Starts logging into `dir` (created if missing) and prunes old files.
pub fn init(dir: &Path) -> io::Result<LogGuard> {
    fs::create_dir_all(dir)?;
    prune(dir)?;
    let writer = SizeRotatingWriter::new(dir, LOG_MAX_FILE_BYTES)?;
    // A new file may have been created; keep the count within bounds.
    let _ = prune(dir);
    // Ignore an already-installed global subscriber (e.g. a second init in tests).
    let _ = tracing_subscriber::fmt()
        .with_writer(std::sync::Mutex::new(writer))
        .with_ansi(false)
        .try_init();
    Ok(LogGuard { _private: () })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn append_panic_appends_to_file() {
        let d = tempfile::tempdir().unwrap();
        append_panic(d.path(), "first").unwrap();
        append_panic(d.path(), "second").unwrap();
        let text = std::fs::read_to_string(d.path().join("panic.log")).unwrap();
        assert_eq!(
            text,
            "first
second
"
        );
    }
    #[test]
    fn append_panic_restarts_oversized_file() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("panic.log"),
            vec![b'x'; PANIC_MAX_BYTES as usize],
        )
        .unwrap();
        append_panic(d.path(), "fresh").unwrap();
        let text = std::fs::read_to_string(d.path().join("panic.log")).unwrap();
        assert_eq!(
            text,
            "fresh
"
        );
    }
    #[test]
    fn written_line_is_on_disk_without_dropping_writer() {
        let d = tempfile::tempdir().unwrap();
        let mut w = SizeRotatingWriter::new(d.path(), 1024).unwrap();
        w.write_all(
            b"hello
",
        )
        .unwrap();
        let text = std::fs::read_to_string(d.path().join("champtkd.000000.log")).unwrap();
        assert_eq!(
            text,
            "hello
"
        );
        drop(w);
    }
    #[test]
    fn prune_keeps_at_most_max_files() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..25 {
            std::fs::write(d.path().join(format!("champtkd.{i:03}.log")), b"x").unwrap();
        }
        prune(d.path()).unwrap();
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), LOG_MAX_FILES);
    }
    #[test]
    fn prune_deletes_oldest_and_ignores_other_files() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..12 {
            std::fs::write(d.path().join(format!("champtkd.{i:03}.log")), b"x").unwrap();
        }
        std::fs::write(d.path().join("settings.json"), b"{}").unwrap();
        prune(d.path()).unwrap();
        assert!(!d.path().join("champtkd.001.log").exists());
        assert!(d.path().join("champtkd.002.log").exists());
        assert!(d.path().join("settings.json").exists());
    }
    #[test]
    fn init_works_in_cyrillic_path() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("Журналы турнира");
        let _guard = init(&p).unwrap();
        let has_log = std::fs::read_dir(&p)
            .unwrap()
            .any(|e| e.unwrap().path().extension().is_some_and(|x| x == "log"));
        assert!(has_log);
    }
    #[test]
    fn writing_past_cap_rolls_to_new_file() {
        let d = tempfile::tempdir().unwrap();
        let mut w = SizeRotatingWriter::new(d.path(), 100).unwrap();
        for _ in 0..5 {
            w.write_all(&[b'a'; 60]).unwrap();
        }
        w.flush().unwrap();
        let files = log_files(d.path()).unwrap();
        assert!(files.len() >= 2);
        for (_, p) in files {
            // A single write may overshoot the cap, but never by more than one record.
            assert!(std::fs::metadata(p).unwrap().len() <= 100 + 60);
        }
    }
    #[test]
    fn reopening_continues_small_file_and_rolls_full_one() {
        let d = tempfile::tempdir().unwrap();
        {
            let mut w = SizeRotatingWriter::new(d.path(), 100).unwrap();
            w.write_all(&[b'a'; 10]).unwrap();
        }
        {
            let mut w = SizeRotatingWriter::new(d.path(), 100).unwrap();
            w.write_all(&[b'a'; 100]).unwrap();
        }
        assert_eq!(log_files(d.path()).unwrap().len(), 1);
        let _w = SizeRotatingWriter::new(d.path(), 100).unwrap();
        assert_eq!(log_files(d.path()).unwrap().len(), 2);
    }
}
