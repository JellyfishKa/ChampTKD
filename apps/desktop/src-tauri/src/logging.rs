//! Synchronous diagnostics. The profile log rotates, while each open
//! tournament gets a separate, unbounded file for this opening.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use tracing_subscriber::fmt::MakeWriter;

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
const INCOMPLETE: &str = "app-incomplete";

static TOURNAMENTS: LazyLock<Arc<Mutex<TournamentLogs>>> = LazyLock::new(Arc::default);

pub(crate) fn tournament_log_dir(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".logs");
    name.into()
}

pub(crate) fn set_mat_log(path: &Path) {
    TOURNAMENTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .set_owner(LogScope::Mat, Some(path));
}

pub(crate) fn set_secretary_log(path: Option<&Path>) {
    TOURNAMENTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .set_owner(LogScope::Secretary, path);
}

/// A recovered writer can append new records, but cannot restore a missed one.
pub(crate) fn tournament_log_failed(path: &Path) -> bool {
    TOURNAMENTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .failed(path)
}

#[derive(Clone, Copy)]
enum LogScope {
    Mat,
    Secretary,
    Shared,
}

#[derive(Default)]
struct TournamentLogs {
    files: BTreeMap<PathBuf, TournamentLog>,
    mat: Option<PathBuf>,
    secretary: Option<PathBuf>,
}

impl TournamentLogs {
    /// Only actual openings change ownership. Keep an existing writer when both roles
    /// point at one DB, or when just one of the two changes tournaments.
    fn set_owner(&mut self, role: LogScope, path: Option<&Path>) {
        let owner = match role {
            LogScope::Mat => &mut self.mat,
            LogScope::Secretary => &mut self.secretary,
            LogScope::Shared => return,
        };
        *owner = path.map(crate::mat_monitor::canonical_path);
        if let (Some(key), Some(path)) = (owner, path) {
            self.files
                .entry(key.clone())
                .or_insert_with(|| TournamentLog::open(path));
        }
        self.files.retain(|key, _| {
            self.mat.as_ref() == Some(key) || self.secretary.as_ref() == Some(key)
        });
    }

    #[cfg(test)]
    fn select(&mut self, paths: &[PathBuf]) {
        let mut next = BTreeMap::new();
        for path in paths {
            let key = crate::mat_monitor::canonical_path(path);
            next.entry(key.clone()).or_insert_with(|| {
                self.files
                    .remove(&key)
                    .unwrap_or_else(|| TournamentLog::open(path))
            });
        }
        self.files = next;
    }

    fn failed(&self, path: &Path) -> bool {
        self.files
            .get(&crate::mat_monitor::canonical_path(path))
            .is_some_and(|log| log.failed)
            || tournament_log_dir(path)
                .join(INCOMPLETE)
                .try_exists()
                .unwrap_or(true)
    }

    fn write_record(&mut self, entry: &[u8], panic: bool) {
        self.write_scoped(entry, panic, LogScope::Shared);
    }

    fn write_scoped(&mut self, entry: &[u8], panic: bool, scope: LogScope) {
        for (key, log) in &mut self.files {
            match scope {
                LogScope::Mat if self.mat.as_ref() != Some(key) => continue,
                LogScope::Secretary if self.secretary.as_ref() != Some(key) => continue,
                _ => {}
            }
            log.ensure_open();
            if let Some(file) = &mut log.file {
                // Plain File, no queue or user-space buffering. Continue with
                // the other copies even if one drive is full.
                if file.write_all(entry).is_err() || (panic && file.sync_all().is_err()) {
                    log.mark_failed();
                }
            }
        }
    }
}

struct TournamentLog {
    dir: PathBuf,
    file: Option<File>,
    failed: bool,
    marker_written: bool,
}

impl TournamentLog {
    fn open(path: &Path) -> Self {
        let mut log = Self {
            dir: tournament_log_dir(path),
            file: None,
            failed: false,
            marker_written: false,
        };
        log.ensure_open();
        log
    }

    fn create(&self) -> io::Result<File> {
        crate::competition_logs::ensure_dir(&self.dir).map_err(io::Error::other)?;
        let mut id = [0; 16];
        getrandom::fill(&mut id).map_err(|e| io::Error::other(e.to_string()))?;
        let name = format!("app-{:032x}.log", u128::from_le_bytes(id));
        File::create_new(self.dir.join(name))
    }

