//! A secretary stream and independent mat copies. The canonical database is only opened
//! by its owner. A result is replayed against that owner's bracket, never copied over it.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use champ_bout::UnixMillis;
use champ_core::{
    Attempt, BoutKey, Bracket, BracketError, Division, DivisionEntryId, DivisionId, ReroundBasis,
    Side, StrikeResult, TeamBout, TeamExtraBout, TulPass, WinMethod,
};
use champ_store::{OutboxItem, Store};
use serde::{Deserialize, Serialize};

const PORT: u16 = 47831;
const MAX_PACKET: usize = 64 * 1024 * 1024;
const MAX_REQUEST: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
const MAGIC: &[u8; 8] = b"CTKD0001";

#[derive(Clone, Serialize)]
pub struct HostInfo {
    address: String,
    code: String,
}

pub(crate) struct Host {
    pub(crate) path: PathBuf,
    pub(crate) info: HostInfo,
    stopping: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Clone)]
pub(crate) struct Client {
    pub(crate) path: PathBuf,
    server: SocketAddr,
    pub(crate) mat: u16,
    /// The pairing code this mat joined with: a restarted secretary takes it again.
    code: String,
    token: Arc<Mutex<String>>,
    sent: Arc<Mutex<BTreeSet<String>>>,
}

/// What a mat keeps to find its secretary again: written beside its own tournament file.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Pairing {
    pub(crate) address: String,
    pub(crate) code: String,
    pub(crate) mat: u16,
}

/// What a secretary keeps between restarts: the code to show the mats and the session of each
/// connected mat, so a restart does not send every mat back to the pairing screen.
#[derive(Default, Serialize, Deserialize)]
struct HostPairing {
    code: String,
    #[serde(default)]
    mats: BTreeMap<u16, String>,
}

fn mat_file(path: &Path) -> PathBuf {
    path.with_extension("mat")
}

fn host_file(path: &Path) -> PathBuf {
    path.with_extension("lan")
}

fn write_json<T: Serialize>(file: &Path, value: &T) -> Result<(), String> {
    let tmp = PathBuf::from(format!("{}.tmp", file.display()));
    let bytes = serde_json::to_vec_pretty(value).map_err(message)?;
    fs::write(&tmp, bytes).map_err(message)?;
    fs::rename(&tmp, file).map_err(message)
}

