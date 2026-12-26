//! Lightweight multi-threaded HTTP/1.1 + Server-Sent Events (SSE) server for mobile judge
//! controllers over local Wi-Fi, with zero external web-server dependencies.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use champ_bout::Input;
use champ_mat::{JudgeSource, MatCommand};
use serde::{Deserialize, Serialize};

use crate::qr;
use crate::state::{
    AttendanceStatus, JoinError, PhoneRole, PhoneServerStatus, PhoneSnapshot, PressCheck, Registry,
};

pub const DEFAULT_PORT: u16 = 47832;
const MAX_BODY: usize = 64 * 1024;
const MAX_HEADER_LINE: usize = 4 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_ACTIVE_CONNS: usize = 96;
const MAX_CONNS_PER_IP: usize = 16;
const PIN_MAX_FAILURES: u32 = 5;
const PIN_LOCKOUT: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const SSE_KEEPALIVE: Duration = Duration::from_secs(5);

/// Loads static PWA assets (`judge.html`, `assets/...`) for the phone browser.
pub type AssetLoader = Arc<dyn Fn(&str) -> Option<(Vec<u8>, &'static str)> + Send + Sync>;

/// Dispatches authorized `MatCommand`s (`Press`, `SetJudgeSource`) straight into the mat session.
pub type CommandSink = Arc<dyn Fn(MatCommand) -> Result<(), String> + Send + Sync>;

/// The desktop command sink may return arbitrary internal errors. Only return
/// and log public reason codes. In particular never log a body or a token.
fn phone_error(message: &str) -> &str {
    match message {
        "press_uncertain" => "press_uncertain",
        "stale_attempt"
        | "seat_released"
        | "no_bout"
        | "scoring_paused"
        | "round_break"
        | "bout_finished"
        | "awaiting_decision"
        | "panel_disconnected"
        | "panel_restarted"
        | "journal_unavailable"
        | "panel_no_frame"
        | "wrong_mode"
        | "panel_not_ready"
        | "extra_timer_active"
        | "clock_stopped"
        | "tul_finished"
        | "tul_saved"
        | "judge_not_phone"
        | "rachok_controls_timer"
        | "wrong_phase"
        | "wrong_rules"
        | "cancelled_by_rules"
        | "nothing_to_cancel"
        | "score_limit"
        | "timer_exhausted"
        | "bad_value"
        | "no_phone_deduction"
        | "judge_not_voting" => message,
        _ => "mat_refused",
    }
}

struct PinAttemptState {
    failures: u32,
    locked_until: Option<Instant>,
}

struct Shared {
    attendance_changed: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
    registry: Mutex<Registry>,
    changed: Condvar,
    assets: AssetLoader,
    commands: CommandSink,
    stopping: AtomicBool,
    active_conns: AtomicUsize,
    conns_by_ip: Mutex<HashMap<IpAddr, usize>>,
    pin_failures: Mutex<HashMap<IpAddr, PinAttemptState>>,
}

impl Shared {
    fn lock_registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn notify_all(&self) {
        self.changed.notify_all();
    }

    // The mat worker may publish a snapshot while handling a command. Never
    // hold the registry lock across that callback or wait for TCP on shutdown.
    fn dispatch(&self, command: MatCommand) -> Result<(), String> {
        if self.stopping.load(Ordering::Acquire) {
            return Err("seat_released".into());
        }
        (self.commands)(command)
    }

    fn submit_attendance(&self, body: AttendanceBody) -> PressCheck {
        let mut registry = self.lock_registry();
        if self.stopping.load(Ordering::Acquire) {
            return PressCheck::Unauthorized;
        }
        registry.set_attendance_checked(
            &body.token,
            body.key,
            body.status,
            body.revision,
            body.bracket_revision,
            Instant::now(),
        )
    }

    fn try_acquire_ip(&self, ip: IpAddr) -> bool {
        let mut map = self
            .conns_by_ip
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let count = map.entry(ip).or_insert(0);
        if *count >= MAX_CONNS_PER_IP {
            return false;
        }
        *count += 1;
        true
    }

    fn release_ip(&self, ip: IpAddr) {
        let mut map = self
            .conns_by_ip
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = map.get_mut(&ip) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                map.remove(&ip);
            }
        }
    }

    fn is_pin_locked(&self, ip: IpAddr, now: Instant) -> bool {
        let mut map = self
            .pin_failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(st) = map.get_mut(&ip) {
            if let Some(until) = st.locked_until {
                if now < until {
                    return true;
                }
                st.locked_until = None;
                st.failures = 0;
            }
        }
        false
    }

    fn record_pin_failure(&self, ip: IpAddr, now: Instant) {
        let mut map = self
            .pin_failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if map.len() > 256 {
            map.retain(|_, v| v.locked_until.is_some_and(|u| u > now));
        }
        let st = map.entry(ip).or_insert(PinAttemptState {
            failures: 0,
            locked_until: None,
        });
        st.failures = st.failures.saturating_add(1);
        if st.failures >= PIN_MAX_FAILURES {
            st.locked_until = Some(now + PIN_LOCKOUT);
        }
    }

    fn clear_pin_failures(&self, ip: IpAddr) {
        self.pin_failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&ip);
    }
}

