//! A read-only LAN projection. Only this process holds names and clubs in RAM.
//! The journal is independent of the bracket, pairing, credentials and result outbox.
use champ_bout::{DeviceKind, Side, Votes};
use champ_mat::{
    views::{BoardSide, BoutPhase, RoundLine},
    Banner, BoardView, LinkLine, OperatorView,
};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const DISPLAY_EVENTS: usize = 200;
const TIMEOUT: Duration = Duration::from_secs(8);
const INITIAL_RETRY_BACKOFF: Duration = Duration::from_secs(1);
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(30);

pub(crate) fn canonical_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    // A removable drive or an unavailable subdirectory can return during a retry.
    // Normalize from the nearest existing ancestor so Windows keeps the same digest.
    for parent in path.ancestors().skip(1) {
        let dir = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if let (Ok(canonical_dir), Ok(relative)) = (dir.canonicalize(), path.strip_prefix(parent)) {
            return canonical_dir.join(relative);
        }
    }
    path.to_path_buf()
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

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum BoardHealth {
    Ok,
    Hidden,
    Missing,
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
    #[serde(default)]
    board_state: Option<BoardHealth>,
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
            board_state: None,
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
    pub(crate) fn with_board_state(mut self, state: BoardHealth) -> Self {
        self.board_state = Some(state);
        self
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
    pub(crate) fn online(&self) -> bool {
        self.when.is_some_and(|at| at.elapsed() < TIMEOUT)
    }

    pub(crate) fn on_board(&self) -> Option<i64> {
        self.live
            .as_ref()
            .filter(|live| live.on_board && self.online())
            .and_then(|live| live.division)
    }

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
    Transfer,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transfer: Option<TransferDetails>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TransferDetails {
    from_mat: u16,
    to_mat: u16,
    requested_by: u16,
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

type ArchiveResult<T> = Result<T, Box<dyn std::error::Error>>;

fn tournament_id(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}

fn check_owner(conn: &Connection, expected: &str) -> ArchiveResult<bool> {
    let (owner, importing): (String, bool) = conn.query_row(
        "SELECT tournament, importing FROM monitor WHERE id = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if owner != expected {
        return Err("Mat archive belongs to another tournament".into());
    }
    Ok(importing)
}

fn append<'a>(conn: &Connection, events: impl Iterator<Item = &'a Event>) -> ArchiveResult<()> {
    let mut statement = conn.prepare("INSERT INTO events(payload) VALUES (?1)")?;
    for event in events {
        statement.execute([serde_json::to_string(event)?])?;
    }
    Ok(())
}

// The sequence preserves the order even for simultaneous events or a corrected system clock.
// Re-parse through the allow-list on every read so a foreign field can never escape in an export.
fn read_events(
    conn: &Connection,
    limit: i64,
    mut visit: impl FnMut(Event) -> ArchiveResult<()>,
) -> ArchiveResult<()> {
    let mut statement = conn.prepare("SELECT payload FROM events ORDER BY id DESC LIMIT ?1")?;
    let mut rows = statement.query([limit])?;
    while let Some(row) = rows.next()? {
        visit(serde_json::from_str(row.get_ref(0)?.as_str()?)?)?;
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Monitor {
    path: PathBuf,
    canonical_path: PathBuf,
    mats: BTreeMap<u16, Status>,
    // Only the visible tail lives here. The write queue is released after each commit.
    journal: Journal,
    pending: Vec<Event>,
    // If the operator changes tournaments during an I/O failure, retry on returning.
    deferred: BTreeMap<PathBuf, (bool, Vec<Event>)>,
    journal_error: bool,
    load_pending: bool,
    has_archive: bool,
    legacy_pending: bool,
    retry_at: Option<Instant>,
    retry_backoff: Option<Duration>,
}

impl Monitor {
    fn legacy_file(&self) -> PathBuf {
        self.path.with_extension("champ.events.json")
    }

    fn archive(&self) -> PathBuf {
        self.canonical_path.with_extension("champ.events.sqlite3")
    }

    fn legacy_events(&self) -> ArchiveResult<VecDeque<Event>> {
        let old = fs::File::open(self.legacy_file())?;
        let previous: Journal = serde_json::from_reader(BufReader::new(old))?;
        // Before 1.2.2 the digest used the original user-selected path on Windows.
        if previous.tournament != self.journal.tournament
            && previous.tournament != tournament_id(&self.path)
        {
            return Err("Mat journal belongs to another tournament".into());
        }
        Ok(previous.events)
    }

    fn persist(&mut self) -> ArchiveResult<()> {
        let path = self.archive();
        if !self.has_archive
            && self.pending.is_empty()
            && !path.try_exists()?
            && !self.legacy_file().try_exists()?
        {
            // Merely opening an empty overview need not create files beside the tournament.
            return Ok(());
        }
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE;
        if !self.has_archive {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let mut conn = Connection::open_with_flags(path, flags)?;
        conn.busy_timeout(Duration::from_millis(75))?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !self.has_archive
            && tx.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema)",
                [],
                |row| row.get::<_, bool>(0),
            )?
        {
            tx.execute_batch(
                "CREATE TABLE monitor (id INTEGER PRIMARY KEY CHECK(id=1), tournament TEXT NOT NULL, importing INTEGER NOT NULL);
                 CREATE TABLE events (id INTEGER PRIMARY KEY, payload TEXT NOT NULL);",
            )?;
            tx.execute(
                "INSERT INTO monitor VALUES (1, ?1, ?2)",
                rusqlite::params![
                    self.journal.tournament,
                    self.legacy_file().try_exists().unwrap_or(true)
                ],
            )?;
        }
        // Keep saving new events while a damaged legacy file awaits repair. Its entries
        // use non-positive IDs so even a later import appears before all new samples.
        // Mark it complete in the very same transaction and never modify the source.
        let mut importing = check_owner(&tx, &self.journal.tournament)?;
        if importing && self.load_pending {
            match self.legacy_events() {
                Ok(events) => {
                    let mut insert = tx.prepare("INSERT INTO events(id,payload) VALUES (?1,?2)")?;
                    for (i, event) in events.iter().enumerate() {
                        insert.execute(rusqlite::params![
                            -(i as i64),
                            serde_json::to_string(event)?
                        ])?;
                    }
                    tx.execute("UPDATE monitor SET importing=0 WHERE id=1", [])?;
                    importing = false;
                }
                Err(_) => tracing::warn!("Could not import legacy mat journal"),
            }
        }
        append(&tx, self.pending.iter())?;
        let mut events = VecDeque::new();
        if self.load_pending {
            read_events(&tx, DISPLAY_EVENTS as i64, |event| {
                events.push_back(event);
                Ok(())
            })?;
        }
        tx.commit()?;
        self.has_archive = true;
        self.legacy_pending = importing;
        if self.load_pending {
            self.journal.events = events;
        }
        Ok(())
    }

    pub(crate) fn select(&mut self, path: &Path) {
        let canonical = canonical_path(path);
        if self.canonical_path == canonical {
            if self.load_pending {
                self.flush();
            }
            return;
        }
        self.retry_at = None;
        self.flush();
        if !self.pending.is_empty() {
            self.deferred.insert(
                self.canonical_path.clone(),
                (self.has_archive, std::mem::take(&mut self.pending)),
            );
        }
        let (has_archive, pending) = self.deferred.remove(&canonical).unwrap_or_default();
        let journal = Journal {
            tournament: tournament_id(&canonical),
            events: pending.iter().rev().take(DISPLAY_EVENTS).cloned().collect(),
        };
        *self = Self {
            path: path.to_owned(),
            canonical_path: canonical,
            journal,
            pending,
            has_archive,
            deferred: std::mem::take(&mut self.deferred),
            load_pending: true,
            ..Self::default()
        };
        self.flush();
    }

    fn make_event(mat: u16, kind: Kind, live: Option<&Live>) -> Event {
        let red = live.and_then(|s| s.red.as_ref());
        let blue = live.and_then(|s| s.blue.as_ref());
        Event {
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
            transfer: None,
        }
    }

    fn record(&mut self, mat: u16, kind: Kind, live: Option<&Live>) {
        let event = Self::make_event(mat, kind, live);
        self.journal.events.push_front(event.clone());
        self.journal.events.truncate(DISPLAY_EVENTS);
        self.pending.push(event);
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
            let online = seen.online();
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
        if self.pending.is_empty() && !self.load_pending {
            return;
        }
        let now = Instant::now();
        if self.retry_at.is_some_and(|at| now < at) {
            return;
        }
        match self.persist() {
            Ok(()) => {
                self.load_pending = false;
                self.pending = Vec::new();
                self.journal_error = self.legacy_pending;
                self.retry_at = None;
                self.retry_backoff = None;
            }
            Err(error) => {
                tracing::warn!(%error, "Could not read or append mat events");
                self.journal_error = true;
                let next_backoff = self.retry_backoff.map_or(INITIAL_RETRY_BACKOFF, |prev| {
                    prev.saturating_mul(2).min(MAX_RETRY_BACKOFF)
                });
                self.retry_backoff = Some(next_backoff);
                self.retry_at = Some(now + next_backoff);
            }
        }
    }

    // The audit rows are committed atomically in the tournament, including
    // moves made while the monitor was closed. Never export session tokens.
    fn transfer_events(&self, limit: i64) -> ArchiveResult<Vec<Event>> {
        if !self.path.try_exists()? {
            return Ok(Vec::new());
        }
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_millis(75))?;
        Ok(crate::category_assignment::transfers(&db, None, 0, limit)?
            .into_iter()
            .map(|transfer| {
                let mut event = Self::make_event(transfer.requested_by, Kind::Transfer, None);
                event.at_ms = transfer.at_ms;
                event.division = Some(transfer.division);
                event.transfer = Some(TransferDetails {
                    from_mat: transfer.from_mat,
                    to_mat: transfer.to_mat,
                    requested_by: transfer.requested_by,
                });
                event
            })
            .collect())
    }

    pub(crate) fn overview(&self) -> Overview {
        let transfers = self.transfer_events(DISPLAY_EVENTS as i64);
        let journal_error = self.journal_error || transfers.is_err();
        let mut events = Vec::new();
        let mut moves = transfers.unwrap_or_default().into_iter().peekable();
        for event in &self.journal.events {
            while moves.peek().is_some_and(|row| row.at_ms >= event.at_ms) {
                events.extend(moves.next());
            }
            events.push(event.clone());
        }
        events.extend(moves);
        events.truncate(DISPLAY_EVENTS);
        Overview {
            mats: self.mats.values().cloned().collect(),
            events,
            journal_error,
        }
    }
    pub(crate) fn export(&mut self, path: &Path) -> Result<(), String> {
        self.export_full(path)
    }

    pub(crate) fn export_full(&mut self, path: &Path) -> Result<(), String> {
        let target = canonical_path(path);
        if [path, target.as_path()].into_iter().any(|name| {
            name.extension()
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("json"))
                || name.file_name().is_some_and(|n| {
                    n.to_string_lossy()
                        .to_ascii_lowercase()
                        .ends_with(".champ.events.json")
                })
        }) || target == self.canonical_path
            || target == canonical_path(&self.archive())
            || target == canonical_path(&self.legacy_file())
        {
            return Err("Invalid journal destination".into());
        }
        self.retry_at = None;
        self.load_pending |= self.legacy_pending;
        self.flush();
        if self.load_pending || self.legacy_pending {
            return Err("Could not read mat journal".into());
        }
        self.write_export(path).map_err(|error| {
            tracing::warn!(%error, "Could not export mat events");
            "Could not export mat journal".to_owned()
        })
    }

    // Stream the original newest-first JSON format into an atomic replacement. A read
    // error even in the oldest row must leave the operator's previous export intact.
    fn write_export(&self, path: &Path) -> ArchiveResult<()> {
        let dir = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        {
            let mut out = BufWriter::new(&mut file);
            out.write_all(br#"{"tournament":"#)?;
            serde_json::to_writer(&mut out, &self.journal.tournament)?;
            out.write_all(br#","events":["#)?;
            let mut first = true;
            let mut write = |event: &Event| -> ArchiveResult<()> {
                if !first {
                    out.write_all(b",")?;
                }
                first = false;
                serde_json::to_writer(&mut out, event)?;
                Ok(())
            };
            let mut moves = self.transfer_events(-1)?.into_iter().peekable();
            let mut emit = |event: &Event| -> ArchiveResult<()> {
                while let Some(row) = moves.next_if(|row| row.at_ms >= event.at_ms) {
                    write(&row)?;
                }
                write(event)
            };
            // A temporarily read-only archive can still be exported with all uncommitted samples.
            for event in self.pending.iter().rev() {
                emit(event)?;
            }
            let archive = self.archive();
            if self.has_archive || archive.try_exists()? {
                let conn = Connection::open_with_flags(archive, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                conn.busy_timeout(Duration::from_millis(75))?;
                if check_owner(&conn, &self.journal.tournament)? {
                    return Err("Unresolved legacy mat journal".into());
                }
                read_events(&conn, -1, |event| emit(&event))?;
            }
            for event in moves {
                write(&event)?;
            }
            out.write_all(b"]}")?;
            out.flush()?;
        }
        file.as_file().sync_all()?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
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
    fn transfer_event_has_both_mats_and_the_initiator_without_secrets_or_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = crate::lan::tests::prepared(dir.path(), "cup.champ", 2, json!({}));
        let id = champ_store::Store::open(&path)
            .unwrap()
            .list_divisions_on_mat(2)
            .unwrap()[0];
        crate::category_assignment::move_from(&path, id, Some(3), false, Some(2), None).unwrap();
        let mut monitor = Monitor::default();
        monitor.select(&path);
        let data = serde_json::to_value(monitor.overview()).unwrap();
        assert_eq!(data["events"][0]["kind"], "transfer");
        assert_eq!(data["events"][0]["division"], id.0);
        assert_eq!(
            data["events"][0]["transfer"],
            json!({"requestedBy":0,"fromMat":2,"toMat":3})
        );
        assert!(data["events"][0]["atMs"].as_u64().unwrap() > 0);
        assert!(!data.to_string().contains("revision"));
        let out = dir.path().join("monitor.json");
        monitor.export_full(&out).unwrap();
        let full: serde_json::Value = serde_json::from_slice(&fs::read(out).unwrap()).unwrap();
        assert_eq!(full["events"], data["events"]);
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
    fn archive_survives_restart_beyond_old_event_and_byte_limits_and_only_keeps_the_ui_tail() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("first.champ");
        let mut monitor = Monitor::default();
        monitor.select(&db);
        let mut live = sample();
        for side in [&mut live.red, &mut live.blue].into_iter().flatten() {
            side.cells = vec![Some(u16::MAX); 5];
        }
        const TOTAL: u32 = 12_500;
        for i in 1..=TOTAL {
            live.number = Some(i);
            monitor.record(3, Kind::Score, Some(&live));
            if i % 500 == 0 {
                monitor.flush();
            }
        }
        monitor.flush();
        assert!(!monitor.journal_error);
        assert_eq!(monitor.journal.events.len(), DISPLAY_EVENTS);
        drop(monitor);
        let mut resumed = Monitor::default();
        resumed.select(&db);
        assert_eq!(resumed.journal.events.len(), DISPLAY_EVENTS);
        assert_eq!(resumed.overview().events[0].number, Some(TOTAL));
        resumed.record(1, Kind::Disconnected, None);
        let out = dir.path().join("all.json");
        resumed.export(&out).unwrap();
        let bytes = fs::read(&out).unwrap();
        assert!(bytes.len() > 4 * 1024 * 1024);
        let history: Journal = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(history.events.len(), TOTAL as usize + 1);
        assert!(history.events[0].kind == Kind::Disconnected);
        for (i, event) in (1..=TOTAL).zip(history.events.iter().rev()) {
            assert_eq!(event.number, Some(i));
        }
    }

    #[test]
    fn unreadable_legacy_file_does_not_block_live_scores_or_overwrite_a_good_export() {
        let dir = tempfile::tempdir().unwrap();
        let mut resumed = Monitor::default();
        let db = dir.path().join("second.champ");
        let file = db.with_extension("champ.events.json");
        fs::write(&file, b"broken").unwrap();
        resumed.select(&db);
        resumed.sample(BTreeMap::new(), Some((4, sample())));
        resumed.flush();
        assert!(resumed.overview().journal_error);
        assert_eq!(resumed.overview().mats[0].mat, 4);
        assert_eq!(fs::read(&file).unwrap(), b"broken");
        let out = dir.path().join("out.json");
        fs::write(&out, b"preserved").unwrap();
        assert!(resumed.export(&out).is_err());
        assert_eq!(fs::read(&out).unwrap(), b"preserved");
        // A bad old JSON must not cost us today's events if the laptop restarts.
        drop(resumed);
        let mut reopened = Monitor::default();
        reopened.select(&db);
        assert!(reopened.overview().journal_error);
        assert_eq!(reopened.overview().events.len(), 2);
        let old = json!({
            "tournament": tournament_id(&canonical_path(&db)),
            "events": [
                {"mat": 2, "atMs": 2, "kind": "result", "syncFailed": false, "resultsBehind": 0},
                {"mat": 1, "atMs": 1, "kind": "connected", "syncFailed": false, "resultsBehind": 0}
            ]
        });
        fs::write(&file, old.to_string()).unwrap();
        reopened.export_full(&out).unwrap();
        assert!(!reopened.overview().journal_error);
        let history: Journal = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
        assert_eq!(
            history.events.iter().map(|e| e.mat).collect::<Vec<_>>(),
            [4, 4, 2, 1]
        );
    }

    #[test]
    fn temporarily_missing_archive_never_turns_into_a_truncated_export_or_a_fresh_history() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("cup.champ");
        let mut monitor = Monitor::default();
        monitor.select(&db);
        monitor.record(1, Kind::Connected, None);
        monitor.flush();
        let offline = dir.path().join("offline");
        let out = dir.path().join("out.json");
        fs::rename(monitor.archive(), &offline).unwrap();
        assert!(monitor.export_full(&out).is_err());
        monitor.record(2, Kind::Connected, None);
        monitor.flush();
        assert!(monitor.overview().journal_error);
        monitor.select(&dir.path().join("other.champ"));
        monitor.select(&db);
        assert!(monitor.overview().journal_error);
        assert!(!monitor.archive().exists() && !out.exists());
        fs::rename(&offline, monitor.archive()).unwrap();
        monitor.export_full(&out).unwrap();
        let history: Journal = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
        assert_eq!(history.events.len(), 2);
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
        let legacy = db.with_extension("champ.events.json");
        let bytes = serde_json::to_vec(&previous.journal).unwrap();
        fs::write(&legacy, &bytes).unwrap();

        let mut upgraded = Monitor::default();
        upgraded.select(&db);
        assert!(!upgraded.journal_error);
        assert_eq!(upgraded.journal.events.len(), 1);
        upgraded.record(2, Kind::Connected, None);
        upgraded.flush();
        let mut restarted = Monitor::default();
        restarted.select(&db.canonicalize().unwrap());
        assert_eq!(restarted.journal.events.len(), 2);
        assert_eq!(restarted.journal.events[0].mat, 2);
        assert_eq!(restarted.journal.events[1].mat, 1);
        assert_eq!(fs::read(legacy).unwrap(), bytes);
        let other = dir.path().join("other.CHAMP.EVENTS.JSON");
        fs::write(&other, b"preserved").unwrap();
        assert!(restarted.export(&other).is_err());
        assert_eq!(fs::read(&other).unwrap(), b"preserved");
    }

    #[test]
    fn pending_events_survive_write_lock_export_and_switch_without_crossing_tournaments() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("cup.champ");
        let other = dir.path().join("other.champ");
        let out = dir.path().join("all.json");
        let history = || {
            serde_json::from_slice::<Journal>(&fs::read(&out).unwrap())
                .unwrap()
                .events
        };
        let mut monitor = Monitor::default();
        monitor.select(&db);
        monitor.record(1, Kind::Connected, None);
        monitor.flush();
        let lock = Connection::open(monitor.archive()).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        monitor.record(1, Kind::Score, Some(&sample()));
        monitor.flush();
        assert!(monitor.overview().journal_error);
        assert_eq!(monitor.pending.len(), 1);
        monitor.export_full(&out).unwrap();
        assert_eq!(history().len(), 2);
        assert!(history()[0].kind == Kind::Score);
        monitor.select(&other);
        monitor.record(2, Kind::Connected, None);
        monitor.export(&out).unwrap();
        assert_eq!(history().len(), 1);
        assert_eq!(history()[0].mat, 2);
        lock.execute_batch("ROLLBACK").unwrap();
        monitor.select(&db);
        assert!(!monitor.overview().journal_error);
        assert!(monitor.pending.is_empty() && monitor.deferred.is_empty());
        let mut reopened = Monitor::default();
        reopened.select(&db);
        reopened.export_full(&out).unwrap();
        let events = history();
        assert_eq!(events.len(), 2);
        assert!(events[0].kind == Kind::Score && events[1].kind == Kind::Connected);
        assert!(events.iter().all(|e| e.mat == 1));
    }

    #[test]
    fn export_filters_unknown_fields_and_refuses_a_corrupt_row_outside_the_ui_tail() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("cup.champ");
        let out = dir.path().join("all.json");
        let mut monitor = Monitor::default();
        monitor.select(&db);
        for _ in 0..=DISPLAY_EVENTS {
            monitor.record(1, Kind::Score, Some(&sample()));
        }
        monitor.flush();
        let archive = monitor.archive();
        assert!(monitor.export_full(&archive).is_err());
        let conn = Connection::open(&archive).unwrap();
        let mut row = serde_json::to_value(&monitor.journal.events[0]).unwrap();
        row["name"] = json!("private-person");
        conn.execute("UPDATE events SET payload=?1 WHERE id=1", [row.to_string()])
            .unwrap();
        monitor.export_full(&out).unwrap();
        let saved = fs::read_to_string(&out).unwrap();
        assert!(!saved.contains("private") && !saved.contains("secret-name"));
        conn.execute("UPDATE events SET payload='malformed' WHERE id=1", [])
            .unwrap();
        let mut reopened = Monitor::default();
        reopened.select(&db);
        assert_eq!(reopened.overview().events.len(), DISPLAY_EVENTS);
        assert!(reopened.export_full(&out).is_err());
        assert_eq!(fs::read_to_string(&out).unwrap(), saved);
    }

    #[test]
    fn a_foreign_archive_is_never_appended_or_exported_as_our_tournament() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("cup.champ");
        let other = dir.path().join("other.champ");
        let mut monitor = Monitor::default();
        monitor.select(&db);
        monitor.record(1, Kind::Connected, None);
        monitor.flush();
        let target = other.with_extension("champ.events.sqlite3");
        fs::copy(monitor.archive(), &target).unwrap();
        let before = fs::read(&target).unwrap();
        monitor.select(&other);
        monitor.record(2, Kind::Connected, None);
        assert!(monitor.overview().journal_error);
        assert!(monitor.export_full(&dir.path().join("out.json")).is_err());
        assert!(fs::read(&target).unwrap() == before);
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