fn read_host_pairing(path: &Path) -> HostPairing {
    fs::read(host_file(path))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(crate) fn was_shared(path: &Path, mat: u16) -> bool {
    read_host_pairing(path).mats.contains_key(&mat)
}

impl Pairing {
    fn load(path: &Path) -> Option<Self> {
        fs::read(mat_file(path))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Request {
    Join {
        code: String,
        mat: u16,
    },
    /// The same mat, already holding its own copy: a new session, no tournament sent.
    Resume {
        code: String,
        mat: u16,
    },
    Results {
        token: String,
        mat: u16,
        rows: Vec<WireRow>,
    },
}

#[derive(Serialize, Deserialize)]
struct WireRow {
    id: String,
    at: i64,
    division: i64,
    bout: BoutKey,
    attempt_seq: u8,
    journal: String,
    payload_json: String,
}

impl From<OutboxItem> for WireRow {
    fn from(row: OutboxItem) -> Self {
        Self {
            id: row.id,
            at: row.at.0,
            division: row.division.0,
            bout: row.bout,
            attempt_seq: row.attempt_seq,
            journal: row.journal,
            payload_json: row.payload_json,
        }
    }
}

impl From<WireRow> for OutboxItem {
    fn from(row: WireRow) -> Self {
        Self {
            id: row.id,
            at: UnixMillis(row.at),
            division: DivisionId(row.division),
            bout: row.bout,
            attempt_seq: row.attempt_seq,
            journal: row.journal,
            payload_json: row.payload_json,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ResultPayload {
    Attempt {
        attempt: Attempt,
    },
    TulPass {
        seq: u8,
        pass: TulPass,
    },
    TeamBout {
        bout: TeamBout,
    },
    TeamExtra {
        extra: TeamExtraBout,
    },
    Decided {
        side: Side,
        method: WinMethod,
    },
    Cancelled {
        cancels: Vec<String>,
    },
    Strike {
        entrant: DivisionEntryId,
        round_no: u16,
        strike_no: u8,
        result: StrikeResult,
    },
    Reround {
        contested_place: u16,
        basis: ReroundBasis,
        target_boards: Option<u8>,
    },
    ScoredClosed {
        closed: bool,
    },
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn token() -> Result<String, String> {
    let mut value = String::new();
    for _ in 0..3 {
        let file = tempfile::Builder::new()
            .prefix("")
            .tempfile()
            .map_err(message)?;
        value.push_str(
            file.path()
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("Cannot make pairing code")?,
        );
    }
    Ok(value)
}

fn pairing_code() -> Result<String, String> {
    const LIMIT: u32 = 1_000_000;
    loop {
        let mut bytes = [0; 4];
        getrandom::fill(&mut bytes).map_err(message)?;
        let value = u32::from_le_bytes(bytes);
        if value < u32::MAX / LIMIT * LIMIT {
            return Ok(format!("{:06}", value % LIMIT));
        }
    }
}

#[cfg(windows)]
fn local_ip() -> IpAddr {
    use std::{os::windows::process::CommandExt, process::Command};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = r#"
        $adapters = Get-NetAdapter -Physical | Where-Object Status -eq Up
        $addresses = foreach ($adapter in $adapters) {
            $config = Get-NetIPConfiguration -InterfaceIndex $adapter.ifIndex
            foreach ($ip in $config.IPv4Address) {
                if ($ip.AddressState -eq 'Preferred' -and
                    $ip.IPAddress -notlike '169.254.*') {
                    [pscustomobject]@{
                        Address = $ip.IPAddress
                        NoGateway = !$config.IPv4DefaultGateway
                        Metric = $config.NetIPv4Interface.InterfaceMetric
                        Index = $adapter.ifIndex
                    }
                }
            }
        }
        $addresses | Sort-Object NoGateway, Metric, Index, Address |
            Select-Object -First 1 -ExpandProperty Address
    "#;
    let address = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8_lossy(&output.stdout).trim().parse().ok());
    address.unwrap_or(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
}

#[cfg(not(windows))]
fn local_ip() -> IpAddr {
    let primary = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|sock| {
        sock.connect("192.0.2.1:80")?;
        sock.local_addr()
    });
    primary
        .map(|addr| addr.ip())
        .unwrap_or_else(|_| IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
}

fn lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    }
}

impl Host {
    pub(crate) fn start(path: PathBuf) -> Result<Self, String> {
        let address = local_ip();
        let listener = TcpListener::bind((address, PORT)).map_err(message)?;
        Self::serve(path, listener, address)
    }

    fn serve(path: PathBuf, listener: TcpListener, address: IpAddr) -> Result<Self, String> {
        let address = SocketAddr::new(address, listener.local_addr().map_err(message)?.port());
        // The code and the mats' sessions outlive a restart: a mat keeps working through one.
        let mut pairing = read_host_pairing(&path);
        if pairing.code.is_empty() {
            pairing.code = pairing_code()?;
            write_json(&host_file(&path), &pairing)?;
        }
        let code = pairing.code.clone();
        listener.set_nonblocking(true).map_err(message)?;
        let stopping = Arc::new(AtomicBool::new(false));
        let server_stopping = stopping.clone();
        let server_path = path.clone();
        let worker = thread::Builder::new()
            .name("secretary-lan".into())
            .spawn(move || {
                let mut pairing = pairing;
                while !server_stopping.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, peer)) if lan_ip(peer.ip()) => {
                            tracing::info!(%peer, "Secretary LAN accepted TCP connection");
                            if let Err(error) = configure(&stream)
                                .map_err(message)
                                .and_then(|()| handle(&mut stream, &server_path, &mut pairing))
                            {
                                tracing::warn!(%peer, %error, "Secretary LAN request failed");
                                if let Err(reply_error) = write_response(&mut stream, false, error.as_bytes()) {
                                    tracing::warn!(%peer, %reply_error, "Secretary LAN error reply failed");
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(25));
                        }
                        Err(error) => {
                            tracing::warn!("secretary LAN listening stopped: {error}");
                            break;
                        }
                    }
                }
            })
            .map_err(message)?;
        Ok(Self {
            path,
            info: HostInfo {
                address: address.to_string(),
                code,
            },
            stopping,
            worker: Some(worker),
        })
    }
}

fn configure(stream: &TcpStream) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))
}

fn write_packet(stream: &mut TcpStream, packet: &[u8]) -> io::Result<()> {
    let len = u32::try_from(packet.len()).map_err(io::Error::other)?;
    stream.write_all(&len.to_be_bytes())?;
    stream.write_all(packet)
}