/// A running local HTTP + SSE server serving the mobile judge PWA and routing taps into a mat.
pub struct PhoneServer {
    port: u16,
    advertised_ip: IpAddr,
    addresses: Vec<String>,
    shared: Arc<Shared>,
    accept_thread: Option<JoinHandle<()>>,
}

impl PhoneServer {
    /// Starts listening on `bind_addr` (pass `0.0.0.0:47832` in production or `127.0.0.1:0` in
    /// tests). If `DEFAULT_PORT` is busy when binding `0.0.0.0`, falls back to an OS-assigned port.
    pub fn start(
        bind_addr: SocketAddr,
        advertised_ip: IpAddr,
        addresses: Vec<String>,
        assets: AssetLoader,
        commands: CommandSink,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(bind_addr)
            .or_else(|err| {
                if bind_addr.port() == DEFAULT_PORT {
                    TcpListener::bind(SocketAddr::new(bind_addr.ip(), 0))
                } else {
                    Err(err)
                }
            })
            .map_err(|e| format!("cannot bind phone server: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;

        let shared = Arc::new(Shared {
            attendance_changed: std::sync::OnceLock::new(),
            registry: Mutex::new(Registry::new()?),
            changed: Condvar::new(),
            assets,
            commands,
            stopping: AtomicBool::new(false),
            active_conns: AtomicUsize::new(0),
            conns_by_ip: Mutex::new(HashMap::new()),
            pin_failures: Mutex::new(HashMap::new()),
        });
        let accept_shared = shared.clone();
        let accept_thread = thread::Builder::new()
            .name("champ-phone-http".into())
            .spawn(move || accept_loop(listener, accept_shared))
            .map_err(|e| e.to_string())?;

        Ok(Self {
            port,
            advertised_ip,
            addresses,
            shared,
            accept_thread: Some(accept_thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn pin(&self) -> String {
        self.shared.lock_registry().pin.clone()
    }

    pub fn set_advertised_ip(&mut self, ip: IpAddr, addresses: Vec<String>) {
        self.advertised_ip = ip;
        self.addresses = addresses;
    }

    pub fn attach_attendance(&self, book: crate::state::AttendanceBook) {
        self.shared.lock_registry().book = book;
    }

    pub fn on_attendance(&self, notify: impl Fn() + Send + Sync + 'static) {
        let _ = self.shared.attendance_changed.set(Box::new(notify));
    }

    /// Operator only. A stale desktop row must never remove a newer phone edit.
    pub fn clear_attendance(&self, key: &str, revision: u64) -> bool {
        matches!(
            self.change_attendance(key, None, revision),
            PressCheck::Accepted { .. }
        )
    }

    pub fn change_attendance(
        &self,
        key: &str,
        status: Option<AttendanceStatus>,
        revision: u64,
    ) -> PressCheck {
        let outcome = self
            .shared
            .lock_registry()
            .change_attendance(key, status, Some(revision));
        if matches!(outcome, PressCheck::Accepted { .. }) {
            self.shared.notify_all();
            if let Some(notify) = self.shared.attendance_changed.get() {
                notify();
            }
        }
        outcome
    }

    pub fn publish_snapshot(&self, mut snapshot: PhoneSnapshot) {
        let mut reg = self.shared.lock_registry();
        snapshot.bracket_revision = snapshot.mat_brackets.as_ref().map(|_| {
            if reg.snapshot.mat_brackets == snapshot.mat_brackets {
                reg.snapshot.bracket_revision.unwrap_or(1)
            } else {
                reg.version.saturating_add(1)
            }
        });
        if reg.snapshot.mat_brackets != snapshot.mat_brackets
            || reg.snapshot.athletes != snapshot.athletes
            || reg.snapshot.attendance_revisions.is_none()
        {
            reg.book.refresh();
            let view = reg.book.view(&snapshot);
            snapshot.attendance = view.attendance;
            snapshot.attendance_revisions = Some(view.revisions);
        } else {
            snapshot.attendance.clone_from(&reg.snapshot.attendance);
            snapshot
                .attendance_revisions
                .clone_from(&reg.snapshot.attendance_revisions);
        }
        if reg.snapshot == snapshot {
            return;
        }
        reg.snapshot = snapshot;
        reg.version += 1;
        drop(reg);
        self.shared.notify_all();
    }

    pub fn set_locked(&self, locked: bool) {
        let mut reg = self.shared.lock_registry();
        reg.locked = locked;
        reg.version += 1;
        drop(reg);
        self.shared.notify_all();
    }

    pub fn set_allow_timekeeper(&self, allow: bool) {
        let mut reg = self.shared.lock_registry();
        reg.allow_timekeeper = allow;
        reg.version += 1;
        drop(reg);
        self.shared.notify_all();
    }

    pub fn set_auto_hybrid(&self, auto_hybrid: bool) {
        let mut reg = self.shared.lock_registry();
        reg.auto_hybrid = auto_hybrid;
        reg.version += 1;
        drop(reg);
        self.shared.notify_all();
    }

    pub fn kick_role(&self, role: PhoneRole) -> bool {
        let (removed, auto_hybrid) = {
            let mut reg = self.shared.lock_registry();
            let removed = reg.kick(role);
            (removed, reg.auto_hybrid)
        };
        if removed {
            if auto_hybrid {
                if let PhoneRole::Judge { judge } = role {
                    if (self.shared.commands)(MatCommand::PhoneDisconnected(Some(judge))).is_err() {
                        tracing::warn!(judge = judge.number(), "phone kicked, check judge source");
                    }
                }
            }
            self.shared.notify_all();
        }
        removed
    }

    pub fn regenerate_pin(&self) -> Result<String, String> {
        let pin = self.shared.lock_registry().regenerate_pin()?;
        self.shared.notify_all();
        Ok(pin)
    }

    pub fn status(&self) -> PhoneServerStatus {
        let now = Instant::now();
        let reg = self.shared.lock_registry();
        let url = format!(
            "http://{}:{}/?pin={}",
            self.advertised_ip, self.port, reg.pin
        );
        let qr_svg = qr::render_svg(&url).unwrap_or_default();
        let addresses = if self.addresses.is_empty() {
            vec![self.advertised_ip.to_string()]
        } else {
            self.addresses.clone()
        };
        let mut attendance_details: Vec<_> = {
            let book = reg.book.lock();
            reg.snapshot
                .athletes
                .iter()
                .filter_map(|a| {
                    let mark = book.get(&a.key)?;
                    Some(crate::state::AttendanceDetail {
                        key: a.key.clone(),
                        name: a.name.clone(),
                        category: reg
                            .snapshot
                            .bracket
                            .as_ref()
                            .map(|b| b.category.clone())
                            .unwrap_or_default(),
                        status: *reg.snapshot.attendance.get(&a.key)?,
                        revision: mark.revision,
                        changed_ms: mark.changed_ms,
                    })
                })
                .collect()
        };
        attendance_details.sort_by_key(|row| std::cmp::Reverse(row.revision));
        PhoneServerStatus {
            attendance_details,
            viewer_pin: reg.viewer_pin.clone(),
            running: !self.shared.stopping.load(Ordering::Acquire),
            port: self.port,
            url,
            addresses,
            qr_svg,
            pin: reg.pin.clone(),
            locked: reg.locked,
            allow_timekeeper: reg.allow_timekeeper,
            auto_hybrid: reg.auto_hybrid,
            seats: reg.seats_info(now),
            call_sheet_viewers: reg.call_viewer_count(now),
            attendance: reg
                .snapshot
                .attendance
                .iter()
                .filter(|(k, _)| reg.snapshot.athletes.iter().any(|a| &a.key == *k))
                .map(|(key, value)| (key.clone(), *value))
                .collect(),
        }
    }
}

impl Drop for PhoneServer {
    fn drop(&mut self) {
        // Accepted connections retain Shared while reading a request. Revoke
        // their seats here so even a queued PhonePress loses its weak owner.
        {
            let mut registry = self.shared.lock_registry();
            self.shared.stopping.store(true, Ordering::Release);
            registry.locked = true;
            for judge in champ_bout::JudgeId::ALL {
                registry.kick(PhoneRole::Judge { judge });
            }
            registry.kick(PhoneRole::Timekeeper);
            registry.kick(PhoneRole::CallSheet);
            registry.kick(PhoneRole::Viewer);
        }
        self.shared.notify_all();
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

struct ConnGuard {
    shared: Arc<Shared>,
    ip: IpAddr,
}
impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.shared.release_ip(self.ip);
        self.shared.active_conns.fetch_sub(1, Ordering::AcqRel);
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    while !shared.stopping.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, peer)) if is_lan_ip(peer.ip()) => {
                if shared.active_conns.fetch_add(1, Ordering::AcqRel) >= MAX_ACTIVE_CONNS {
                    shared.active_conns.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                if !shared.try_acquire_ip(peer.ip()) {
                    shared.active_conns.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let guard = ConnGuard {
                    shared: shared.clone(),
                    ip: peer.ip(),
                };
                let conn_shared = shared.clone();
                let peer_ip = peer.ip();
                let _ = thread::Builder::new()
                    .name("champ-phone-conn".into())
                    .spawn(move || {
                        let _guard = guard;
                        handle_connection(stream, conn_shared, peer_ip);
                    });
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(err) => {
                tracing::warn!("phone HTTP server stopped: {err}");
                break;
            }
        }
    }
}

fn is_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
    }
}

struct HttpRequest {
    method: String,
    path: String,
    query: String,
    body: Vec<u8>,
}

fn read_bounded_line<R: BufRead>(reader: &mut R, max_len: usize) -> io::Result<Option<String>> {
    let mut buf = Vec::with_capacity(128);
    let n = reader
        .by_ref()
        .take((max_len + 1) as u64)
        .read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "header line too large",
        ));
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid utf8 header"))
}

enum ReadError {
    Io,
    HeadersTooLarge,
    BodyTooLarge,
}

fn read_http_request(stream: &TcpStream) -> Result<Option<HttpRequest>, ReadError> {
    let mut reader = BufReader::new(stream);
    let Some(request_line) = read_bounded_line(&mut reader, MAX_HEADER_LINE).map_err(|e| {
        if e.kind() == io::ErrorKind::InvalidData {
            ReadError::HeadersTooLarge
        } else {
            ReadError::Io
        }
    })?
    else {
        return Ok(None);
    };
    let mut total_header_bytes = request_line.len();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or("/");
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };

    let mut content_length = 0usize;
    let mut header_count = 0usize;
    while let Some(line) = read_bounded_line(&mut reader, MAX_HEADER_LINE).map_err(|e| {
        if e.kind() == io::ErrorKind::InvalidData {
            ReadError::HeadersTooLarge
        } else {
            ReadError::Io
        }
    })? {
        total_header_bytes = total_header_bytes.saturating_add(line.len());
        header_count += 1;
        if header_count > MAX_HEADERS || total_header_bytes > MAX_HEADER_BYTES {
            return Err(ReadError::HeadersTooLarge);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().map_err(|_| ReadError::BodyTooLarge)?;
            }
        }
    }
    if content_length > MAX_BODY {
        return Err(ReadError::BodyTooLarge);
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).map_err(|_| ReadError::Io)?;
    }
    Ok(Some(HttpRequest {
        method,
        path,
        query,
        body,
    }))
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then_some(v)
    })
}

