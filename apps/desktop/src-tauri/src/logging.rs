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

/// Appends `message` to `panic.log` in `dir`, synchronously, as one entry
/// `[UTC timestamp vVERSION] message`. The directory is created if missing.
/// The file is restarted when it grows past `PANIC_MAX_BYTES`.
pub fn append_panic(dir: &Path, message: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let entry = format!(
        "[{} v{}] {message}",
        format_utc(now),
        env!("CARGO_PKG_VERSION")
    );
    let path = dir.join(PANIC_FILE);
    let too_big = fs::metadata(&path)
        .map(|m| m.len() >= PANIC_MAX_BYTES)
        .unwrap_or(false);
    let mut f = if too_big {
        File::create(&path)?
    } else {
        OpenOptions::new().create(true).append(true).open(&path)?
    };
    f.write_all(entry.as_bytes())?;
    f.write_all(
        b"
",
    )?;
    f.sync_all()
}

/// Formats Unix seconds as `YYYY-MM-DDTHH:MM:SSZ` (UTC, proleptic Gregorian).
fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil-from-days (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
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

/// Deletes the oldest log files beyond `LOG_MAX_FILES`. A file that cannot be
/// deleted (for example one held open) is skipped and the next-oldest is
/// deleted instead; the first such error is returned after all attempts.
pub fn prune(dir: &Path) -> io::Result<()> {
    let files = log_files(dir)?;
    let mut excess = files.len().saturating_sub(LOG_MAX_FILES);
    let mut first_error = None;
    for (_, path) in files {
        if excess == 0 {
            break;
        }
        match fs::remove_file(&path) {
            Ok(()) => excess -= 1,
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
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
    // Best effort: one undeletable old file must not disable logging.
    let _ = prune(dir);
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

/// Reads `panic.log` and up to the last 512 KiB of numbered log files in `dir`.
pub fn read_diagnostics_snapshot(dir: &Path) -> String {
    const MAX_TAIL_BYTES: usize = 512 * 1024;
    let mut out = String::new();
    let panic_path = dir.join(PANIC_FILE);
    if let Ok(panic_text) = fs::read_to_string(&panic_path) {
        if !panic_text.trim().is_empty() {
            out.push_str("=== panic.log ===\n");
            out.push_str(&panic_text);
            if !panic_text.ends_with('\n') {
                out.push('\n');
            }
            out.push('\n');
        }
    }
    if let Ok(mut files) = log_files(dir) {
        let mut chunks: Vec<String> = Vec::new();
        let mut remaining = MAX_TAIL_BYTES;
        while let Some((_, path)) = files.pop() {
            if remaining == 0 {
                break;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let take = bytes.len().min(remaining);
            let slice = &bytes[bytes.len() - take..];
            // A truncated URL can otherwise leave digits without the pin= prefix.
            let slice = if take < bytes.len() {
                slice
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(&[][..], |n| &slice[n + 1..])
            } else {
                slice
            };
            let text = String::from_utf8_lossy(slice);
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("champtkd.log");
            chunks.push(format!("=== {name} ===\n{text}\n"));
            remaining = remaining.saturating_sub(take);
        }
        for chunk in chunks.into_iter().rev() {
            out.push_str(&chunk);
        }
    }
    redact_phone_pins(&out)
}

// Older versions logged the complete pairing URL. Scrub previous files too.
fn redact_phone_pins(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("pin=") {
        result.push_str(before);
        result.push_str("pin=[redacted]");
        rest = after.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn diagnostics_remove_pairing_pins_from_legacy_and_panic_logs() {
        let dir = tempfile::tempdir().unwrap();
        append_panic(dir.path(), "http://localhost/?pin=0012").unwrap();
        fs::write(
            dir.path().join("champtkd.000000.log"),
            "?pin=9876&mat=2\n?pin=4321",
        )
        .unwrap();
        let log = read_diagnostics_snapshot(dir.path());
        assert_eq!(log.matches("[redacted]").count(), 3);
        assert!(log.contains("&mat=2"));
        assert!(
            !log.contains("pin=0012") && !log.contains("pin=9876") && !log.contains("pin=4321")
        );
    }

    #[test]
    fn append_panic_appends_to_file() {
        let d = tempfile::tempdir().unwrap();
        append_panic(d.path(), "first").unwrap();
        append_panic(d.path(), "second").unwrap();
        let text = std::fs::read_to_string(d.path().join("panic.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("first"));
        assert!(lines[1].ends_with("second"));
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
        assert_eq!(text.lines().count(), 1);
        assert!(text.trim_end().ends_with("fresh"));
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
    fn prune_continues_past_an_undeletable_file() {
        let d = tempfile::tempdir().unwrap();
        // A non-empty directory with a log name cannot be removed by remove_file.
        let stuck = d.path().join("champtkd.000.log");
        std::fs::create_dir(&stuck).unwrap();
        std::fs::write(stuck.join("keep"), b"x").unwrap();
        for i in 1..13 {
            std::fs::write(d.path().join(format!("champtkd.{i:03}.log")), b"x").unwrap();
        }
        assert!(prune(d.path()).is_err());
        assert_eq!(log_files(d.path()).unwrap().len(), LOG_MAX_FILES);
        assert!(stuck.exists());
        assert!(!d.path().join("champtkd.001.log").exists());
        assert!(!d.path().join("champtkd.003.log").exists());
    }
    #[cfg(windows)]
    #[test]
    fn prune_and_init_survive_a_file_held_open() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        for i in 0..14 {
            std::fs::write(d.path().join(format!("champtkd.{i:06}.log")), b"x").unwrap();
        }
        // share_mode(0) forbids deleting the file while the handle is open.
        let _held = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(d.path().join("champtkd.000000.log"))
            .unwrap();
        assert!(prune(d.path()).is_err());
        assert_eq!(log_files(d.path()).unwrap().len(), LOG_MAX_FILES);
        assert!(init(d.path()).is_ok());
        assert!(d.path().join("champtkd.000000.log").exists());
    }
    #[test]
    fn many_rotations_keep_the_file_count_bounded() {
        let d = tempfile::tempdir().unwrap();
        let mut w = SizeRotatingWriter::new(d.path(), 50).unwrap();
        for _ in 0..200 {
            w.write_all(&[b'a'; 40]).unwrap();
            assert!(log_files(d.path()).unwrap().len() <= LOG_MAX_FILES);
        }
        assert_eq!(log_files(d.path()).unwrap().len(), LOG_MAX_FILES);
    }
    #[test]
    fn append_panic_creates_missing_dir_and_stamps_entry() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("not").join("yet");
        append_panic(&dir, "boom").unwrap();
        let text = std::fs::read_to_string(dir.join("panic.log")).unwrap();
        let line = text.lines().next().unwrap();
        assert!(line.starts_with('['), "{line}");
        assert!(
            line.contains(concat!(" v", env!("CARGO_PKG_VERSION"), "] boom")),
            "{line}"
        );
    }
    #[test]
    fn format_utc_known_values() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(format_utc(1_767_225_599), "2025-12-31T23:59:59Z");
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