fn read_packet(stream: &mut TcpStream, limit: usize) -> io::Result<Vec<u8>> {
    let mut len = [0; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > limit {
        return Err(io::Error::other("LAN packet too large"));
    }
    let mut result = vec![0; len];
    stream.read_exact(&mut result)?;
    Ok(result)
}

fn write_response(stream: &mut TcpStream, ok: bool, packet: &[u8]) -> io::Result<()> {
    stream.write_all(&[u8::from(ok)])?;
    write_packet(stream, packet)
}

fn request(server: SocketAddr, request: &Request) -> Result<(TcpStream, Vec<u8>), String> {
    let packet = serde_json::to_vec(request).map_err(message)?;
    if packet.len() > MAX_REQUEST {
        return Err("Too many results to send in one request".into());
    }
    let mut stream = TcpStream::connect_timeout(&server, TIMEOUT).map_err(message)?;
    configure(&stream).map_err(message)?;
    stream.write_all(MAGIC).map_err(message)?;
    write_packet(&mut stream, &packet).map_err(message)?;
    let mut ok = [0];
    stream.read_exact(&mut ok).map_err(message)?;
    let packet = read_packet(
        &mut stream,
        if ok[0] == 1 { MAX_PACKET } else { MAX_REQUEST },
    )
    .map_err(message)?;
    if ok[0] != 1 {
        return Err(String::from_utf8_lossy(&packet).into_owned());
    }
    Ok((stream, packet))
}

fn handle(stream: &mut TcpStream, path: &Path, pairing: &mut HostPairing) -> Result<(), String> {
    let mut magic = [0; 8];
    stream.read_exact(&mut magic).map_err(message)?;
    if &magic != MAGIC {
        return Err("Incompatible ChampTKD connection".into());
    }
    let request = read_packet(stream, MAX_REQUEST).map_err(message)?;
    match serde_json::from_slice(&request).map_err(message)? {
        Request::Join {
            code: submitted,
            mat,
        } => {
            tracing::info!(peer = ?stream.peer_addr(), mat, "Secretary LAN received pairing request");
            if submitted != pairing.code {
                thread::sleep(Duration::from_secs(1));
                return Err("Invalid pairing code".into());
            }
            let store = Store::open(path).map_err(message)?;
            if store
                .list_divisions_on_mat(mat)
                .map_err(message)?
                .is_empty()
            {
                return Err("This mat has no assigned groups".into());
            }
            drop(store);
            let dir = tempfile::tempdir().map_err(message)?;
            let copy = dir.path().join("mat.champ");
            crate::commands::copy_tournament(path, &copy)?;
            // The mat needs names and category rules, not the source workbooks or documents.
            let db = rusqlite::Connection::open(&copy).map_err(message)?;
            db.execute_batch(
                "PRAGMA secure_delete = ON;
                DROP TABLE IF EXISTS secretary_document;
                UPDATE athlete_entry SET document_kind = NULL, document_number = NULL, source_file_id = NULL;
                DELETE FROM ldj_row;
                DELETE FROM ldj_file;
                DELETE FROM medical_admission;
                DELETE FROM entry_correction_change;
                DELETE FROM entry_correction;
                VACUUM;",
            )
            .map_err(message)?;
            drop(db);
            if fs::metadata(&copy).map_err(message)?.len() > MAX_PACKET as u64 {
                return Err("Tournament is too large for direct transfer".into());
            }
            let bytes = fs::read(copy).map_err(message)?;
            let session = token()?;
            write_response(stream, true, session.as_bytes()).map_err(message)?;
            write_packet(stream, &bytes).map_err(message)?;
            pairing.mats.insert(mat, session);
            write_json(&host_file(path), pairing)?;
            tracing::info!(peer = ?stream.peer_addr(), mat, bytes = bytes.len(), "Secretary LAN sent tournament snapshot");
        }
        Request::Resume {
            code: submitted,
            mat,
        } => {
            if submitted != pairing.code {
                thread::sleep(Duration::from_secs(1));
                return Err("Invalid pairing code".into());
            }
            if !pairing.mats.contains_key(&mat) {
                return Err("This mat has not paired with the secretary".into());
            }
            let session = token()?;
            pairing.mats.insert(mat, session.clone());
            write_json(&host_file(path), pairing)?;
            write_response(stream, true, session.as_bytes()).map_err(message)?;
        }
        Request::Results { token, mat, rows } => {
            if pairing.mats.get(&mat) != Some(&token) {
                return Err("Mat pairing is no longer valid".into());
            }
            let count = apply_results(path, mat, rows)?;
            write_response(stream, true, &count.to_be_bytes()).map_err(message)?;
        }
    }
    Ok(())
}

fn server_addr(address: &str) -> Result<SocketAddr, String> {
    let ip = address.trim().parse::<IpAddr>();
    let server = match ip {
        Ok(ip) => SocketAddr::new(ip, PORT),
        Err(_) => address.trim().parse::<SocketAddr>().map_err(message)?,
    };
    if !lan_ip(server.ip()) {
        return Err("Use the secretary's local network address".into());
    }
    Ok(server)
}

pub(crate) fn join(address: &str, code: &str, mat: u16, path: PathBuf) -> Result<Client, String> {
    let server = server_addr(address)?;
    let code = code.trim().to_owned();
    let (mut stream, session) = request(
        server,
        &Request::Join {
            code: code.clone(),
            mat,
        },
    )?;
    let token = String::from_utf8(session).map_err(message)?;
    let bytes = read_packet(&mut stream, MAX_PACKET).map_err(message)?;
    fs::write(&path, bytes).map_err(message)?;
    let mut store = Store::open(&path).map_err(message)?;
    store.save_mat_state(None).map_err(message)?;
    drop(store);
    // A restarted app finds the same secretary again without the operator typing anything.
    write_json(
        &mat_file(&path),
        &Pairing {
            address: address.trim().to_owned(),
            code: code.clone(),
            mat,
        },
    )?;
    Ok(Client {
        path,
        server,
        mat,
        code,
        token: Arc::new(Mutex::new(token)),
        sent: Arc::new(Mutex::new(BTreeSet::new())),
    })
}

impl Client {
    /// The client of a mat that has already been joined by this app: the tournament file and the
    /// pairing beside it are enough, and a stale session is renewed on the first send.
    pub(crate) fn restored(path: PathBuf) -> Option<Self> {
        let pairing = Pairing::load(&path)?;
        let server = server_addr(&pairing.address).ok()?;
        Some(Client {
            path,
            server,
            mat: pairing.mat,
            code: pairing.code,
            token: Arc::new(Mutex::new(String::new())),
            sent: Arc::new(Mutex::new(BTreeSet::new())),
        })
    }

    fn resume(&self) -> Result<(), String> {
        let (_, session) = request(
            self.server,
            &Request::Resume {
                code: self.code.clone(),
                mat: self.mat,
            },
        )?;
        let token = String::from_utf8(session).map_err(message)?;
        *self
            .token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = token;
        Ok(())
    }

    /// Sends what the secretary has not taken yet. A session the secretary forgot (it was
    /// restarted or the tournament was reopened) is renewed once, so the operator sees nothing.
    pub(crate) fn send(&self) -> Result<u32, String> {
        let mut sent = self
            .sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match self.send_once(&mut sent) {
            Err(error) if error == "Mat pairing is no longer valid" => {
                self.resume()?;
                self.send_once(&mut sent)
            }
            other => other,
        }
    }

    fn send_once(&self, sent: &mut BTreeSet<String>) -> Result<u32, String> {
        let store = Store::open(&self.path).map_err(message)?;
        let allowed = store.list_divisions_on_mat(self.mat).map_err(message)?;
        let rows: Vec<_> = store
            .load_outbox()
            .map_err(message)?
            .into_iter()
            .filter(|row| allowed.contains(&row.division) && !sent.contains(&row.id))
            .map(WireRow::from)
            .collect();
        if rows.is_empty() {
            return Ok(0);
        }
        let token = self
            .token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let request_packet = Request::Results {
            token,
            mat: self.mat,
            rows,
        };
        let (_, response) = request(self.server, &request_packet)?;
        let bytes = response
            .try_into()
            .map_err(|_| "Invalid result acknowledgement")?;
        if let Request::Results { rows, .. } = request_packet {
            sent.extend(rows.into_iter().map(|row| row.id));
        }
        Ok(u32::from_be_bytes(bytes))
    }
}

fn apply_results(path: &Path, mat: u16, rows: Vec<WireRow>) -> Result<u32, String> {
    let mut store = Store::open(path).map_err(message)?;
    let allowed = store.list_divisions_on_mat(mat).map_err(message)?;
    let existing: BTreeMap<_, _> = store
        .load_outbox()
        .map_err(message)?
        .into_iter()
        .map(|row| (row.id.clone(), row))
        .collect();
    // A bracket is loaded once and saved once with the rows it took; a scored list is written
    // by the store call that changed it.
    let mut brackets = BTreeMap::<DivisionId, (Division, Bracket)>::new();
    let mut changed = BTreeMap::<DivisionId, Vec<OutboxItem>>::new();
    let mut fresh = Vec::with_capacity(rows.len());
    for row in rows {
        let row = OutboxItem::from(row);
        if !allowed.contains(&row.division) {
            return Err("Result is for a different mat".into());
        }
        if let Some(known) = existing.get(&row.id) {
            if known.division != row.division
                || known.bout != row.bout
                || known.attempt_seq != row.attempt_seq
                || known.payload_json != row.payload_json
            {
                return Err("A different result is already recorded".into());
            }
            continue;
        }
        if row.id.is_empty() || row.id.chars().count() > 200 || row.id.contains(['/', '\\']) {
            return Err("Invalid result id".into());
        }
        // A scored event's row names no journal; a bout's row names the mat's own.
        if !row.journal.is_empty()
            && (row.journal.contains(['/', '\\']) || !row.journal.ends_with(".jnl"))
        {
            return Err("Invalid result journal name".into());
        }
        fresh.push(row);
    }
    let mut count = 0u32;
    for row in fresh {
        let payload: ResultPayload = serde_json::from_str(&row.payload_json).map_err(message)?;
        match payload {
            ResultPayload::ScoredClosed { closed } => {
                store
                    .set_scored_closed(row.division, closed, Some(&row))
                    .map_err(message)?;
            }
            ResultPayload::Strike {
                entrant,
                round_no,
                strike_no,
                result,
            } => {
                store
                    .set_strike(
                        row.division,
                        entrant,
                        round_no,
                        strike_no,
                        result,
                        Some(&row),
                    )
                    .map_err(message)?;
            }
            ResultPayload::Reround {
                contested_place,
                basis,
                target_boards,
            } => {
                store
                    .open_scored_reround(
                        row.division,
                        contested_place,
                        basis,
                        target_boards,
                        Some(&row),
                    )
                    .map_err(message)?;
            }
            other => {
                if !brackets.contains_key(&row.division) {
                    let (division, bracket, _) =
                        store.load_division(row.division).map_err(message)?;
                    let bracket = bracket.ok_or("Only bouts with a bracket can be sent")?;
                    brackets.insert(row.division, (division, bracket));
                }
                let (division, bracket) = brackets
                    .get_mut(&row.division)
                    .ok_or("The division was not loaded")?;
                match other {
                    ResultPayload::Attempt { attempt } if attempt.seq == row.attempt_seq => {
                        bracket.record_attempt(row.bout, attempt).map_err(message)?;
                    }
                    ResultPayload::TulPass { seq, pass } if seq == row.attempt_seq => {
                        bracket
                            .record_tul_pass(row.bout, seq, pass, division.tuls_per_meeting)
                            .map_err(message)?;
                    }
                    ResultPayload::TeamBout { bout } => {
                        bracket.record_team_bout(row.bout, bout).map_err(message)?;
                    }
                    ResultPayload::TeamExtra { extra } => {
                        bracket
                            .record_team_extra(row.bout, extra)
                            .map_err(message)?;
                    }
                    ResultPayload::Decided { side, method } => {
                        bracket.decide(row.bout, side, method).map_err(message)?;
                    }
                    ResultPayload::Cancelled { cancels } => {
                        for _ in cancels {
                            // Taken back by an earlier request already: the bracket is as it
                            // should be, and the row still counts as applied.
                            if let Err(error) = bracket.undo_last_attempt(row.bout) {
                                if !matches!(error, BracketError::BoutNotDecided(_)) {
                                    return Err(error.to_string());
                                }
                            }
                        }
                    }
                    _ => return Err("Invalid result number".into()),
                }
                changed.entry(row.division).or_default().push(row);
            }
        }
        count = count.saturating_add(1);
    }
    for (division, rows) in changed {
        let (d, bracket) = brackets
            .get(&division)
            .ok_or("The division was not loaded")?;
        store.save_bout_result(d, bracket, &rows).map_err(message)?;
    }
    Ok(count)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use champ_core::{AttemptOutcome, AttemptScores};
    use serde_json::json;

    /// A tournament prepared on the secretary's side with one mat's groups on it.
    fn prepared(dir: &Path, name: &str, mat: u16, extra: serde_json::Value) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut plan = json!({
            "name": "LAN rehearsal",
            "signups": "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60"
        });
        if let (Some(plan), Some(extra)) = (plan.as_object_mut(), extra.as_object()) {
            plan.extend(extra.clone());
        }
        let mut input: crate::secretary::SecretaryInput = serde_json::from_value(plan).unwrap();
        let preview = crate::secretary::preview(input.clone()).unwrap();
        let group = preview.divisions.first().unwrap().id.clone();
        input.mat_by_division.insert(group, mat as u8);
        crate::secretary::prepare(&path, input).unwrap();
        path
    }

    #[test]
    fn power_meter_reround_is_delivered_once_after_connection_returns() {
        use champ_mat::{DeviceSlot, MatCommand, MatSession};

        let dir = tempfile::tempdir().unwrap();
        let secretary = dir.path().join("power.champ");
        prepare_power_trial(&secretary);
        let operator = dir.path().join("mat.champ");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::serve(secretary.clone(), listener, "127.0.0.1".parse().unwrap()).unwrap();
        let client = join(&host.info.address, &host.info.code, 2, operator.clone()).unwrap();
        let store = Store::open(&operator).unwrap();
        let division = store.list_divisions_on_mat(2).unwrap()[0];
        let (group, _, list) = store.load_division(division).unwrap();
        assert_eq!(group.discipline, champ_core::Discipline::PowerMeter);
        let list = list.unwrap();
        let red = list.entrants[0].id;
        let blue = list.entrants[1].id;
        let emulator = champ_bout::Emulator::new(champ_bout::BoutSetup::sparring(
            champ_bout::ROUND_PRESETS[0],
        ))
        .unwrap();
        let mut mat = MatSession::open(
            store,
            dir.path().join("journals"),
            DeviceSlot::Emulator(emulator),
            Box::new(|_| panic!("no hardware needed")),
            UnixMillis(1),
        )
        .unwrap();
        for entrant in [red, blue] {
            mat.handle(
                MatCommand::SetStrike {
                    division,
                    entrant,
                    round_no: 1,
                    strike_no: 1,
                    result: StrikeResult::Points(10),
                },
                UnixMillis(2),
            )
            .unwrap();
        }
        assert_eq!(client.send().unwrap(), 2);
        let interim = crate::secretary_reports::load(&secretary, champ_mat::Lang::Ru).unwrap();
        assert!(interim.provisional);
        assert_eq!(
            interim.divisions[0].state,
            champ_core::DivisionState::Running
        );
        assert!(interim.divisions[0]
            .rows
            .iter()
            .all(|row| row.place.is_none()));
        mat.handle(
            MatCommand::OpenReround {
                division,
                contested_place: 1,
                basis: ReroundBasis::DrawnStrike(1),
                target_boards: None,
            },
            UnixMillis(3),
        )
        .unwrap();
        for (entrant, points) in [(red, 11), (blue, 9)] {
            mat.handle(
                MatCommand::SetStrike {
                    division,
                    entrant,
                    round_no: 2,
                    strike_no: 1,
                    result: StrikeResult::Points(points),
                },
                UnixMillis(4),
            )
            .unwrap();
        }
        let unavailable = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut offline = client.clone();
        offline.server = unavailable.local_addr().unwrap();
        drop(unavailable);
        assert!(offline.send().is_err());
        let secretary_store = Store::open(&secretary).unwrap();
        assert_eq!(secretary_store.load_outbox().unwrap().len(), 2);
        assert_eq!(client.send().unwrap(), 3);
        assert_eq!(client.send().unwrap(), 0);
        let report = crate::secretary_reports::load(&secretary, champ_mat::Lang::Ru).unwrap();
        assert!(report.provisional);
        mat.handle(
            MatCommand::SetScoredClosed {
                division,
                closed: true,
            },
            UnixMillis(5),
        )
        .unwrap();
        assert_eq!(client.send().unwrap(), 1);
        assert_eq!(client.send().unwrap(), 0);
        let (_, _, list) = secretary_store.load_division(division).unwrap();
        let list = list.unwrap();
        assert!(list.closed);
        assert_eq!(list.leaderboard()[0].id, red);
        assert_eq!(secretary_store.load_outbox().unwrap().len(), 6);
        let report = crate::secretary_reports::load(&secretary, champ_mat::Lang::Ru).unwrap();
        assert!(!report.provisional);
        assert_eq!(
            report.divisions[0].state,
            champ_core::DivisionState::Finished
        );
        let stats = crate::secretary_statistics::load(&secretary, champ_mat::Lang::Ru).unwrap();
        assert_eq!(stats.categories[0].discipline, "powerMeter");
        assert_eq!(stats.categories[0].mat, Some(2));
        assert_eq!(
            stats.categories[0]
                .rows
                .iter()
                .filter(|row| row.medal.is_some())
                .count(),
            2
        );

        let backup = dir.path().join("power-backup.champ");
        crate::commands::copy_tournament(&secretary, &backup).unwrap();
        let restored = Store::open(&backup).unwrap();
        let (_, _, restored_list) = restored.load_division(division).unwrap();
        assert_eq!(restored_list.unwrap(), list);
        assert_eq!(restored.load_outbox().unwrap().len(), 6);
    }

    pub(crate) fn prepare_power_trial(path: &Path) {
        use crate::{secretary, secretary_excel::SignupRow};
        let mut input: secretary::SecretaryInput = serde_json::from_value(serde_json::json!({
            "name": "Сила удара — тест сети и доппопытки",
            "signups": "",
            "date": { "year": 2026, "month": 11, "day": 22 },
            "categoryRules": "Силомер — тест\tindividual\tM\t0\t\t\t\tСиломер\t\t\t\t1"
        }))
        .unwrap();
        for (row_no, name, club) in [(1, "Иван Тестов", "Север"), (2, "Пётр Примеров", "Юг")]
        {
            input.signup_rows.push(SignupRow {
                row_no,
                full_name: name.into(),
                club: club.into(),
                birth_date: "2010-01-01".into(),
                sex: "М".into(),
                tech_qual: "6 гуп".into(),
                disciplines: "Силомер".into(),
                ..SignupRow::default()
            });
        }
        let preview = secretary::preview(input.clone()).unwrap();
        assert_eq!(preview.divisions.len(), 1);
        assert_eq!(preview.divisions[0].athlete_count, 2);
        input
            .mat_by_division
            .insert(preview.divisions[0].id.clone(), 2);
        secretary::prepare(path, input).unwrap();
    }

    #[test]
    fn a_scored_result_from_a_mat_reaches_the_secretary_list() {
        let dir = tempfile::tempdir().unwrap();
        let secretary = prepared(
            dir.path(),
            "scored.champ",
            3,
            json!({"discipline": "scored"}),
        );
        let store = Store::open(&secretary).unwrap();
        let division = store.list_divisions_on_mat(3).unwrap()[0];
        let (_, bracket, list) = store.load_division(division).unwrap();
        assert!(
            bracket.is_none(),
            "a scored event has a list, not a bracket"
        );
        let entrant = list.unwrap().rows[0].entrant;
        drop(store);
        let row = OutboxItem {
            id: format!("{}-strike-1-{}-1", division.0, entrant.0),
            at: UnixMillis(1),
            division,
            bout: BoutKey::Main { round: 0, pair: 0 },
            attempt_seq: 1,
            journal: String::new(),
            payload_json: json!({
                "kind": "strike",
                "entrant": entrant,
                "round_no": 1,
                "strike_no": 1,
                "result": {"Points": 4}
            })
            .to_string(),
        };
        assert_eq!(
            apply_results(&secretary, 3, vec![row.clone().into()]).unwrap(),
            1
        );
        assert_eq!(apply_results(&secretary, 3, vec![row.into()]).unwrap(), 0);
        let store = Store::open(&secretary).unwrap();
        let (_, _, list) = store.load_division(division).unwrap();
        let list = list.unwrap();
        assert!(
            list.rows.iter().any(
                |r| r.entrant == entrant && r.strikes.get(&1) == Some(&StrikeResult::Points(4))
            ),
            "the strike is in the list"
        );
        assert_eq!(
            store.load_outbox().unwrap().len(),
            1,
            "one result was stored"
        );
    }

    #[test]
    fn a_cancelled_result_takes_its_attempt_back_once() {
        let dir = tempfile::tempdir().unwrap();
        let secretary = prepared(dir.path(), "cancel.champ", 2, serde_json::Value::Null);
        let store = Store::open(&secretary).unwrap();
        let division = store.list_divisions_on_mat(2).unwrap()[0];
        let (_, Some(bracket), _) = store.load_division(division).unwrap() else {
            panic!("a sparring group has a bracket")
        };
        let bout = bracket.pending_bouts()[0];
        drop(store);
        let attempt = Attempt {
            seq: 1,
            scores: AttemptScores::None,
            outcome: AttemptOutcome::Winner {
                side: Side::Red,
                method: WinMethod::OpponentNoShow,
            },
            duration_seconds: None,
        };
        let result = OutboxItem {
            id: format!("{}-1-0-1", division.0),
            at: UnixMillis(1),
            division,
            bout,
            attempt_seq: 1,
            journal: "training.jnl".into(),
            payload_json: json!({"kind": "attempt", "attempt": attempt}).to_string(),
        };
        assert_eq!(
            apply_results(&secretary, 2, vec![result.clone().into()]).unwrap(),
            1
        );
        let cancel = OutboxItem {
            id: format!("{}-1-0-1-cancel-1", division.0),
            at: UnixMillis(2),
            division,
            bout,
            attempt_seq: 1,
            journal: "training.jnl".into(),
            payload_json: json!({"kind": "cancelled", "cancels": [result.id]}).to_string(),
        };
        assert_eq!(
            apply_results(&secretary, 2, vec![cancel.into()]).unwrap(),
            1
        );
        let store = Store::open(&secretary).unwrap();
        let (_, Some(bracket), _) = store.load_division(division).unwrap() else {
            panic!()
        };
        assert_eq!(
            bracket.bouts[&bout].winner, None,
            "the attempt is taken back"
        );
        assert_eq!(bracket.bouts[&bout].attempts.len(), 0);
    }

    #[test]
    fn queued_result_is_delivered_once_after_both_apps_restart() {
        let dir = tempfile::tempdir().unwrap();
        let secretary = prepared(dir.path(), "secretary.champ", 2, serde_json::Value::Null);
        let operator = dir.path().join("operator.champ");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let host = Host::serve(
            secretary.clone(),
            listener.try_clone().unwrap(),
            address.ip(),
        )
        .unwrap();
        let code = host.info.code.clone();
        let client = join(&address.to_string(), &code, 2, operator.clone()).unwrap();
        let rejected = request(
            address,
            &Request::Resume {
                code: code.clone(),
                mat: 3,
            },
        );
        assert_eq!(
            rejected.unwrap_err(),
            "This mat has not paired with the secretary"
        );
        drop(client);
        drop(host);

        let mut mat = Store::open(&operator).unwrap();
        let id = mat.list_divisions_on_mat(2).unwrap()[0];
        let (division, bracket, _) = mat.load_division(id).unwrap();
        let mut bracket = bracket.unwrap();
        let bout = bracket.pending_bouts()[0];
        let attempt = Attempt {
            seq: 1,
            scores: AttemptScores::None,
            outcome: AttemptOutcome::Winner {
                side: Side::Red,
                method: WinMethod::OpponentNoShow,
            },
            duration_seconds: None,
        };
        bracket.record_attempt(bout, attempt.clone()).unwrap();
        mat.save_bout_result(
            &division,
            &bracket,
            &[OutboxItem {
                id: "offline-attempt".into(),
                division: id,
                bout,
                attempt_seq: 1,
                journal: "training.jnl".into(),
                at: UnixMillis(1),
                payload_json: json!({"kind":"attempt","attempt":attempt}).to_string(),
            }],
        )
        .unwrap();
        drop(mat);
        assert!(Store::open(&secretary)
            .unwrap()
            .load_outbox()
            .unwrap()
            .is_empty());

        let host = Host::serve(secretary.clone(), listener, address.ip()).unwrap();
        assert_eq!(host.info.code, code);
        let client = Client::restored(operator.clone()).unwrap();
        let foreground = client.clone();
        let first = thread::spawn(move || foreground.send().unwrap());
        assert_eq!(client.send().unwrap() + first.join().unwrap(), 1);
        assert_eq!(Client::restored(operator).unwrap().send().unwrap(), 0);

        let saved = Store::open(&secretary).unwrap();
        let (_, bracket, _) = saved.load_division(id).unwrap();
        let bout = bracket.unwrap().bouts.remove(&bout).unwrap();
        assert_eq!(bout.winner, Some(Side::Red));
        assert_eq!(bout.attempts.len(), 1);
        assert_eq!(saved.load_outbox().unwrap().len(), 1);
    }

    #[test]
    fn accepted_stream_waits_for_a_delayed_request() {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let _host = Host::serve(dir.path().join("unused.champ"), listener, address.ip()).unwrap();
        let mut stream = TcpStream::connect(address).unwrap();
        configure(&stream).unwrap();
        thread::sleep(Duration::from_millis(150));
        stream.write_all(MAGIC).unwrap();
        let request = Request::Join {
            code: "invalid".into(),
            mat: 2,
        };
        write_packet(&mut stream, &serde_json::to_vec(&request).unwrap()).unwrap();
        let mut status = [1];
        stream.read_exact(&mut status).unwrap();
        assert_eq!(status, [0]);
        assert_eq!(
            read_packet(&mut stream, MAX_REQUEST).unwrap(),
            b"Invalid pairing code"
        );
    }

    #[test]
    fn connected_mat_returns_one_winner_to_secretary_bracket() {
        let dir = tempfile::tempdir().unwrap();
        let secretary = dir.path().join("secretary.champ");
        let operator = dir.path().join("operator.champ");
        let mut input: crate::secretary::SecretaryInput = serde_json::from_value(json!({
            "name": "LAN rehearsal",
            "signups": "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60"
        }))
        .unwrap();
        let preview = crate::secretary::preview(input.clone()).unwrap();
        let group = preview.divisions.first().unwrap().id.clone();
        input.mat_by_division.insert(group, 2);
        crate::secretary::prepare(&secretary, input).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::serve(secretary.clone(), listener, "127.0.0.1".parse().unwrap()).unwrap();
        let original = Store::open(&secretary).unwrap();
        let division = original.list_divisions_on_mat(2).unwrap()[0];
        let (_, Some(bracket), _) = original.load_division(division).unwrap() else {
            panic!()
        };
        let bout = bracket.pending_bouts()[0];
        drop(original);
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "lan::tests::lan_mat_child", "--ignored"])
            .env("CHAMPTKD_LAN_TEST_ADDRESS", &host.info.address)
            .env("CHAMPTKD_LAN_TEST_CODE", &host.info.code)
            .env("CHAMPTKD_LAN_TEST_PATH", operator)
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stdout)
        );
        let saved = Store::open(&secretary).unwrap();
        let (_, Some(final_bracket), _) = saved.load_division(division).unwrap() else {
            panic!()
        };
        assert_eq!(final_bracket.bouts[&bout].winner, Some(Side::Red));
        assert_eq!(final_bracket.bouts[&bout].attempts.len(), 1);
        assert_eq!(saved.load_outbox().unwrap().len(), 1);
        let visible = crate::secretary::load_live_brackets(&secretary).unwrap();
        let visible = serde_json::to_string(&visible).unwrap();
        assert!(visible.contains("\"winner\":\""));
    }

    #[test]
    #[ignore = "spawned by connected_mat_returns_one_winner_to_secretary_bracket"]
    fn lan_mat_child() {
        let address = std::env::var("CHAMPTKD_LAN_TEST_ADDRESS").unwrap();
        let code = std::env::var("CHAMPTKD_LAN_TEST_CODE").unwrap();
        let operator = PathBuf::from(std::env::var_os("CHAMPTKD_LAN_TEST_PATH").unwrap());
        let client = join(&address, &code, 2, operator.clone()).unwrap();
        assert!(crate::secretary::load(&operator).is_err());
        let mut mat = Store::open(&operator).unwrap();
        let division = mat.list_divisions_on_mat(2).unwrap()[0];
        let (d, Some(mut bracket), _) = mat.load_division(division).unwrap() else {
            panic!()
        };
        let bout = bracket.pending_bouts()[0];
        let BoutKey::Main { round, pair } = bout else {
            panic!()
        };
        let attempt = Attempt {
            seq: 1,
            scores: AttemptScores::None,
            outcome: AttemptOutcome::Winner {
                side: Side::Red,
                method: WinMethod::OpponentNoShow,
            },
            duration_seconds: None,
        };
        bracket.record_attempt(bout, attempt.clone()).unwrap();
        let item = OutboxItem {
            id: format!("{}-{round}-{pair}-1", division.0),
            division,
            bout,
            attempt_seq: 1,
            journal: "training.jnl".into(),
            at: UnixMillis(1),
            payload_json: json!({"kind":"attempt","attempt":attempt}).to_string(),
        };
        mat.save_bout_result(&d, &bracket, std::slice::from_ref(&item))
            .unwrap();
        let unavailable = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut offline = client.clone();
        offline.server = unavailable.local_addr().unwrap();
        drop(unavailable);
        assert!(offline.send().is_err());
        assert_eq!(mat.load_outbox().unwrap().len(), 1);
        assert_eq!(client.send().unwrap(), 1);
        let retry = Request::Results {
            token: client
                .token
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
            mat: 2,
            rows: vec![item.into()],
        };
        assert_eq!(
            request(client.server, &retry).unwrap().1,
            0u32.to_be_bytes()
        );
    }
}