fn write_http(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn write_json<T: Serialize>(stream: &mut TcpStream, status: &str, value: &T) {
    if let Ok(bytes) = serde_json::to_vec(value) {
        let _ = write_http(stream, status, "application/json; charset=utf-8", &bytes);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JoinBody {
    pin: String,
    role: PhoneRole,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    existing_token: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JoinReply {
    token: String,
    role: PhoneRole,
    state: PhoneSnapshot,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LeaveBody {
    token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeartbeatBody {
    token: String,
    #[serde(default)]
    rtt_ms: Option<u32>,
    #[serde(default)]
    battery_pct: Option<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PressBody {
    attempt: Option<u64>,
    token: String,
    seq: u64,
    input: Input,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BracketBody {
    token: String,
    division: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttendanceBody {
    revision: Option<u64>,
    bracket_revision: Option<u64>,
    token: String,
    key: String,
    #[serde(default)]
    status: Option<AttendanceStatus>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PressReply {
    ok: bool,
    seq: u64,
    duplicate: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StateEnvelope {
    role: PhoneRole,
    allow_timekeeper: bool,
    state: PhoneSnapshot,
}

#[derive(Serialize)]
struct ErrorReply<'a> {
    error: &'a str,
}

fn handle_connection(mut stream: TcpStream, shared: Arc<Shared>, peer_ip: IpAddr) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(READ_TIMEOUT));

    let req = match read_http_request(&stream) {
        Ok(Some(req)) => req,
        Ok(None) | Err(ReadError::Io) => return,
        Err(ReadError::HeadersTooLarge) => {
            write_json(
                &mut stream,
                "431 Request Header Fields Too Large",
                &ErrorReply {
                    error: "headers_too_large",
                },
            );
            return;
        }
        Err(ReadError::BodyTooLarge) => {
            write_json(
                &mut stream,
                "413 Payload Too Large",
                &ErrorReply {
                    error: "body_too_large",
                },
            );
            return;
        }
    };

    if shared.stopping.load(Ordering::Acquire) {
        write_json(
            &mut stream,
            "503 Service Unavailable",
            &ErrorReply {
                error: "server_stopped",
            },
        );
        return;
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/info") => {
            let info = shared.lock_registry().public_info(Instant::now());
            write_json(&mut stream, "200 OK", &info);
        }
        ("POST", "/api/join") => {
            let now = Instant::now();
            let Ok(body) = serde_json::from_slice::<JoinBody>(&req.body) else {
                write_json(
                    &mut stream,
                    "400 Bad Request",
                    &ErrorReply {
                        error: "bad_request",
                    },
                );
                return;
            };
            let reconnected = body
                .existing_token
                .as_deref()
                .and_then(|tok| shared.lock_registry().reconnect(body.role, tok, now));
            if reconnected.is_none() && shared.is_pin_locked(peer_ip, now) {
                write_json(
                    &mut stream,
                    "429 Too Many Requests",
                    &ErrorReply {
                        error: "too_many_attempts",
                    },
                );
                return;
            }
            let result = match reconnected {
                Some(res) => res,
                None => {
                    let mut registry = shared.lock_registry();
                    if shared.stopping.load(Ordering::Acquire) {
                        Err(JoinError::Locked)
                    } else {
                        registry.join(
                            &body.pin,
                            body.role,
                            body.label,
                            body.existing_token.as_deref(),
                            now,
                        )
                    }
                }
            };
            match result {
                Ok((token, enable_hybrid)) => {
                    shared.clear_pin_failures(peer_ip);
                    if enable_hybrid {
                        if let PhoneRole::Judge { judge } = body.role {
                            let result = shared.dispatch(MatCommand::SetJudgeSource {
                                judge,
                                source: JudgeSource::Phone,
                            });
                            if result.is_err() {
                                shared.lock_registry().leave(&token);
                                shared.notify_all();
                                write_json(
                                    &mut stream,
                                    "409 Conflict",
                                    &ErrorReply {
                                        error: "source_refused",
                                    },
                                );
                                return;
                            }
                        }
                    }
                    let state = shared.lock_registry().snapshot_for(body.role);
                    shared.notify_all();
                    write_json(
                        &mut stream,
                        "200 OK",
                        &JoinReply {
                            token,
                            role: body.role,
                            state,
                        },
                    );
                }
                Err(JoinError::BadPin) => {
                    shared.record_pin_failure(peer_ip, now);
                    thread::sleep(Duration::from_millis(350));
                    write_json(
                        &mut stream,
                        "403 Forbidden",
                        &ErrorReply { error: "bad_pin" },
                    );
                }
                Err(JoinError::Locked) => {
                    write_json(
                        &mut stream,
                        "403 Forbidden",
                        &ErrorReply { error: "locked" },
                    );
                }
                Err(JoinError::SeatOccupied) => {
                    write_json(
                        &mut stream,
                        "409 Conflict",
                        &ErrorReply {
                            error: "seat_occupied",
                        },
                    );
                }
                Err(JoinError::ViewerLimitReached) => {
                    write_json(
                        &mut stream,
                        "409 Conflict",
                        &ErrorReply {
                            error: "viewer_limit_reached",
                        },
                    );
                }
                Err(JoinError::TimekeeperDisabled) => {
                    write_json(
                        &mut stream,
                        "403 Forbidden",
                        &ErrorReply {
                            error: "timekeeper_disabled",
                        },
                    );
                }
            }
        }
        ("POST", "/api/leave") => {
            let Ok(body) = serde_json::from_slice::<LeaveBody>(&req.body) else {
                write_json(
                    &mut stream,
                    "400 Bad Request",
                    &ErrorReply {
                        error: "bad_request",
                    },
                );
                return;
            };
            let (left_role, auto_hybrid) = {
                let mut reg = shared.lock_registry();
                (reg.leave(&body.token), reg.auto_hybrid)
            };
            if let Some(role) = left_role {
                if let PhoneRole::Judge { judge } = role {
                    if auto_hybrid
                        && shared
                            .dispatch(MatCommand::PhoneDisconnected(Some(judge)))
                            .is_err()
                    {
                        tracing::warn!(judge = judge.number(), "phone left, check judge source");
                    }
                }
                shared.notify_all();
            }
            write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }));
        }
        ("POST", "/api/heartbeat") => {
            let Ok(body) = serde_json::from_slice::<HeartbeatBody>(&req.body) else {
                write_json(
                    &mut stream,
                    "400 Bad Request",
                    &ErrorReply {
                        error: "bad_request",
                    },
                );
                return;
            };
            let ok = shared.lock_registry().heartbeat(
                &body.token,
                body.rtt_ms,
                body.battery_pct,
                Instant::now(),
            );
            if ok {
                write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }));
            } else {
                write_json(
                    &mut stream,
                    "401 Unauthorized",
                    &ErrorReply {
                        error: "unauthorized",
                    },
                );
            }
        }
        ("POST", "/api/press") => {
            let Ok(body) = serde_json::from_slice::<PressBody>(&req.body) else {
                write_json(
                    &mut stream,
                    "400 Bad Request",
                    &ErrorReply {
                        error: "bad_request",
                    },
                );
                return;
            };
            let seq = body.seq;
            let input = body.input;
            let Some(attempt) = body.attempt else {
                tracing::warn!(
                    source = "phone",
                    seq,
                    ?input,
                    reason = "missing_attempt",
                    "press rejected"
                );
                write_json(
                    &mut stream,
                    "409 Conflict",
                    &ErrorReply {
                        error: "stale_attempt",
                    },
                );
                return;
            };
            // Capture the ownership at authorization, never from a later replacement.
            // Release the registry lock before calling the mat worker.
            let (check, seat) = {
                let mut reg = shared.lock_registry();
                let check =
                    reg.authorize_press(&body.token, attempt, body.seq, &input, Instant::now());
                let seat = match check {
                    PressCheck::Accepted { role } => reg.press_seat(role),
                    _ => None,
                };
                (check, seat)
            };
            if !matches!(check, PressCheck::Accepted { .. }) {
                let role = shared.lock_registry().role_of(&body.token);
                tracing::info!(source = "phone", attempt, seq, ?role, ?input, result = ?check, "press not dispatched");
            }
            match check {
                PressCheck::Accepted { role } if seat.is_some() => {
                    if let Err(err) = shared.dispatch(MatCommand::PhonePress {
                        seat,
                        attempt,
                        input: input.clone(),
                    }) {
                        let error = phone_error(&err);
                        if error == "press_uncertain" {
                            shared
                                .lock_registry()
                                .unconfirmed_press(&body.token, attempt, seq);
                        } else {
                            shared
                                .lock_registry()
                                .finish_press(&body.token, attempt, seq, false);
                        }
                        tracing::warn!(
                            source = "phone",
                            attempt,
                            seq,
                            ?role,
                            ?input,
                            reason = error,
                            "press not confirmed by mat"
                        );
                        write_json(&mut stream, "409 Conflict", &ErrorReply { error });
                        return;
                    }
                    shared
                        .lock_registry()
                        .finish_press(&body.token, attempt, body.seq, true);
                    tracing::info!(
                        source = "phone",
                        attempt,
                        seq,
                        ?role,
                        ?input,
                        "press committed by mat"
                    );
                    write_json(
                        &mut stream,
                        "200 OK",
                        &PressReply {
                            ok: true,
                            seq: body.seq,
                            duplicate: false,
                        },
                    );
                }
                PressCheck::Forbidden(error @ ("press_conflict" | "press_uncertain")) => {
                    write_json(&mut stream, "409 Conflict", &ErrorReply { error });
                }
                PressCheck::Forbidden("press_pending") => {
                    write_json(
                        &mut stream,
                        "503 Service Unavailable",
                        &ErrorReply {
                            error: "press_pending",
                        },
                    );
                }
                PressCheck::Duplicate => {
                    write_json(
                        &mut stream,
                        "200 OK",
                        &PressReply {
                            ok: true,
                            seq: body.seq,
                            duplicate: true,
                        },
                    );
                }
                PressCheck::Unauthorized | PressCheck::Accepted { .. } => {
                    write_json(
                        &mut stream,
                        "401 Unauthorized",
                        &ErrorReply {
                            error: "unauthorized",
                        },
                    );
                }
                PressCheck::StaleAttempt => {
                    write_json(
                        &mut stream,
                        "409 Conflict",
                        &ErrorReply {
                            error: "stale_attempt",
                        },
                    );
                }
                PressCheck::Forbidden(code) => {
                    write_json(&mut stream, "403 Forbidden", &ErrorReply { error: code });
                }
            }
        }
        ("POST", "/api/mat-bracket") => {
            let Ok(body) = serde_json::from_slice::<BracketBody>(&req.body) else {
                write_json(
                    &mut stream,
                    "400 Bad Request",
                    &ErrorReply {
                        error: "bad_request",
                    },
                );
                return;
            };
            let (role, directory, marks) = {
                let reg = shared.lock_registry();
                (
                    reg.role_of(&body.token),
                    reg.snapshot.mat_brackets.clone(),
                    reg.snapshot.attendance.clone(),
                )
            };
            match role {
                Some(PhoneRole::CallSheet) => {}
                None => {
                    write_json(
                        &mut stream,
                        "401 Unauthorized",
                        &ErrorReply {
                            error: "unauthorized",
                        },
                    );
                    return;
                }
                _ => {
                    write_json(
                        &mut stream,
                        "403 Forbidden",
                        &ErrorReply {
                            error: "read_only_role",
                        },
                    );
                    return;
                }
            }
            // Render one bracket on this HTTP worker, never under the press
            // registry's lock or on the mat's scoring thread.
            let reply =
                crate::brackets::browse(directory.as_ref(), body.division.as_deref(), &marks);
            write_json(&mut stream, "200 OK", &reply);
        }
        ("POST", "/api/attendance") => {
            let Ok(body) = serde_json::from_slice::<AttendanceBody>(&req.body) else {
                write_json(
                    &mut stream,
                    "400 Bad Request",
                    &ErrorReply {
                        error: "bad_request",
                    },
                );
                return;
            };
            let check = shared.submit_attendance(body);
            match check {
                PressCheck::Accepted { .. } => {
                    shared.notify_all();
                    if let Some(notify) = shared.attendance_changed.get() {
                        notify();
                    }
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }));
                }
                PressCheck::Unauthorized => {
                    write_json(
                        &mut stream,
                        "401 Unauthorized",
                        &ErrorReply {
                            error: "unauthorized",
                        },
                    );
                }
                PressCheck::StaleAttempt => {
                    write_json(
                        &mut stream,
                        "409 Conflict",
                        &ErrorReply {
                            error: "attendance_changed",
                        },
                    );
                }
                PressCheck::Forbidden(code) => {
                    write_json(&mut stream, "403 Forbidden", &ErrorReply { error: code });
                }
                PressCheck::Duplicate => {
                    write_json(&mut stream, "200 OK", &serde_json::json!({ "ok": true }));
                }
            }
        }
        ("GET", "/api/state") => {
            let Some(token) = query_param(&req.query, "token") else {
                write_json(
                    &mut stream,
                    "401 Unauthorized",
                    &ErrorReply {
                        error: "unauthorized",
                    },
                );
                return;
            };
            let reg = shared.lock_registry();
            let Some(role) = reg.role_of(token) else {
                drop(reg);
                write_json(
                    &mut stream,
                    "401 Unauthorized",
                    &ErrorReply {
                        error: "unauthorized",
                    },
                );
                return;
            };
            let envelope = StateEnvelope {
                role,
                allow_timekeeper: reg.allow_timekeeper,
                state: reg.snapshot_for(role),
            };
            drop(reg);
            write_json(&mut stream, "200 OK", &envelope);
        }
        ("GET", "/api/events") => {
            let Some(token) = query_param(&req.query, "token").map(ToOwned::to_owned) else {
                write_json(
                    &mut stream,
                    "401 Unauthorized",
                    &ErrorReply {
                        error: "unauthorized",
                    },
                );
                return;
            };
            if shared.lock_registry().role_of(&token).is_none() {
                write_json(
                    &mut stream,
                    "401 Unauthorized",
                    &ErrorReply {
                        error: "unauthorized",
                    },
                );
                return;
            }
            stream_sse(stream, shared, token);
        }
        ("GET", path) => serve_asset(&mut stream, &shared.assets, path),
        _ => {
            write_json(
                &mut stream,
                "405 Method Not Allowed",
                &ErrorReply {
                    error: "method_not_allowed",
                },
            );
        }
    }
}

