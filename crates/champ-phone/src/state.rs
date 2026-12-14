//! Seat registry, PIN auth, idempotent `seq` deduplication, and live state snapshots for phone
//! controllers.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use champ_bout::{DeviceKind, Input, JudgeId, Side};
use champ_mat::{BoardView, JudgeSource, OperatorView};
use serde::{Deserialize, Serialize};

// A seat may stay connected all day and a suspended bout can return to the board.
// Fail explicitly on overload instead of forgetting an already applied press.
const MAX_SESSION_PRESSES: usize = 131_072;
const MAX_CALL_VIEWERS: usize = 64;
const SEAT_STALE_AFTER: Duration = Duration::from_secs(12);
const SEAT_EXPIRE_AFTER: Duration = Duration::from_secs(120);
const MAX_KEY_BYTES: usize = 160;

/// Constant-time byte slice equality to prevent timing leaks on PINs and session tokens.
pub fn ct_eq(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Which role a connected phone plays on this mat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PhoneRole {
    Judge { judge: JudgeId },
    Timekeeper,
    CallSheet,
    Viewer,
}

pub use champ_store::attendance::AttendanceStatus;
use champ_store::attendance::Mark;

/// Athlete/team card shown on phone tap without leaking personal contact or document data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneAthleteInfo {
    pub key: String,
    pub name: String,
    pub club: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub region: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub coach: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draw_number: Option<u16>,
    #[serde(default)]
    pub team: bool,
}

/// One cell of the live category bracket streamed to connected phones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneBracketCell {
    pub number: Option<u16>,
    pub stage: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blue_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winner: Option<Side>,
    pub on_board: bool,
}

/// Current selected category's bracket streamed in `PhoneSnapshot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneBracket {
    pub category: String,
    pub rounds: Vec<Vec<PhoneBracketCell>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub third_place: Option<PhoneBracketCell>,
}

/// Compact call-sheet entry sent to phones with the `CallSheet` role.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneCallEntry {
    pub category: String,
    pub bout_number: Option<u16>,
    pub stage: String,
    pub red_name: String,
    pub red_club: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub red_key: String,
    pub blue_name: String,
    pub blue_club: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub blue_key: String,
    pub on_board: bool,
}

/// Live state pushed to every connected phone via SSE and `GET /api/state`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneSnapshot {
    /// Immutable mat data never goes out with the score stream. Only the
    /// call-sheet role receives a revision to refresh its selected bracket.
    #[serde(skip)]
    pub mat_brackets: Option<champ_mat::views::MatBrackets>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bracket_revision: Option<u64>,
    /// Stable through pauses, round changes and multiple performances of a bout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bout_id: Option<String>,
    pub attempt: Option<u64>,
    /// Private seat generations. Each phone receives just its own in `attempt`.
    #[serde(skip)]
    pub judge_attempts: [Option<u64>; 5],
    /// Mat-side scoring gate. Timekeeper controls have their own rules.
    pub judge_locked: bool,
    pub mat: Option<u16>,
    pub tournament: String,
    pub device_kind: Option<DeviceKind>,
    pub hybrid_judges: [JudgeSource; 5],
    pub board: Option<BoardView>,
    pub bout_on_board: bool,
    pub call_sheet: Vec<PhoneCallEntry>,
    pub bracket: Option<PhoneBracket>,
    pub athletes: Vec<PhoneAthleteInfo>,
    pub attendance: BTreeMap<String, AttendanceStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attendance_revisions: Option<BTreeMap<String, u64>>,
}

impl PhoneSnapshot {
    pub fn observe_bout(&mut self, view: &OperatorView) {
        self.mat_brackets = Some(view.mat_brackets.clone());
        self.bout_id = view
            .bout
            .as_ref()
            .filter(|bout| bout.on_board)
            .map(|bout| format!("{}:{}", bout.division.0, bout.number));
        self.bout_on_board = self.bout_id.is_some();
        self.attempt = view.phone_attempt;
        self.judge_attempts = view.judge_attempts;
        self.judge_locked = view.judge_locked;
    }

    fn attempt_for(&self, role: PhoneRole) -> Option<u64> {
        match role {
            PhoneRole::Judge { judge } => self.judge_attempts[judge.index()].or(self.attempt),
            _ => self.attempt,
        }
    }
}