    fn ensure_open(&mut self) {
        if self.file.is_none() {
            self.file = self.create().ok();
            self.failed |= self.file.is_none();
        }
        // A full or offline drive may have prevented writing the marker too.
        if self.failed && !self.marker_written {
            self.mark_failed();
        }
    }

    fn mark_failed(&mut self) {
        self.failed = true;
        if !self.marker_written && crate::competition_logs::ensure_dir(&self.dir).is_ok() {
            // Never truncate an existing sidecar, even if it is a link.
            self.marker_written = match File::create_new(self.dir.join(INCOMPLETE)) {
                Ok(_) => true,
                Err(e) => e.kind() == io::ErrorKind::AlreadyExists,
            };
        }
    }
}

/// Appends `message` to `panic.log` in `dir`, synchronously, as one entry
/// `[UTC timestamp vVERSION] message`. The directory is created if missing.
/// The file is restarted when it grows past `PANIC_MAX_BYTES`.
pub fn append_panic(dir: &Path, message: &str) -> io::Result<()> {
    append_panic_to(dir, message, &TOURNAMENTS)
}

fn append_panic_to(
    dir: &Path,
    message: &str,
    tournaments: &Mutex<TournamentLogs>,
) -> io::Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let entry = format!(
        "[{} v{}] {}\n",
        format_utc(now),
        env!("CARGO_PKG_VERSION"),
        redact_credentials(message)
    );
    tournaments
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .write_record(entry.as_bytes(), true);
    fs::create_dir_all(dir)?;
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

struct TraceLogs {
    profile: Mutex<Option<SizeRotatingWriter>>,
    tournaments: Arc<Mutex<TournamentLogs>>,
}

struct TraceRecord<'a> {
    profile: MutexGuard<'a, Option<SizeRotatingWriter>>,
    tournaments: Option<&'a Mutex<TournamentLogs>>,
    scope: LogScope,
}

impl<'a> MakeWriter<'a> for TraceLogs {
    type Writer = TraceRecord<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        TraceRecord {
            profile: self.profile.lock().unwrap_or_else(PoisonError::into_inner),
            tournaments: Some(&self.tournaments),
            scope: LogScope::Shared,
        }
    }

    fn make_writer_for(&'a self, meta: &tracing::Metadata<'_>) -> Self::Writer {
        let mut writer = self.make_writer();
        // Panics were already synced by the hook. Log-transfer bookkeeping
        // belongs only in the profile: never feed it back into the upload.
        let target = meta.target();
        let module = target.split("::").nth(1);
        match target.split("::").next() {
            Some("champtkd_panic" | "champtkd_sync") => writer.tournaments = None,
            Some("champ_rachok" | "champ_phone" | "champ_mat" | "champtkd_mat") => {
                writer.scope = LogScope::Mat
            }
            Some("champtkd_secretary") => writer.scope = LogScope::Secretary,
            Some("champtkd" | "champtkd_desktop") => match module {
                Some("mat" | "equipment" | "phone_remotes" | "board_window" | "vk_power") => {
                    writer.scope = LogScope::Mat
                }
                Some("secretary" | "secretary_journals" | "category_assignment") => {
                    writer.scope = LogScope::Secretary
                }
                _ => {}
            },
            _ => {}
        }
        writer
    }
}

impl Write for TraceRecord<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // tracing-subscriber formats the complete event before calling write_all.
        // Scrub before the first byte reaches any file, even across a rotation.
        let record = redact_credentials(&String::from_utf8_lossy(buf));
        if let Some(logs) = self.tournaments {
            logs.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .write_scoped(record.as_bytes(), false, self.scope);
        }
        if let Some(profile) = &mut *self.profile {
            profile.write_all(record.as_bytes())?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.profile.as_mut().map_or(Ok(()), Write::flush)
    }
}

fn open_profile(dir: &Path) -> io::Result<SizeRotatingWriter> {
    fs::create_dir_all(dir)?;
    // Best effort: one undeletable old file must not disable logging.
    let _ = prune(dir);
    let writer = SizeRotatingWriter::new(dir, LOG_MAX_FILE_BYTES)?;
    // A new file may have been created; keep the count within bounds.
    let _ = prune(dir);
    Ok(writer)
}

/// Keep tournament logging available even when the profile directory is inaccessible.
pub fn init(dir: &Path) -> io::Result<LogGuard> {
    let (profile, failure) = match open_profile(dir) {
        Ok(writer) => (Some(writer), None),
        Err(e) => (None, Some(e)),
    };
    // Ignore an already-installed global subscriber (e.g. a second init in tests).
    let _ = tracing_subscriber::fmt()
        .with_writer(TraceLogs {
            profile: Mutex::new(profile),
            tournaments: Arc::clone(&TOURNAMENTS),
        })
        .with_ansi(false)
        .try_init();
    failure.map_or(Ok(LogGuard { _private: () }), Err)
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
    redact_credentials(&out)
}