fn stream_sse(mut stream: TcpStream, shared: Arc<Shared>, token: String) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\n\r\nretry: 1500\n\n";
    if stream.write_all(header.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }

    let mut last_version = 0u64;
    loop {
        if shared.stopping.load(Ordering::Acquire) {
            return;
        }
        let payload = {
            let mut reg = shared.lock_registry();
            if reg.version == last_version {
                let (guard, _) = shared
                    .changed
                    .wait_timeout(reg, SSE_KEEPALIVE)
                    .unwrap_or_else(PoisonError::into_inner);
                reg = guard;
            }
            if shared.stopping.load(Ordering::Acquire) {
                return;
            }
            let Some(role) = reg.role_of(&token) else {
                drop(reg);
                let _ = stream.write_all(b"event: kicked\ndata: {}\n\n");
                let _ = stream.flush();
                return;
            };
            if reg.version == last_version {
                None
            } else {
                last_version = reg.version;
                Some(StateEnvelope {
                    role,
                    allow_timekeeper: reg.allow_timekeeper,
                    state: reg.snapshot_for(role),
                })
            }
        };

        let write_result = match payload {
            Some(envelope) => match serde_json::to_string(&envelope) {
                Ok(json) => stream
                    .write_all(format!("data: {json}\n\n").as_bytes())
                    .and_then(|()| stream.flush()),
                Err(_) => Ok(()),
            },
            None => stream
                .write_all(b"event: ping\ndata: {}\n\n")
                .and_then(|()| stream.flush()),
        };
        if write_result.is_err() {
            return;
        }
    }
}