/// Connection health of one active phone seat, displayed on the operator's screen.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneSeatInfo {
    pub role: PhoneRole,
    pub label: String,
    pub online: bool,
    pub last_seen_ms: u64,
    pub rtt_ms: Option<u32>,
    pub battery_pct: Option<u8>,
    pub last_press_ms: Option<u64>,
    /// Only unique presses committed by the mat, over the current connection.
    pub accepted_presses: u64,
    /// Mat refusals count requests, not inferred physical taps.
    pub refused_requests: u64,
    pub unconfirmed_presses: u64,
}

/// Public info returned to a phone before joining (`GET /api/info`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicMatInfo {
    pub mat: Option<u16>,
    pub tournament: String,
    pub locked: bool,
    pub allow_timekeeper: bool,
    pub device_kind: Option<DeviceKind>,
    pub occupied_judges: Vec<JudgeId>,
    pub timekeeper_occupied: bool,
    pub hybrid_judges: [JudgeSource; 5],
}

/// Full operator status of the phone server (`PhoneRemotesPanel`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneServerStatus {
    pub running: bool,
    pub port: u16,
    pub url: String,
    pub addresses: Vec<String>,
    pub qr_svg: String,
    pub pin: String,
    pub viewer_pin: String,
    pub locked: bool,
    pub allow_timekeeper: bool,
    pub auto_hybrid: bool,
    pub seats: Vec<PhoneSeatInfo>,
    pub call_sheet_viewers: usize,
    pub attendance_details: Vec<AttendanceDetail>,
    pub attendance: BTreeMap<String, AttendanceStatus>,
}

#[derive(Debug)]
struct ActiveSeat {
    owner: std::sync::Arc<()>,
    token: String,
    label: String,
    last_seen: Instant,
    rtt_ms: Option<u32>,
    battery_pct: Option<u8>,
    last_press: Option<Instant>,
    accepted_presses: u64,
    refused_requests: u64,
    unconfirmed_presses: u64,
    // A replay must match the original action, even after the clock changes attempt.
    presses: BTreeMap<(u64, u64), RecordedPress>,
}

#[derive(Debug)]
struct RecordedPress {
    input: Input,
    state: PressState,
}

#[derive(Debug, PartialEq, Eq)]
enum PressState {
    Pending,
    Committed,
    Unconfirmed,
}

