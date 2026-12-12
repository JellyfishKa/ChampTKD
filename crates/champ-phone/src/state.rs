//! Seat registry, PIN auth, idempotent `seq` deduplication, and live state snapshots for phone
//! controllers.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use champ_bout::{DeviceKind, Input, JudgeId, Side};
use champ_mat::{BoardView, JudgeSource};
use serde::{Deserialize, Serialize};

const MAX_RECENT_SEQS: usize = 64;
const MAX_CALL_VIEWERS: usize = 64;
const SEAT_STALE_AFTER: Duration = Duration::from_secs(12);
const SEAT_EXPIRE_AFTER: Duration = Duration::from_secs(120);
const MAX_ATTENDANCE_ENTRIES: usize = 512;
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
}

/// Live marshalling status for an athlete or team entry, controlled by `CallSheet` phones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AttendanceStatus {
    Called,
    Present,
    Absent,
}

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
    pub locked: bool,
    pub allow_timekeeper: bool,
    pub auto_hybrid: bool,
    pub seats: Vec<PhoneSeatInfo>,
    pub call_sheet_viewers: usize,
    pub attendance: BTreeMap<String, AttendanceStatus>,
}

#[derive(Debug)]
struct ActiveSeat {
    token: String,
    label: String,
    last_seen: Instant,
    rtt_ms: Option<u32>,
    battery_pct: Option<u8>,
    last_press: Option<Instant>,
    recent_seqs: VecDeque<u64>,
}

impl ActiveSeat {
    fn new(token: String, label: String, now: Instant) -> Self {
        Self {
            token,
            label,
            last_seen: now,
            rtt_ms: None,
            battery_pct: None,
            last_press: None,
            recent_seqs: VecDeque::with_capacity(MAX_RECENT_SEQS),
        }
    }

    fn record_seq(&mut self, seq: u64) -> bool {
        if self.recent_seqs.contains(&seq) {
            return false;
        }
        if self.recent_seqs.len() == MAX_RECENT_SEQS {
            self.recent_seqs.pop_front();
        }
        self.recent_seqs.push_back(seq);
        true
    }
}

#[derive(Debug)]
pub struct Registry {
    pub pin: String,
    pub locked: bool,
    pub allow_timekeeper: bool,
    pub auto_hybrid: bool,
    pub snapshot: PhoneSnapshot,
    pub version: u64,
    seats: BTreeMap<PhoneRole, ActiveSeat>,
    /// Multiple read-only call-sheet phones may connect concurrently.
    call_viewers: BTreeMap<String, Instant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinError {
    BadPin,
    Locked,
    SeatOccupied,
    TimekeeperDisabled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PressCheck {
    Accepted { role: PhoneRole },
    Duplicate,
    Unauthorized,
    Forbidden(&'static str),
}

impl Registry {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            pin: generate_pin()?,
            locked: false,
            allow_timekeeper: true,
            auto_hybrid: true,
            snapshot: PhoneSnapshot::default(),
            version: 1,
            seats: BTreeMap::new(),
            call_viewers: BTreeMap::new(),
        })
    }

    pub fn regenerate_pin(&mut self) -> Result<String, String> {
        self.pin = generate_pin()?;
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
            if self.call_viewers.contains_key(existing_token) {
                self.call_viewers.insert(existing_token.to_string(), now);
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
        if !ct_eq(pin.trim(), &self.pin) {
            return Err(JoinError::BadPin);
        }
        if role == PhoneRole::Timekeeper && !self.allow_timekeeper {
            return Err(JoinError::TimekeeperDisabled);
        }
        if role == PhoneRole::CallSheet {
            if let Some(tok) = existing_token.filter(|t| self.call_viewers.contains_key(*t)) {
                self.call_viewers.insert(tok.to_string(), now);
                return Ok((tok.to_string(), false));
            }
            if self.locked {
                return Err(JoinError::Locked);
            }
            if self.call_viewers.len() >= MAX_CALL_VIEWERS {
                return Err(JoinError::SeatOccupied);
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
        if self.call_viewers.remove(token).is_some() {
            self.version += 1;
            return Some(PhoneRole::CallSheet);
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
        let removed = if role == PhoneRole::CallSheet {
            let had = !self.call_viewers.is_empty();
            self.call_viewers.clear();
            had
        } else {
            self.seats.remove(&role).is_some()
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
        if self.call_viewers.contains_key(token) {
            return Some(PhoneRole::CallSheet);
        }
        self.seats
            .iter()
            .find(|(_, seat)| ct_eq(&seat.token, token))
            .map(|(role, _)| *role)
    }

    pub fn authorize_press(
        &mut self,
        token: &str,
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
            PhoneRole::Timekeeper => {
                if !allow_tk {
                    return PressCheck::Forbidden("timekeeper_disabled");
                }
                if device_kind == Some(DeviceKind::Hardware) {
                    return PressCheck::Forbidden("rachok_controls_timer");
                }
                match input {
                    Input::Timekeeper(_) | Input::Penalty { .. } => {}
                    _ => return PressCheck::Forbidden("timekeeper_input_only"),
                }
            }
            PhoneRole::CallSheet => return PressCheck::Forbidden("read_only_role"),
        }
        if !seat.record_seq(seq) {
            return PressCheck::Duplicate;
        }
        seat.last_press = Some(now);
        PressCheck::Accepted { role }
    }

    /// Removes a previously recorded `seq` when the mat failed to execute the press, so a client
    /// retry can be delivered instead of being silently treated as a duplicate.
    pub fn rollback_press_seq(&mut self, token: &str, seq: u64) {
        if let Some(seat) = self.seats.values_mut().find(|s| ct_eq(&s.token, token)) {
            seat.recent_seqs.retain(|&seen| seen != seq);
        }
    }

    pub fn set_attendance(
        &mut self,
        token: &str,
        key: String,
        status: Option<AttendanceStatus>,
        now: Instant,
    ) -> PressCheck {
        let Some(seen) = self.call_viewers.get_mut(token) else {
            if self.seats.values().any(|s| ct_eq(&s.token, token)) {
                return PressCheck::Forbidden("read_only_role");
            }
            return PressCheck::Unauthorized;
        };
        *seen = now;
        let trimmed = key.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_KEY_BYTES {
            return PressCheck::Forbidden("bad_request");
        }
        if let Some(value) = status {
            if !self.snapshot.attendance.contains_key(trimmed)
                && self.snapshot.attendance.len() >= MAX_ATTENDANCE_ENTRIES
            {
                if let Some(first_key) = self.snapshot.attendance.keys().next().cloned() {
                    self.snapshot.attendance.remove(&first_key);
                }
            }
            self.snapshot.attendance.insert(trimmed.to_string(), value);
        } else {
            self.snapshot.attendance.remove(trimmed);
        }
        self.version += 1;
        PressCheck::Accepted {
            role: PhoneRole::CallSheet,
        }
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
        self.call_viewers
            .values()
            .filter(|&&seen| now.saturating_duration_since(seen) < SEAT_STALE_AFTER)
            .count()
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