fn serve_asset(stream: &mut TcpStream, assets: &AssetLoader, raw_path: &str) {
    let normalized = match raw_path {
        "/" | "/judge" | "/judge/" | "/judge.html" => "judge.html",
        other => other.trim_start_matches('/'),
    };
    let lower = normalized.to_ascii_lowercase();
    let safe_components = !normalized.is_empty()
        && std::path::Path::new(normalized)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !safe_components
        || normalized.len() > 256
        || normalized.contains("..")
        || normalized.contains('\\')
        || normalized.contains(':')
        || normalized.contains('\0')
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains("%3a")
    {
        write_json(stream, "400 Bad Request", &ErrorReply { error: "bad_path" });
        return;
    }
    if let Some((bytes, mime)) = assets(normalized) {
        let _ = write_http(stream, "200 OK", mime, &bytes);
    } else {
        write_json(stream, "404 Not Found", &ErrorReply { error: "not_found" });
    }
}

/// Infers a safe MIME type for static PWA assets.
pub fn mime_for_path(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".json") || path.ends_with(".webmanifest") {
        "application/json; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

/// Default bind address (`0.0.0.0:47832`) for LAN Wi-Fi phone controllers.
pub fn default_bind_addr() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DEFAULT_PORT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_press_and_join_cannot_reactivate_judges_after_server_stop() {
        use champ_bout::{DeviceKind, JudgeButton, JudgeId, Side};

        let sent = Arc::new(AtomicUsize::new(0));
        let count = sent.clone();
        let server = PhoneServer::start(
            (Ipv4Addr::LOCALHOST, 0).into(),
            Ipv4Addr::LOCALHOST.into(),
            vec![],
            Arc::new(|_| None),
            Arc::new(move |_| {
                count.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }),
        )
        .unwrap();
        server.publish_snapshot(PhoneSnapshot {
            attempt: Some(11),
            device_kind: Some(DeviceKind::Hardware),
            ..Default::default()
        });
        let pin = server.pin();
        let shared = server.shared.clone();
        let judge = JudgeId::ALL[0];
        let role = PhoneRole::Judge { judge };
        let (token, _) = shared
            .lock_registry()
            .join(&pin, role, None, None, Instant::now())
            .unwrap();
        let press = serde_json::json!({
            "token": token, "attempt": 11, "seq": 1,
            "input": Input::Judge {
                judge,
                button: JudgeButton::Point { side: Side::Red, value: 1 },
            }
        });
        let join = serde_json::json!({"pin": pin, "role": {"kind": "judge", "judge": 2}});

        // Accept both connections before shutdown, but deliver the bodies
        // afterwards. A separate listener makes the scheduling deterministic.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let pending = [("press", press), ("join", join)].map(|(route, body)| {
            let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (worker, peer) = listener.accept().unwrap();
            let body = body.to_string();
            write!(
                client,
                "POST /api/{route} HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .unwrap();
            (client, worker, peer.ip(), body)
        });
        drop(server);
        assert!(shared.lock_registry().press_seat(role).is_none());
        for (mut client, worker, peer, body) in pending {
            client.write_all(body.as_bytes()).unwrap();
            handle_connection(worker, shared.clone(), peer);
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 503"), "{response}");
        }
        assert!(shared.lock_registry().seats_info(Instant::now()).is_empty());
        assert_eq!(sent.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn accepted_attendance_request_cannot_write_after_server_stop() {
        let server = PhoneServer::start(
            (Ipv4Addr::LOCALHOST, 0).into(),
            Ipv4Addr::LOCALHOST.into(),
            vec![],
            Arc::new(|_| None),
            Arc::new(|_| Ok(())),
        )
        .unwrap();
        let mut snapshot = PhoneSnapshot::default();
        snapshot
            .athletes
            .push(serde_json::from_str(r#"{"key":"1:2","name":"Test","club":""}"#).unwrap());
        server.publish_snapshot(snapshot);
        // A connection owns this Arc while it waits for the rest of the POST.
        let connection = server.shared.clone();
        let pin = server.pin();
        let (token, _) = connection
            .lock_registry()
            .join(&pin, PhoneRole::CallSheet, None, None, Instant::now())
            .unwrap();
        let request = |status, revision| AttendanceBody {
            token: token.clone(),
            key: "1:2".into(),
            status: Some(status),
            revision: Some(revision),
            bracket_revision: None,
        };
        assert!(matches!(
            connection.submit_attendance(request(AttendanceStatus::Called, 0)),
            PressCheck::Accepted { .. }
        ));
        let revision = connection.lock_registry().book.lock()["1:2"].revision;
        drop(server);
        assert_eq!(
            connection.submit_attendance(request(AttendanceStatus::Absent, revision)),
            PressCheck::Unauthorized
        );
        assert_eq!(
            connection.lock_registry().book.lock()["1:2"].status,
            Some(AttendanceStatus::Called)
        );
    }
}