impl ActiveSeat {
    fn new(token: String, label: String, now: Instant) -> Self {
        Self {
            owner: std::sync::Arc::new(()),
            token,
            label,
            last_seen: now,
            rtt_ms: None,
            battery_pct: None,
            last_press: None,
            accepted_presses: 0,
            refused_requests: 0,
            unconfirmed_presses: 0,
            presses: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttendanceDetail {
    pub key: String,
    pub name: String,
    pub category: String,
    pub status: AttendanceStatus,
    pub changed_ms: u64,
    pub revision: u64,
}

/// Owned by the desktop tournament session, shared across phone server restarts.
/// Only an entry in the published roster can allocate a mark.
#[derive(Debug, Default, Clone)]
pub struct AttendanceBook {
    marks: std::sync::Arc<std::sync::Mutex<BTreeMap<String, Mark>>>,
    database: Option<(std::path::PathBuf, Option<u16>)>,
    pub scope: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttendanceView {
    pub scope: u64,
    pub attendance: BTreeMap<String, AttendanceStatus>,
    pub revisions: BTreeMap<String, u64>,
}

fn next_revision(previous: u64) -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_max(previous.saturating_add(1), Ordering::Relaxed);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl AttendanceBook {
    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Mark>> {
        self.marks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn tournament(path: &std::path::Path, mat: Option<u16>) -> Self {
        Self {
            database: Some((path.to_owned(), mat)),
            scope: next_revision(0),
            ..Default::default()
        }
    }

    pub fn renew_scope(&mut self) {
        self.scope = next_revision(self.scope);
    }

    /// Called only when the roster changes, never for individual score frames.
    pub fn refresh(&self) {
        let Some((path, mat)) = &self.database else {
            return;
        };
        let mut book = self.lock();
        match champ_store::attendance::load(path, *mat) {
            Ok(rows) => {
                *book = rows
                    .into_iter()
                    .map(|m| (format!("{}:{}", m.division, m.entry), m))
                    .collect()
            }
            Err(error) => tracing::warn!(%error, "could not reload call-sheet marks"),
        }
    }

    pub fn view(&self, snapshot: &PhoneSnapshot) -> AttendanceView {
        let book = self.lock();
        let mut attendance = BTreeMap::new();
        let mut revisions = BTreeMap::new();
        for (key, mark) in book.iter() {
            if identity(snapshot, key) != Some((mark.participant, mark.team)) {
                continue;
            }
            if let Some(status) = mark.status {
                attendance.insert(key.clone(), status);
            }
            revisions.insert(key.clone(), mark.revision);
        }
        AttendanceView {
            scope: self.scope,
            attendance,
            revisions,
        }
    }

    pub fn change(
        &self,
        snapshot: &PhoneSnapshot,
        key: &str,
        status: Option<AttendanceStatus>,
        expected: Option<u64>,
    ) -> PressCheck {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return PressCheck::Forbidden("bad_request");
        }
        let Some((participant, team)) = identity(snapshot, key) else {
            return PressCheck::Forbidden("unknown_athlete");
        };
        let mut book = self.lock();
        let previous = book
            .get(key)
            .filter(|m| m.participant == participant && m.team == team);
        let current = previous.map_or(0, |row| row.revision);
        if expected.is_some() && previous.and_then(|m| m.status) == status {
            return PressCheck::Duplicate;
        }
        if expected.is_some_and(|r| r != current) {
            return PressCheck::StaleAttempt;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let (division, entry) = ids(key).unwrap_or_default();
        let mark = Mark {
            division,
            entry,
            participant,
            team,
            status,
            revision: next_revision(current),
            changed_ms: u64::try_from(now.as_millis()).unwrap_or_default(),
        };
        if let Some((path, mat)) = &self.database {
            match champ_store::attendance::update(path, *mat, mark.clone(), current) {
                Ok(Some(_)) => (),
                Ok(None) => return PressCheck::StaleAttempt,
                Err(error) => {
                    tracing::warn!(%error, division, entry, "call-sheet mark not saved");
                    return PressCheck::Forbidden("attendance_not_saved");
                }
            }
        }
        tracing::info!(
            division,
            entry,
            ?status,
            revision = mark.revision,
            "call-sheet mark updated"
        );
        book.insert(key.to_owned(), mark);
        PressCheck::Accepted {
            role: PhoneRole::CallSheet,
        }
    }
}

fn ids(key: &str) -> Option<(i64, i64)> {
    let (a, b) = key.split_once(':')?;
    let pair = (a.parse().ok()?, b.parse().ok()?);
    (format!("{}:{}", pair.0, pair.1) == key).then_some(pair)
}

fn identity(snapshot: &PhoneSnapshot, key: &str) -> Option<(i64, bool)> {
    if let Some(directory) = &snapshot.mat_brackets {
        let (division, entry) = ids(key)?;
        return directory.attendance_identity(division, entry);
    }
    snapshot
        .athletes
        .iter()
        .find(|a| a.key == key)
        .map(|a| (0, a.team))
}

#[derive(Debug)]
pub struct Registry {
    pub pin: String,
    pub viewer_pin: String,
    pub locked: bool,
    pub allow_timekeeper: bool,
    pub auto_hybrid: bool,
    pub snapshot: PhoneSnapshot,
    pub version: u64,
    seats: BTreeMap<PhoneRole, ActiveSeat>,
    call_sheet_sessions: BTreeMap<String, Instant>,
    call_viewers: BTreeMap<String, Instant>,
    pub(crate) book: AttendanceBook,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinError {
    BadPin,
    Locked,
    SeatOccupied,
    ViewerLimitReached,
    TimekeeperDisabled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PressCheck {
    Accepted { role: PhoneRole },
    Duplicate,
    Unauthorized,
    StaleAttempt,
    Forbidden(&'static str),
}

impl Registry {
    pub(crate) fn snapshot_for(&self, role: PhoneRole) -> PhoneSnapshot {
        let mut state = self.snapshot.clone();
        state.attempt = self.snapshot.attempt_for(role);
        if role != PhoneRole::CallSheet {
            state.bracket_revision = None;
            state.attendance_revisions = None;
            state
                .attendance
                .retain(|key, _| state.athletes.iter().any(|a| a.key == *key));
        }
        state
    }

    pub fn new() -> Result<Self, String> {
        let (pin, viewer_pin) = generate_pins()?;
        Ok(Self {
            pin,
            viewer_pin,
            book: AttendanceBook::default(),
            locked: false,
            allow_timekeeper: true,
            auto_hybrid: true,
            snapshot: PhoneSnapshot::default(),
            version: 1,
            seats: BTreeMap::new(),
            call_sheet_sessions: BTreeMap::new(),
            call_viewers: BTreeMap::new(),
        })
    }

    pub fn regenerate_pin(&mut self) -> Result<String, String> {
        (self.pin, self.viewer_pin) = generate_pins()?;
        self.version += 1;
        Ok(self.pin.clone())
    }

    pub fn prune_expired(&mut self, now: Instant) {
        self.call_viewers
            .retain(|_, seen| now.saturating_duration_since(*seen) < SEAT_EXPIRE_AFTER);
    }

    pub fn public_info(&self, now: Instant) -> PublicMatInfo {
        let occupied_judges = JudgeId::ALL
            .into_iter()
            .filter(|&judge| {
                self.seats
                    .get(&PhoneRole::Judge { judge })
                    .is_some_and(|s| now.saturating_duration_since(s.last_seen) < SEAT_EXPIRE_AFTER)
            })
            .collect();
        let timekeeper_occupied = self
            .seats
            .get(&PhoneRole::Timekeeper)
            .is_some_and(|s| now.saturating_duration_since(s.last_seen) < SEAT_EXPIRE_AFTER);
        PublicMatInfo {
            mat: self.snapshot.mat,
            tournament: self.snapshot.tournament.clone(),
            locked: self.locked,
            allow_timekeeper: self.allow_timekeeper,
            device_kind: self.snapshot.device_kind,
            occupied_judges,
            timekeeper_occupied,
            hybrid_judges: self.snapshot.hybrid_judges,
        }
    }

    /// Reconnects a phone holding a live session token without requiring the current PIN
    /// (so regenerating PIN or temporary IP lockouts do not break active seats on F5/reload).
    pub fn reconnect(
        &mut self,
        role: PhoneRole,
        existing_token: &str,
        now: Instant,
    ) -> Option<Result<(String, bool), JoinError>> {
        self.prune_expired(now);
        if role == PhoneRole::Timekeeper && !self.allow_timekeeper {
            return Some(Err(JoinError::TimekeeperDisabled));
        }
        if role == PhoneRole::CallSheet {
            if let Some(seen) = self.call_sheet_sessions.get_mut(existing_token) {
                *seen = now;
                return Some(Ok((existing_token.to_string(), false)));
            }
            return None;
        }
        if role == PhoneRole::Viewer {
            if let Some(seen) = self.call_viewers.get_mut(existing_token) {
                *seen = now;
                return Some(Ok((existing_token.to_string(), false)));
            }
            return None;
        }
        let existing = self.seats.get_mut(&role)?;
        if ct_eq(existing_token, &existing.token) {
            existing.last_seen = now;
            self.version += 1;
            return Some(Ok((existing.token.clone(), false)));
        }
        None
    }

    pub fn join(
        &mut self,
        pin: &str,
        role: PhoneRole,
        label: Option<String>,
        existing_token: Option<&str>,
        now: Instant,
    ) -> Result<(String, bool), JoinError> {
        self.prune_expired(now);
        let required = if role == PhoneRole::Viewer {
            &self.viewer_pin
        } else {
            &self.pin
        };
        if !ct_eq(pin.trim(), required) {
            return Err(JoinError::BadPin);
        }
        if role == PhoneRole::Timekeeper && !self.allow_timekeeper {
            return Err(JoinError::TimekeeperDisabled);
        }
        if role == PhoneRole::CallSheet {
            if let Some(tok) = existing_token.filter(|t| self.call_sheet_sessions.contains_key(*t))
            {
                self.call_sheet_sessions.insert(tok.to_string(), now);
                return Ok((tok.to_string(), false));
            }
            if self.locked {
                return Err(JoinError::Locked);
            }
            let tok = generate_token().unwrap_or_else(|_| format!("callsheet-{}", self.version));
            self.call_sheet_sessions.insert(tok.clone(), now);
            self.version += 1;
            return Ok((tok, false));
        }
        if role == PhoneRole::Viewer {
            if let Some(tok) = existing_token.filter(|t| self.call_viewers.contains_key(*t)) {
                self.call_viewers.insert(tok.to_string(), now);
                return Ok((tok.to_string(), false));
            }
            if self.locked {
                return Err(JoinError::Locked);
            }
            if self.call_viewers.len() >= MAX_CALL_VIEWERS {
                return Err(JoinError::ViewerLimitReached);
            }
            let tok = generate_token().unwrap_or_else(|_| format!("viewer-{}", self.version));
            self.call_viewers.insert(tok.clone(), now);
            self.version += 1;
            return Ok((tok, false));
        }

        // Reconnect with existing token even when locked.
        if let Some(existing) = self.seats.get_mut(&role) {
            if existing_token.is_some_and(|t| ct_eq(t, &existing.token)) {
                existing.last_seen = now;
                self.version += 1;
                return Ok((existing.token.clone(), false));
            }
            if now.saturating_duration_since(existing.last_seen) < SEAT_EXPIRE_AFTER {
                return Err(JoinError::SeatOccupied);
            }
        }
        if self.locked {
            return Err(JoinError::Locked);
        }

        let token = generate_token().unwrap_or_else(|_| format!("seat-{}", self.version));
        let clean_label = label
            .map(|s| s.trim().chars().take(32).collect::<String>())
            .filter(|s| !s.is_empty())
            .unwrap_or_default();
        self.seats
            .insert(role, ActiveSeat::new(token.clone(), clean_label, now));
        self.version += 1;
        let should_enable_hybrid = self.auto_hybrid
            && self.snapshot.device_kind == Some(DeviceKind::Hardware)
            && matches!(role, PhoneRole::Judge { .. });
        Ok((token, should_enable_hybrid))
    }

    pub fn leave(&mut self, token: &str) -> Option<PhoneRole> {
        if self.call_sheet_sessions.remove(token).is_some() {
            self.version += 1;
            return Some(PhoneRole::CallSheet);
        }
        if self.call_viewers.remove(token).is_some() {
            self.version += 1;
            return Some(PhoneRole::Viewer);
        }
        let role = self
            .seats
            .iter()
            .find(|(_, seat)| ct_eq(&seat.token, token))
            .map(|(role, _)| *role)?;
        self.seats.remove(&role);
        self.version += 1;
        Some(role)
    }

    pub fn kick(&mut self, role: PhoneRole) -> bool {
        let removed = match role {
            PhoneRole::CallSheet => {
                let had = !self.call_sheet_sessions.is_empty();
                self.call_sheet_sessions.clear();
                had
            }
            PhoneRole::Viewer => {
                let had = !self.call_viewers.is_empty();
                self.call_viewers.clear();
                had
            }
            _ => self.seats.remove(&role).is_some(),
        };
        if removed {
            self.version += 1;
        }
        removed
    }

    pub fn heartbeat(
        &mut self,
        token: &str,
        rtt_ms: Option<u32>,
        battery_pct: Option<u8>,
        now: Instant,
    ) -> bool {
        if let Some(seen) = self.call_sheet_sessions.get_mut(token) {
            *seen = now;
            return true;
        }
        if let Some(seen) = self.call_viewers.get_mut(token) {
            *seen = now;
            return true;
        }
        if let Some(seat) = self.seats.values_mut().find(|s| ct_eq(&s.token, token)) {
            seat.last_seen = now;
            if rtt_ms.is_some() {
                seat.rtt_ms = rtt_ms;
            }
            if battery_pct.is_some() {
                seat.battery_pct = battery_pct;
            }
            return true;
        }
        false
    }

    pub fn role_of(&self, token: &str) -> Option<PhoneRole> {
        if self.call_sheet_sessions.contains_key(token) {
            return Some(PhoneRole::CallSheet);
        }
        if self.call_viewers.contains_key(token) {
            return Some(PhoneRole::Viewer);
        }
        self.seats
            .iter()
            .find(|(_, seat)| ct_eq(&seat.token, token))
            .map(|(role, _)| *role)
    }

    pub(crate) fn press_seat(&self, role: PhoneRole) -> Option<champ_mat::PhoneSeat> {
        self.seats
            .get(&role)
            .map(|seat| champ_mat::PhoneSeat::from_owner(&seat.owner))
    }

    pub fn authorize_press(
        &mut self,
        token: &str,
        attempt: u64,
        seq: u64,
        input: &Input,
        now: Instant,
    ) -> PressCheck {
        let allow_tk = self.allow_timekeeper;
        let device_kind = self.snapshot.device_kind;
        let Some((&role, seat)) = self.seats.iter_mut().find(|(_, s)| ct_eq(&s.token, token))
        else {
            return PressCheck::Unauthorized;
        };
        seat.last_seen = now;
        match role {
            PhoneRole::Judge { judge } => match input {
                Input::Judge { judge: target, .. } if *target == judge => {}
                _ => return PressCheck::Forbidden("judge_seat_mismatch"),
            },
            PhoneRole::Timekeeper => match input {
                Input::Timekeeper(_) | Input::Penalty { .. } => {}
                _ => return PressCheck::Forbidden("timekeeper_input_only"),
            },
            PhoneRole::CallSheet | PhoneRole::Viewer => {
                return PressCheck::Forbidden("read_only_role")
            }
        }
        let key = (attempt, seq);
        if let Some(record) = seat.presses.get(&key) {
            return if record.input != *input {
                PressCheck::Forbidden("press_conflict")
            } else if record.state == PressState::Committed {
                PressCheck::Duplicate
            } else if record.state == PressState::Unconfirmed {
                PressCheck::Forbidden("press_uncertain")
            } else {
                PressCheck::Forbidden("press_pending")
            };
        }
        // Acknowledge earlier commands even if the operator has since changed the clock source.
        // New commands still require the current permission and a software clock.
        if role == PhoneRole::Timekeeper {
            if !allow_tk {
                return PressCheck::Forbidden("timekeeper_disabled");
            }
            if device_kind == Some(DeviceKind::Hardware) {
                return PressCheck::Forbidden("rachok_controls_timer");
            }
        }
        if self.snapshot.attempt_for(role) != Some(attempt) {
            return PressCheck::StaleAttempt;
        }
        if seat.presses.len() >= MAX_SESSION_PRESSES {
            return PressCheck::Forbidden("session_full");
        }
        seat.presses.insert(
            key,
            RecordedPress {
                input: input.clone(),
                state: PressState::Pending,
            },
        );
        PressCheck::Accepted { role }
    }

    pub fn finish_press(&mut self, token: &str, attempt: u64, seq: u64, committed: bool) {
        if let Some(seat) = self.seats.values_mut().find(|s| ct_eq(&s.token, token)) {
            let key = (attempt, seq);
            let Some(record) = seat.presses.get_mut(&key) else {
                return;
            };
            if record.state != PressState::Pending {
                return;
            }
            if committed {
                record.state = PressState::Committed;
                seat.last_press = Some(Instant::now());
                seat.accepted_presses = seat.accepted_presses.saturating_add(1);
            } else {
                seat.refused_requests = seat.refused_requests.saturating_add(1);
                seat.presses.remove(&key);
            }
        }
    }

    /// A worker timeout does not establish whether the point was scored. Keep the sequence
    /// reserved so a delayed retry cannot dispatch it again or falsely mark it successful.
    pub(crate) fn unconfirmed_press(&mut self, token: &str, attempt: u64, seq: u64) {
        let Some(seat) = self.seats.values_mut().find(|s| ct_eq(&s.token, token)) else {
            return;
        };
        if let Some(record) = seat.presses.get_mut(&(attempt, seq)) {
            if record.state == PressState::Pending {
                record.state = PressState::Unconfirmed;
                seat.unconfirmed_presses = seat.unconfirmed_presses.saturating_add(1);
            }
        }
    }

    pub fn set_attendance(
        &mut self,
        token: &str,
        key: String,
        status: Option<AttendanceStatus>,
        now: Instant,
    ) -> PressCheck {
        self.set_attendance_checked(
            token,
            key,
            status,
            None,
            self.snapshot.bracket_revision,
            now,
        )
    }

    pub(crate) fn set_attendance_checked(
        &mut self,
        token: &str,
        key: String,
        status: Option<AttendanceStatus>,
        expected: Option<u64>,
        bracket_revision: Option<u64>,
        now: Instant,
    ) -> PressCheck {
        self.prune_expired(now);
        let Some(seen) = self.call_sheet_sessions.get_mut(token) else {
            if self.call_viewers.contains_key(token)
                || self.seats.values().any(|s| ct_eq(&s.token, token))
            {
                return PressCheck::Forbidden("read_only_role");
            }
            return PressCheck::Unauthorized;
        };
        *seen = now;
        let revision = if self.snapshot.mat_brackets.is_some() {
            if identity(&self.snapshot, key.trim()).is_none() {
                return PressCheck::Forbidden("unknown_athlete");
            }
            // Even the first mark (revision zero) can arrive after an entry
            // has been reassigned to a different athlete.
            if bracket_revision != self.snapshot.bracket_revision {
                return PressCheck::StaleAttempt;
            }
            Some(expected.unwrap_or_default())
        } else {
            expected
        };
        self.change_attendance(key.trim(), status, revision)
    }

    pub(crate) fn change_attendance(
        &mut self,
        key: &str,
        status: Option<AttendanceStatus>,
        expected: Option<u64>,
    ) -> PressCheck {
        let result = self.book.change(&self.snapshot, key, status, expected);
        if matches!(result, PressCheck::Accepted { .. }) {
            if let Some(mark) = self.book.lock().get(key) {
                if let Some(value) = mark.status {
                    self.snapshot.attendance.insert(key.to_owned(), value);
                } else {
                    self.snapshot.attendance.remove(key);
                }
                self.snapshot
                    .attendance_revisions
                    .get_or_insert_with(BTreeMap::new)
                    .insert(key.to_owned(), mark.revision);
            }
            self.version += 1;
        }
        result
    }

    pub fn seats_info(&self, now: Instant) -> Vec<PhoneSeatInfo> {
        self.seats
            .iter()
            .map(|(&role, seat)| {
                let age = now.saturating_duration_since(seat.last_seen);
                PhoneSeatInfo {
                    role,
                    label: seat.label.clone(),
                    online: age < SEAT_STALE_AFTER,
                    accepted_presses: seat.accepted_presses,
                    refused_requests: seat.refused_requests,
                    unconfirmed_presses: seat.unconfirmed_presses,
                    last_seen_ms: u64::try_from(age.as_millis()).unwrap_or(u64::MAX),
                    rtt_ms: seat.rtt_ms,
                    battery_pct: seat.battery_pct,
                    last_press_ms: seat.last_press.map(|t| {
                        u64::try_from(now.saturating_duration_since(t).as_millis())
                            .unwrap_or(u64::MAX)
                    }),
                }
            })
            .collect()
    }

    pub fn call_viewer_count(&self, now: Instant) -> usize {
        self.call_sheet_sessions
            .values()
            .chain(self.call_viewers.values())
            .filter(|&&seen| now.saturating_duration_since(seen) < SEAT_STALE_AFTER)
            .count()
    }
}

fn generate_pins() -> Result<(String, String), String> {
    let pin = generate_pin()?;
    loop {
        let viewer = generate_pin()?;
        if viewer != pin {
            return Ok((pin, viewer));
        }
    }
}

fn generate_pin() -> Result<String, String> {
    const LIMIT: u32 = 10_000;
    loop {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
        let val = u32::from_le_bytes(bytes);
        if val < u32::MAX / LIMIT * LIMIT {
            return Ok(format!("{:04}", val % LIMIT));
        }
    }
}

fn generate_token() -> Result<String, String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let mut out = String::with_capacity(48);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_keeps_press_ownership_but_replacing_an_expired_seat_does_not() {
        let mut reg = Registry::new().unwrap();
        let role = PhoneRole::Judge {
            judge: JudgeId::ALL[4],
        };
        let pin = reg.pin.clone();
        let now = Instant::now();
        let (token, _) = reg.join(&pin, role, None, None, now).unwrap();
        let original = reg.press_seat(role).unwrap();
        let later = now + SEAT_EXPIRE_AFTER;
        reg.reconnect(role, &token, later).unwrap().unwrap();
        assert_eq!(reg.press_seat(role).unwrap(), original);
        reg.join(&pin, role, None, None, later + SEAT_EXPIRE_AFTER)
            .unwrap();
        assert_ne!(reg.press_seat(role).unwrap(), original);
    }
}
