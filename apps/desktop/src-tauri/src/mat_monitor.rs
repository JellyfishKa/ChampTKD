//! A read-only LAN projection. Only this process holds names and clubs in RAM.
//! The journal is independent of the bracket, pairing, credentials and result outbox.
use champ_bout::{DeviceKind, Side, Votes};
use champ_mat::{
    views::{BoardSide, BoutPhase, RoundLine},
    Banner, BoardView, LinkLine, OperatorView,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_EVENTS: usize = 2000;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const DISPLAY_EVENTS: usize = 200;
const TIMEOUT: Duration = Duration::from_secs(8);
const INITIAL_RETRY_BACKOFF: Duration = Duration::from_secs(1);
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(30);

pub(crate) fn canonical_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        let dir = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if let Ok(canonical_dir) = dir.canonicalize() {
            return canonical_dir.join(name);
        }
    }
    path.to_path_buf()
}

fn is_transient_io_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied
            | std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
    )
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Problem {
    JournalFailed,
    DeviceRestarted,
    LinkLost,
    Resumed,
    JournalDamaged,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Link {
    Connected,
    Searching,
    DriverMissing,
    PortOpenSilent,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Screen {
    Waiting,
    Sparring,
    Tul,
    Traditional,
    TeamSparring,
    Leaders,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Live {
    division: Option<i64>,
    category: Option<String>,
    number: Option<u32>,
    on_board: bool,
    phase: Option<BoutPhase>,
    screen: Option<Screen>,
    time: Option<String>,
    round: Option<RoundLine>,
    tul_name: Option<String>,
    red: Option<BoardSide>,
    blue: Option<BoardSide>,
    votes: Option<Votes>,
    winner: Option<Side>,
    device: DeviceKind,
    link: Option<Link>,
    problem: Option<Problem>,
    results_behind: u32,
    sync_failed: bool,
}

impl Live {
    pub(crate) fn capture(view: &OperatorView, sync_failed: bool) -> Self {
        let bout = view.bout.as_ref();
        let selected = view.selected_division.as_ref();
        let mut live = Self {
            division: bout
                .map(|b| b.division.0)
                .or_else(|| selected.map(|d| d.id.0)),
            category: selected.map(|d| d.label.clone()),
            number: bout.map(|b| b.number),
            on_board: bout.is_some_and(|b| b.on_board),
            phase: bout.map(|b| b.phase),
            screen: selected.and_then(|d| d.scored.as_ref().map(|_| Screen::Leaders)),
            time: None,
            round: None,
            tul_name: None,
            red: None,
            blue: None,
            votes: None,
            winner: None,
            device: view.device.kind,
            link: view.device.link.as_ref().map(|l| match l {
                LinkLine::Connected { .. } => Link::Connected,
                LinkLine::Searching => Link::Searching,
                LinkLine::DriverMissing => Link::DriverMissing,
                LinkLine::PortOpenSilent { .. } => Link::PortOpenSilent,
            }),
            problem: view.banner.as_ref().map(|b| match b {
                Banner::JournalFailed => Problem::JournalFailed,
                Banner::DeviceRestarted { .. } => Problem::DeviceRestarted,
                Banner::LinkLost => Problem::LinkLost,
                Banner::Resumed { .. } => Problem::Resumed,
                Banner::JournalDamaged(_) => Problem::JournalDamaged,
            }),
            results_behind: view.results_behind,
            sync_failed,
        };
        let Some(bout) = bout else {
            return live;
        };
        let (screen, header, red, blue, winner) = match &bout.board {
            BoardView::Waiting { .. } => {
                live.screen = Some(Screen::Waiting);
                return live;
            }
            BoardView::Leaders { header, .. } => {
                live.screen = Some(Screen::Leaders);
                live.category = Some(header.category.clone());
                return live;
            }
            BoardView::Sparring {
                header,
                time,
                round,
                red,
                blue,
                votes,
                winner,
                ..
            } => {
                live.time = Some(time.clone());
                live.round = Some(round.clone());
                live.votes = *votes;
                (Screen::Sparring, header, red, blue, winner)
            }
            BoardView::Tul {
                header,
                tul_name,
                red,
                blue,
                votes,
                winner,
                ..
            } => {
                live.tul_name = tul_name.clone();
                live.votes = *votes;
                (Screen::Tul, header, red, blue, winner)
            }
            BoardView::Traditional {
                header,
                time,
                red,
                blue,
                winner,
                ..
            } => {
                live.time = Some(time.clone());
                (Screen::Traditional, header, red, blue, winner)
            }
            BoardView::TeamSparring {
                header,
                time,
                red,
                blue,
                winner,
                ..
            } => {
                live.time = Some(time.clone());
                (Screen::TeamSparring, header, red, blue, winner)
            }
        };
        live.screen = Some(screen);
        live.category = Some(header.category.clone());
        live.red = Some(red.clone());
        live.blue = Some(blue.clone());
        live.winner = *winner;
        live
    }
    pub(crate) fn valid(&self) -> bool {
        self.category.as_ref().is_none_or(|v| v.len() <= 2048)
            && self.tul_name.as_ref().is_none_or(|v| v.len() <= 256)
            && self.time.as_ref().is_none_or(|v| v.len() <= 16)
            && [&self.red, &self.blue].into_iter().flatten().all(|side| {
                side.cells.len() <= 5 && side.name.len() <= 1024 && side.club.len() <= 1024
            })
    }
    fn trouble(&self) -> bool {
        self.sync_failed
            || self.problem.is_some()
            || self.results_behind > 0
            || matches!(
                self.link,
                Some(Link::Searching | Link::DriverMissing | Link::PortOpenSilent)
            )
    }
}

#[derive(Default, Clone)]
pub(crate) struct Seen {
    when: Option<Instant>,
    at_ms: Option<u64>,
    pub(crate) live: Option<Live>,
}
impl Seen {
    pub(crate) fn now(live: Option<Live>) -> Self {
        Self {
            when: Some(Instant::now()),
            at_ms: Some(now_ms()),
            live,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    mat: u16,
    local: bool,
    online: bool,
    last_seen_ms: Option<u64>,
    live: Option<Live>,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Connected,
    Disconnected,
    Bout,
    OffBoard,
    Phase,
    Score,
    Problem,
    Recovered,
    /// Old monitors used this for the winner shown on the board, not a saved result.
    Result,
    Verdict,
}

// Do not compare the label or club: renaming an athlete is not a score change.
fn card(side: &BoardSide) -> (&[Option<u16>], u8, u8) {
    (&side.cells, side.remarks, side.warnings)
}

fn cells(side: &BoardSide) -> [Option<u16>; 5] {
    std::array::from_fn(|i| side.cells.get(i).copied().flatten())
}

/// Explicit allow-list. Even malformed telemetry cannot put paths, PINs,
/// arbitrary strings, participant names or credentials into the exported log.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    at_ms: u64,
    mat: u16,
    kind: Kind,
    division: Option<i64>,
    number: Option<u32>,
    phase: Option<BoutPhase>,
    problem: Option<Problem>,
    votes: Option<Votes>,
    winner: Option<Side>,
    sync_failed: bool,
    results_behind: u32,
    // Optional on disk so a journal from before score cards remains readable.
    link: Option<Link>,
    screen: Option<Screen>,
    red_cells: Option<[Option<u16>; 5]>,
    blue_cells: Option<[Option<u16>; 5]>,
    red_remarks: Option<u8>,
    blue_remarks: Option<u8>,
    red_warnings: Option<u8>,
    blue_warnings: Option<u8>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    mats: Vec<Status>,
    events: Vec<Event>,
    journal_error: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Journal {
    tournament: String,
    events: VecDeque<Event>,
}

impl Journal {
    fn save(&self, path: &Path) -> Result<(), String> {
        // A whole second's changes share one compact, atomic write. Writing the
        // serializer directly to an unbuffered file means thousands of tiny writes.
        let save = || -> std::io::Result<()> {
            let bytes = serde_json::to_vec(self)?;
            if bytes.len() as u64 > MAX_FILE_BYTES {
                return Err(std::io::Error::other("Monitor journal exceeds read limit"));
            }
            let dir = path
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(&bytes)?;
            file.as_file().sync_all()?;
            file.persist(path).map_err(|error| error.error)?;
            Ok(())
        };
        save().map_err(|error| {
            tracing::warn!(%error, path = %path.display(), "Could not save mat journal");
            "Could not save mat journal".to_owned()
        })
    }
}

#[derive(Default)]
pub(crate) struct Monitor {
    path: PathBuf,
    canonical_path: PathBuf,
    mats: BTreeMap<u16, Status>,
    journal: Journal,
    dirty: bool,
    journal_error: bool,
    unreadable: bool,
    load_pending: bool,
    retry_at: Option<Instant>,
    retry_backoff: Option<Duration>,
}

impl Monitor {
    fn file(&self) -> PathBuf {
        self.path.with_extension("champ.events.json")
    }
    pub(crate) fn select(&mut self, path: &Path) {
        let canonical = canonical_path(path);
        let id_for = |p: &Path| format!("{:x}", Sha256::digest(p.as_os_str().as_encoded_bytes()));
        let retrying = self.canonical_path == canonical && self.load_pending;
        if self.canonical_path == canonical && !retrying {
            return;
        }
        if !retrying {
            // Switching tournaments is the last chance to persist the previous events.
            self.retry_at = None;
            self.flush();
            *self = Self {
                path: path.to_owned(),
                canonical_path: canonical,
                ..Self::default()
            };
            self.journal.tournament = id_for(&self.canonical_path);
        }
        let file = self.file();
        let meta = match fs::metadata(&file) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.load_pending = false;
                self.journal_error = false;
                return;
            }
            Err(e) if is_transient_io_error(&e) => {
                tracing::warn!(error = %e, path = %file.display(), "Transient error accessing mat journal");
                self.load_pending = true;
                self.journal_error = true;
                return;
            }
            Err(e) => {
                tracing::warn!(error = %e, path = %file.display(), "Could not inspect mat journal");
                self.load_pending = false;
                self.unreadable = true;
                self.journal_error = true;
                return;
            }
        };
        if meta.len() > MAX_FILE_BYTES {
            tracing::warn!(
                bytes = meta.len(),
                path = %file.display(),
                "Mat journal exceeds size limit"
            );
            self.load_pending = false;
            self.unreadable = true;
            self.journal_error = true;
            return;
        }
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.load_pending = false;
                self.journal_error = false;
                return;
            }
            Err(e) if is_transient_io_error(&e) => {
                tracing::warn!(error = %e, path = %file.display(), "Transient error reading mat journal");
                self.load_pending = true;
                self.journal_error = true;
                return;
            }
            Err(e) => {
                tracing::warn!(error = %e, path = %file.display(), "Could not read mat journal");
                self.load_pending = false;
                self.unreadable = true;
                self.journal_error = true;
                return;
            }
        };
        let log = match serde_json::from_slice::<Journal>(&bytes) {
            Ok(log) => log,
            Err(e) => {
                tracing::warn!(error = %e, path = %file.display(), "Could not parse mat journal");
                self.load_pending = false;
                self.unreadable = true;
                self.journal_error = true;
                return;
            }
        };
        // Before 1.2.2 the digest used the original user-selected path. Windows
        // canonicalization adds a verbatim prefix even for an absolute path.
        let matches =
            log.tournament == self.journal.tournament || log.tournament == id_for(&self.path);
        if !matches || log.events.len() > MAX_EVENTS {
            tracing::warn!(
                path = %file.display(),
                tournament_match = matches,
                events = log.events.len(),
                "Mat journal belongs to another tournament or exceeds event limit"
            );
            self.load_pending = false;
            self.unreadable = true;
            self.journal_error = true;
            return;
        }
        self.load_pending = false;
        self.journal_error = false;
        // Preserve the new digest and any events collected while the file was busy.
        let remaining = MAX_EVENTS.saturating_sub(self.journal.events.len());
        self.journal
            .events
            .extend(log.events.into_iter().take(remaining));
    }

    fn record(&mut self, mat: u16, kind: Kind, live: Option<&Live>) {
        let red = live.and_then(|s| s.red.as_ref());
        let blue = live.and_then(|s| s.blue.as_ref());
        self.journal.events.push_front(Event {
            mat,
            kind,
            at_ms: now_ms(),
            division: live.and_then(|s| s.division),
            number: live.and_then(|s| s.number),
            phase: live.and_then(|s| s.phase),
            problem: live.and_then(|s| s.problem),
            votes: live.and_then(|s| s.votes),
            winner: live.and_then(|s| s.winner),
            sync_failed: live.is_some_and(|s| s.sync_failed),
            results_behind: live.map_or(0, |s| s.results_behind),
            link: live.and_then(|s| s.link),
            screen: live.and_then(|s| s.screen),
            red_cells: red.map(cells),
            blue_cells: blue.map(cells),
            red_remarks: red.map(|side| side.remarks),
            blue_remarks: blue.map(|side| side.remarks),
            red_warnings: red.map(|side| side.warnings),
            blue_warnings: blue.map(|side| side.warnings),
        });
        self.journal.events.truncate(MAX_EVENTS);
        self.dirty = true;
    }

    pub(crate) fn sample(&mut self, mut remote: BTreeMap<u16, Seen>, local: Option<(u16, Live)>) {
        let own = local.as_ref().map(|(mat, _)| *mat);
        if let Some((mat, live)) = local {
            remote.insert(mat, Seen::now(Some(live)));
        }
        let mut previous = std::mem::take(&mut self.mats);
        for (mat, seen) in remote {
            let old = previous.remove(&mat);
            let was_online = old.as_ref().is_some_and(|s| s.online);
            let online = seen.when.is_some_and(|at| at.elapsed() < TIMEOUT);
            let before = old.as_ref().and_then(|s| s.live.as_ref());
            let live = seen.live.as_ref();
            if was_online != online {
                self.record(
                    mat,
                    if online {
                        Kind::Connected
                    } else {
                        Kind::Disconnected
                    },
                    live.or(before),
                );
            }
            if let Some(v) = live.filter(|_| online) {
                let changed = before.is_none_or(|o| {
                    (o.division, o.number, o.on_board) != (v.division, v.number, v.on_board)
                });
                if before.is_some_and(|o| o.on_board) && !v.on_board {
                    self.record(mat, Kind::OffBoard, before);
                } else if changed && v.division.is_some() {
                    self.record(mat, Kind::Bout, Some(v));
                }
                if let Some(o) = before.filter(|_| !changed) {
                    if v.phase != o.phase {
                        self.record(mat, Kind::Phase, Some(v));
                    }
                    if v.votes != o.votes
                        || v.red.as_ref().map(card) != o.red.as_ref().map(card)
                        || v.blue.as_ref().map(card) != o.blue.as_ref().map(card)
                    {
                        self.record(mat, Kind::Score, Some(v));
                    }
                }
                // Removing a bout from the board can retain its winner in the
                // preview. That is neither a second verdict nor proof of a save.
                if v.winner.is_some()
                    && before.is_none_or(|o| {
                        (o.division, o.number, o.winner) != (v.division, v.number, v.winner)
                    })
                {
                    self.record(mat, Kind::Verdict, Some(v));
                }
                if v.trouble()
                    && before.is_none_or(|o| {
                        (o.problem, o.sync_failed, o.link, o.results_behind)
                            != (v.problem, v.sync_failed, v.link, v.results_behind)
                    })
                {
                    self.record(mat, Kind::Problem, Some(v));
                } else if !v.trouble() && before.is_some_and(Live::trouble) {
                    self.record(mat, Kind::Recovered, Some(v));
                }
            }
            self.mats.insert(
                mat,
                Status {
                    mat,
                    local: Some(mat) == own,
                    online,
                    last_seen_ms: seen.at_ms,
                    live: seen.live,
                },
            );
        }
        for (mat, old) in previous {
            if old.online {
                self.record(mat, Kind::Disconnected, old.live.as_ref());
            }
        }
    }

    pub(crate) fn flush(&mut self) {
        if !self.dirty || self.unreadable || self.load_pending {
            return;
        }
        let now = Instant::now();
        if self.retry_at.is_some_and(|at| now < at) {
            return;
        }
        if self.journal.save(&self.file()).is_ok() {
            self.journal_error = false;
            self.dirty = false;
            self.retry_at = None;
            self.retry_backoff = None;
        } else {
            self.journal_error = true;
            self.dirty = true;
            let next_backoff = self.retry_backoff.map_or(INITIAL_RETRY_BACKOFF, |prev| {
                prev.saturating_mul(2).min(MAX_RETRY_BACKOFF)
            });
            self.retry_backoff = Some(next_backoff);
            self.retry_at = Some(now + next_backoff);
        }
    }

    pub(crate) fn overview(&self) -> Overview {
        Overview {
            mats: self.mats.values().cloned().collect(),
            events: self
                .journal
                .events
                .iter()
                .take(DISPLAY_EVENTS)
                .cloned()
                .collect(),
            journal_error: self.journal_error,
        }
    }
    pub(crate) fn export(&self, path: &Path) -> Result<(), String> {
        if path
            .extension()
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("json"))
            || canonical_path(path) == canonical_path(&self.file())
            || path.file_name().is_some_and(|name| {
                name.to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(".champ.events.json")
            })
        {
            return Err("Invalid journal destination".into());
        }
        self.journal.save(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Live {
        serde_json::from_value(json!({
            "division": 9, "category":"secret-name", "number": 12, "onBoard": true,
            "phase":"running", "screen":"sparring", "time":"01:18",
            "round":{"kind":"Regular","index":1,"count":2},
            "red":{"name":"private-person","club":"private-club","remarks":0,"warnings":0,"cells":[1,2,3,4,null]},
            "blue":{"name":"second","club":"sample","remarks":0,"warnings":0,"cells":[0,0,0,0,null]},
            "votes":{"red":4,"draw":0,"blue":0},"device":"Hardware",
            "link":"Connected","resultsBehind":0,"syncFailed":false
        })).unwrap()
    }

    #[test]
    fn sample_disconnect_and_resume_with_no_duplicate_heartbeats_or_secret_data() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("event.champ");
        let mut m = Monitor::default();
        m.select(&db);
        let mut v = sample();
        let remote = |v: &Live| BTreeMap::from([(2, Seen::now(Some(v.clone())))]);
        let own = Some((1, v.clone()));
        m.sample(remote(&v), own.clone());
        assert_eq!(m.overview().mats.len(), 2);
        let count = m.journal.events.len();
        v.time = Some("01:17".into());
        m.sample(remote(&v), own.clone());
        assert_eq!(m.journal.events.len(), count);
        let mut offline = remote(&v);
        offline.get_mut(&2).unwrap().when = Some(Instant::now() - TIMEOUT);
        m.sample(offline.clone(), own.clone());
        m.sample(offline, own.clone());
        assert!(!m.overview().mats[1].online);
        assert_eq!(m.journal.events.len(), count + 1);
        assert!(m.journal.events[0].kind == Kind::Disconnected);
        v.sync_failed = true;
        v.problem = Some(Problem::LinkLost);
        m.sample(remote(&v), own.clone());
        assert!(m.journal.events[0].kind == Kind::Problem);
        assert!(m.journal.events[1].kind == Kind::Connected);
        v.problem = None;
        v.sync_failed = false;
        v.red.as_mut().unwrap().cells[0] = Some(0);
        v.phase = Some(BoutPhase::Ended);
        v.winner = Some(Side::Red);
        m.sample(remote(&v), own);
        assert!(m.journal.events[0].kind == Kind::Recovered);
        assert!(m.journal.events[1].kind == Kind::Verdict);
        assert!(m.journal.events[2].kind == Kind::Score);
        assert!(m.journal.events[3].kind == Kind::Phase);
        m.flush();
        assert!(!m.journal_error);
        let export = dir.path().join("export.json");
        m.export(&export).unwrap();
        assert!(m.export(&db).is_err());
        let serialized = fs::read_to_string(&export).unwrap();
        assert!(
            !serialized.contains("private")
                && !serialized.contains("secret-name")
                && !serialized.contains("event.champ")
        );
        let mut restart = Monitor::default();
        restart.select(&db);
        assert_eq!(restart.journal.events.len(), m.journal.events.len());
        assert!(restart.overview().mats.is_empty());
        restart.select(&dir.path().join("other.champ"));
        assert!(restart.journal.events.is_empty());
    }

    #[test]
    fn card_change_without_vote_change_and_verdict_are_recorded_once() {
        let mut monitor = Monitor::default();
        let mut live = sample();
        live.screen = Some(Screen::Tul);
        monitor.sample(BTreeMap::new(), Some((1, live.clone())));
        let count = monitor.journal.events.len();
        live.red.as_mut().unwrap().name = "renamed".to_owned();
        monitor.sample(BTreeMap::new(), Some((1, live.clone())));
        assert_eq!(monitor.journal.events.len(), count);
        live.red.as_mut().unwrap().cells[4] = Some(38);
        live.blue.as_mut().unwrap().warnings = 1;
        monitor.sample(BTreeMap::new(), Some((1, live.clone())));
        monitor.sample(BTreeMap::new(), Some((1, live.clone())));
        assert_eq!(monitor.journal.events.len(), count + 1);
        let score = serde_json::to_value(&monitor.journal.events[0]).unwrap();
        assert_eq!(score["kind"], "score");
        assert_eq!(score["screen"], "tul");
        assert_eq!(score["redCells"][4], 38);
        assert_eq!(score["blueWarnings"], 1);
        assert_eq!(score["link"], "Connected");
        assert!(!score.to_string().contains("renamed"));
        live.winner = Some(Side::Red);
        monitor.sample(BTreeMap::new(), Some((1, live.clone())));
        live.on_board = false;
        monitor.sample(BTreeMap::new(), Some((1, live.clone())));
        monitor.sample(BTreeMap::new(), Some((1, live)));
        assert!(monitor.journal.events[0].kind == Kind::OffBoard);
        assert_eq!(
            monitor
                .journal
                .events
                .iter()
                .filter(|e| e.kind == Kind::Verdict)
                .count(),
            1
        );
        assert!(!monitor
            .journal
            .events
            .iter()
            .any(|e| e.kind == Kind::Result));
    }

    #[test]
    fn previous_result_event_without_cards_still_loads() {
        let old: Event = serde_json::from_value(json!({
            "atMs": 1, "mat": 2, "kind":"result", "division":9,
            "number":12, "phase":"ended", "winner":"Red", "syncFailed":false, "resultsBehind":0
        }))
        .unwrap();
        assert!(old.kind == Kind::Result);
        assert_eq!(old.winner, Some(Side::Red));
        assert!(old.link.is_none() && old.red_cells.is_none() && old.blue_cells.is_none());
    }

    #[test]
    fn bounded_rotating_journal_and_unreadable_file_do_not_block_live_scores() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("first.champ");
        let mut monitor = Monitor::default();
        monitor.select(&db);
        let mut live = sample();
        for side in [&mut live.red, &mut live.blue].into_iter().flatten() {
            side.cells = vec![Some(u16::MAX); 5];
        }
        for _ in 0..MAX_EVENTS + 10 {
            monitor.record(3, Kind::Score, Some(&live));
        }
        monitor.flush();
        assert!(!monitor.journal_error);
        assert!(fs::metadata(monitor.file()).unwrap().len() < MAX_FILE_BYTES);
        let mut resumed = Monitor::default();
        resumed.select(&db);
        assert_eq!(resumed.journal.events.len(), MAX_EVENTS);
        assert_eq!(resumed.overview().events.len(), 200);
        let db = dir.path().join("second.champ");
        let file = db.with_extension("champ.events.json");
        fs::write(&file, b"broken").unwrap();
        resumed.select(&db);
        resumed.sample(BTreeMap::new(), Some((4, sample())));
        resumed.flush();
        assert!(resumed.overview().journal_error);
        assert_eq!(resumed.overview().mats[0].mat, 4);
        assert_eq!(fs::read(&file).unwrap(), b"broken");
    }

    #[test]
    fn pre_upgrade_journal_survives_windows_path_normalization_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("nested")).unwrap();
        let db = dir.path().join("nested").join("..").join("cup.champ");
        fs::write(&db, b"").unwrap();
        let mut previous = Monitor::default();
        previous.select(&db);
        previous.journal.tournament =
            format!("{:x}", Sha256::digest(db.as_os_str().as_encoded_bytes()));
        previous.record(1, Kind::Connected, None);
        previous.flush();

        let mut upgraded = Monitor::default();
        upgraded.select(&db);
        assert!(!upgraded.journal_error);
        assert_eq!(upgraded.journal.events.len(), 1);
        upgraded.record(2, Kind::Connected, None);
        upgraded.flush();
        let mut restarted = Monitor::default();
        restarted.select(&db.canonicalize().unwrap());
        assert_eq!(restarted.journal.events.len(), 2);
        let other = dir.path().join("other.CHAMP.EVENTS.JSON");
        fs::write(&other, b"preserved").unwrap();
        assert!(restarted.export(&other).is_err());
        assert_eq!(fs::read(&other).unwrap(), b"preserved");
    }

    #[test]
    fn export_rejects_canonical_self_overwrite_and_flush_backs_off() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("cup.champ");
        fs::write(&db, b"").unwrap();
        let mut monitor = Monitor::default();
        monitor.select(&db);
        monitor.record(1, Kind::Connected, Some(&sample()));
        monitor.flush();
        assert!(!monitor.journal_error);

        // Self-overwrite via non-canonical path must fail.
        let alias = dir.path().join(".").join("cup.champ.events.json");
        assert!(monitor.export(&alias).is_err());

        // Persistent save failure enters exponential backoff without spinning.
        let missing = dir.path().join("nonexistent-dir").join("cup.champ");
        let mut failing = Monitor::default();
        failing.select(&missing);
        failing.record(1, Kind::Connected, Some(&sample()));
        failing.flush();
        assert!(failing.journal_error);
        assert_eq!(failing.retry_backoff, Some(INITIAL_RETRY_BACKOFF));
        let first_retry = failing.retry_at.unwrap();
        failing.flush();
        assert_eq!(failing.retry_at, Some(first_retry));
        failing.retry_at = Some(Instant::now() - Duration::from_millis(1));
        failing.flush();
        assert_eq!(failing.retry_backoff, Some(Duration::from_secs(2)));
        fs::create_dir(missing.parent().unwrap()).unwrap();
        failing.select(&db);
        let mut previous = Monitor::default();
        previous.select(&missing);
        assert_eq!(previous.journal.events.len(), 1);
        assert!(previous.journal.events[0].kind == Kind::Connected);
    }
}