// Covers legacy pairing URLs, tracing fields, JSON/debug dumps and bearer
// headers. Recognize actual phone and LAN session tokens even without a key.
fn redact_credentials(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    while let Some(start) = rest.find(word) {
        result.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let key = &rest[..end];
        rest = &rest[end..];
        if key.len() == 48 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
            result.push_str("[redacted]");
            continue;
        }
        result.push_str(key);
        let key = key.to_ascii_lowercase();
        let sensitive = key.ends_with("token")
            || key.ends_with("pin")
            || key.ends_with("secret")
            || matches!(
                key.as_str(),
                "password"
                    | "passphrase"
                    | "api_key"
                    | "apikey"
                    | "x-api-key"
                    | "authorization"
                    | "bearer"
                    | "code"
                    | "lan_code"
                    | "lancode"
                    | "pairing_code"
                    | "pairingcode"
                    | "join_code"
                    | "joincode"
            );
        if !sensitive {
            continue;
        }
        let tail = rest.trim_start_matches(['"', '\'', '\\', ' ', '\t']);
        let value = match tail.strip_prefix(['=', ':']) {
            Some(value) => value.trim_start_matches([' ', '\t']),
            None if rest.starts_with([' ', '\t'])
                && (key == "bearer" || tail.starts_with(|c: char| c.is_ascii_digit())) =>
            {
                tail
            }
            None => continue,
        };
        let value = value.strip_prefix("Some(").unwrap_or(value);
        let escaped = value.starts_with("\\\"");
        let value = if escaped { &value[1..] } else { value };
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''));
        let value = value.strip_prefix(['"', '\'']).unwrap_or(value);
        if key == "code" && !matches!(value.bytes().take_while(u8::is_ascii_digit).count(), 4 | 6) {
            continue; // Preserve HTTP status codes.
        }
        let value = if key == "authorization" {
            value
                .split_once(' ')
                .filter(|(scheme, _)| {
                    scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("basic")
                })
                .map_or(value, |(_, token)| token.trim_start_matches(' '))
        } else {
            value
        };
        let end = match quote {
            Some(q) => {
                // JSON inside a debug string escapes its delimiters too.
                let mut slashes = 0;
                value.char_indices().find_map(|(i, c)| {
                    if c == q && slashes % 2 == usize::from(escaped) {
                        return Some(i - usize::from(escaped));
                    }
                    slashes = if c == '\\' { slashes + 1 } else { 0 };
                    None
                })
            }
            None => value.find(|c: char| {
                c.is_whitespace()
                    || matches!(c, '&' | '#' | ',' | ';' | '"' | '\'' | ')' | '}' | '\\')
            }),
        }
        .unwrap_or(value.len());
        if end == 0 {
            continue;
        }
        result.push_str(&rest[..rest.len() - value.len()]);
        result.push_str("[redacted]");
        rest = &value[end..];
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn app_files(db: &Path) -> Vec<PathBuf> {
        fs::read_dir(tournament_log_dir(db))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "log"))
            .collect()
    }

    #[test]
    fn panel_and_phone_records_stay_on_the_active_mat_when_secretary_opens_another_db() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("active-mat.champ");
        let b = d.path().join("different-secretary.champ");
        let c = d.path().join("next-mat.champ");
        fs::write(&a, "").unwrap();
        let logs = Arc::new(Mutex::new(TournamentLogs::default()));
        let select = |scope, path: Option<&Path>| logs.lock().unwrap().set_owner(scope, path);
        let subscriber = tracing_subscriber::fmt()
            .with_writer(TraceLogs {
                profile: Mutex::new(Some(open_profile(d.path()).unwrap())),
                tournaments: Arc::clone(&logs),
            })
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            select(LogScope::Mat, Some(a.as_path()));
            select(
                LogScope::Secretary,
                Some(a.canonicalize().unwrap().as_path()),
            );
            tracing::info!(target: "champ_rachok::device", "before split");
            select(LogScope::Secretary, Some(b.as_path()));
            tracing::warn!(target: "champ_rachok::tx", "B1 refused");
            tracing::info!(target: "champ_phone::server", token="secret-value", "phone request");
            tracing::info!(target: "champ_mat::session", "judge changed");
            tracing::info!(target: "champtkd_desktop::phone_remotes", "phone server started");
            tracing::info!(target: "champtkd_secretary", "host event");
            select(LogScope::Mat, Some(c.as_path()));
            tracing::info!(target: "champ_rachok::link", "next mat panel");
            tracing::info!(target: "champtkd_desktop::secretary", "secretary still logging");
            select(LogScope::Mat, None);
            tracing::warn!(target: "champ_phone::server", "no active mat");
        });
        let read = |path: &Path| {
            let files = app_files(path);
            assert_eq!(files.len(), 1);
            fs::read_to_string(&files[0]).unwrap()
        };
        let (mat, host, next) = (read(&a), read(&b), read(&c));
        for event in [
            "before split",
            "B1 refused",
            "phone request",
            "judge changed",
            "phone server started",
        ] {
            assert_eq!(mat.matches(event).count(), 1, "{event}");
            assert!(!host.contains(event) && !next.contains(event));
        }
        for event in ["host event", "secretary still logging"] {
            assert!(host.contains(event) && !mat.contains(event) && !next.contains(event));
        }
        assert!(next.contains("next mat panel"));
        assert!(!mat.contains("next mat panel") && !host.contains("next mat panel"));
        assert!(!mat.contains("secret-value") && !host.contains("no active mat"));
        let profile = fs::read_to_string(d.path().join("champtkd.000000.log")).unwrap();
        assert!(profile.contains("no active mat") && !profile.contains("secret-value"));
    }

    #[test]
    fn tournament_logs_follow_open_paths_without_copying_old_events() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("Кубок.1.champ");
        let b = d.path().join("second.champ");
        fs::write(&a, "").unwrap();
        let alias = a.canonicalize().unwrap();
        assert_eq!(tournament_log_dir(&a), d.path().join("Кубок.1.champ.logs"));
        let logs = Arc::new(Mutex::new(TournamentLogs::default()));
        let select = |paths: &[PathBuf]| logs.lock().unwrap().select(paths);
        let subscriber = tracing_subscriber::fmt()
            .with_writer(TraceLogs {
                profile: Mutex::new(Some(open_profile(d.path()).unwrap())),
                tournaments: Arc::clone(&logs),
            })
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("before opening");
            select(&[a.clone(), alias.clone()]);
            let first = app_files(&a).pop().unwrap();
            let name = first.file_stem().unwrap().to_str().unwrap();
            let id = name.strip_prefix("app-").unwrap();
            assert_eq!(id.len(), 32);
            assert!(id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
            tracing::info!(token = "private-token", "first event ?pin=0012&mat=2");
            let live = fs::read_to_string(&first).unwrap();
            assert!(live.contains("first event ?pin=[redacted]&mat=2"));
            assert!(!live.contains("before opening") && !live.contains("private-token"));
            select(&[alias, b.clone(), a.clone()]);
            tracing::warn!("both active");
            tracing::info!(target: "champtkd_sync", "transport chatter");
            let panic = "panic: internal error viewerPin=9921";
            append_panic_to(d.path(), panic, &logs).unwrap();
            tracing::error!(target: "champtkd_panic", "{panic}");
            select(std::slice::from_ref(&b));
            tracing::info!("second only");
            select(&[]);
            tracing::info!("after closing");
            assert_eq!(app_files(&a), std::slice::from_ref(&first));
            let a_text = fs::read_to_string(&first).unwrap();
            let b_text = fs::read_to_string(app_files(&b).pop().unwrap()).unwrap();
            assert!(!a_text.contains("second only"));
            assert!(!b_text.contains("first event") && b_text.contains("second only"));
            for text in [&a_text, &b_text] {
                assert_eq!(text.matches("both active").count(), 1);
                assert_eq!(text.matches("panic: internal error").count(), 1);
                assert!(!text.contains("transport chatter"));
                assert!(!text.contains("9921") && !text.contains("after closing"));
            }
            select(std::slice::from_ref(&a));
            tracing::info!("reopened");
            select(&[]);
            assert_eq!(app_files(&a).len(), 2);
            assert_eq!(fs::read_to_string(first).unwrap(), a_text);
            let profile = fs::read_to_string(d.path().join("champtkd.000000.log")).unwrap();
            assert_eq!(profile.matches("panic: internal error").count(), 1);
            assert!(profile.contains("transport chatter"));
            assert!(!profile.contains("private-token") && !profile.contains("9921"));
        });
    }

    #[test]
    fn tournament_keeps_first_and_last_records_beyond_the_entire_profile_budget() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("cup.champ");
        let mut logs = TournamentLogs::default();
        logs.select(std::slice::from_ref(&db));
        logs.write_record(b"start\n", false);
        let chunk = vec![b'x'; 64 * 1024];
        let budget = LOG_MAX_FILES as u64 * LOG_MAX_FILE_BYTES;
        for _ in 0..budget / chunk.len() as u64 {
            logs.write_record(&chunk, false);
        }
        logs.write_record(b"\nend\n", false);
        assert!(!logs.failed(&db));
        let files = app_files(&db);
        assert_eq!(files.len(), 1);
        use std::io::{Read, Seek, SeekFrom};
        let mut file = File::open(&files[0]).unwrap();
        assert_eq!(file.metadata().unwrap().len(), budget + 11);
        let mut start = [0; 6];
        file.read_exact(&mut start).unwrap();
        assert_eq!(&start, b"start\n");
        file.seek(SeekFrom::End(-5)).unwrap();
        let mut end = [0; 5];
        file.read_exact(&mut end).unwrap();
        assert_eq!(&end, b"\nend\n");
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn linked_log_directory_cannot_redirect_records_or_markers() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("cup.champ");
        let outside = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), tournament_log_dir(&db)).unwrap();
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_dir(outside.path(), tournament_log_dir(&db)) {
            if e.raw_os_error() == Some(1314) {
                return; // Windows without developer mode or symlink privileges.
            }
            panic!("{e}");
        }
        let mut logs = TournamentLogs::default();
        logs.select(std::slice::from_ref(&db));
        logs.write_record(b"event\n", false);
        assert!(logs.failed(&db));
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    #[test]
    fn failed_open_and_failed_write_are_sticky_without_disabling_other_logs() {
        let d = tempfile::tempdir().unwrap();
        let broken = d.path().join("broken.champ");
        let good = d.path().join("ok.champ");
        let dir = tournament_log_dir(&broken);
        fs::write(&dir, "occupied").unwrap();
        let mut logs = TournamentLogs::default();
        logs.select(&[broken.clone(), good.clone()]);
        logs.write_record(b"first\n", false);
        assert!(logs.failed(&broken));
        assert!(!logs.failed(&good));
        fs::remove_file(&dir).unwrap();
        logs.write_record(b"second\n", false);
        assert_eq!(
            fs::read_to_string(&app_files(&broken)[0]).unwrap(),
            "second\n"
        );
        assert_eq!(
            fs::read_to_string(&app_files(&good)[0]).unwrap(),
            "first\nsecond\n"
        );
        // A read-only file handle makes the next write fail on any platform.
        let file = File::open(&app_files(&good)[0]).unwrap();
        logs.files
            .get_mut(&crate::mat_monitor::canonical_path(&good))
            .unwrap()
            .file = Some(file);
        logs.write_record(b"third\n", false);
        assert!(logs.failed(&good));
        drop(logs);
        let restarted = TournamentLogs::default();
        assert!(restarted.failed(&broken) && restarted.failed(&good));
    }

    #[test]
    fn redact_url_json_fields_and_authorization_while_preserving_status_and_scores() {
        let token = "b3".repeat(24);
        let text = format!(
            "PIN 0012 ?viewer_pin=1111&mat=3 \"existingToken\": \"aabb\" \
             code=456789 code=409 authorization: Bearer abc.xyz \
             token: Some(\"hidden\") password=\"two words\" secret=123x \
             {token} mat=1 score=40"
        );
        let clean = redact_credentials(&text);
        for sensitive in [
            "0012",
            "1111",
            "aabb",
            "456789",
            "abc.xyz",
            "hidden",
            "two words",
            "123x",
            &token,
        ] {
            assert!(!clean.contains(sensitive), "{clean}");
        }
        assert!(clean.contains("code=409") && clean.contains("&mat=3"));
        assert!(clean.ends_with("mat=1 score=40"));
        assert_eq!(redact_credentials(&clean), clean);
        assert_eq!(
            redact_credentials(r#"{"token":"with \"quotes\" here","mat":2}"#),
            r#"{"token":"[redacted]","mat":2}"#
        );
        assert_eq!(
            redact_credentials(r#"{\"password\":\"two words\",\"mat\":2}"#),
            r#"{\"password\":\"[redacted]\",\"mat\":2}"#
        );
    }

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
