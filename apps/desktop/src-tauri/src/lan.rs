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
use champ_core::{Attempt, BoutKey, DivisionId, Side, TulPass, WinMethod};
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
    mat: u16,
    token: String,
    sent: Arc<Mutex<BTreeSet<String>>>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Request {
    Join {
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
    Attempt { attempt: Attempt },
    TulPass { seq: u8, pass: TulPass },
    Decided { side: Side, method: WinMethod },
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
        let code = pairing_code()?;
        listener.set_nonblocking(true).map_err(message)?;
        let stopping = Arc::new(AtomicBool::new(false));
        let server_stopping = stopping.clone();
        let server_path = path.clone();
        let server_code = code.clone();
        let worker = thread::Builder::new()
            .name("secretary-lan".into())
            .spawn(move || {
                let mut mats = BTreeMap::new();
                while !server_stopping.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, peer)) if lan_ip(peer.ip()) => {
                            tracing::info!(%peer, "Secretary LAN accepted TCP connection");
                            if let Err(error) = configure(&stream).map_err(message).and_then(|()| {
                                handle(&mut stream, &server_path, &server_code, &mut mats)
                            }) {
                                tracing::warn!(%peer, %error, "Secretary LAN request failed");
                                if let Err(reply_error) =
                                    write_response(&mut stream, false, error.as_bytes())
                                {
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
    // On Windows, an accepted socket inherits the listener's non-blocking mode.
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

fn handle(
    stream: &mut TcpStream,
    path: &Path,
    code: &str,
    mats: &mut BTreeMap<u16, String>,
) -> Result<(), String> {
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
            if submitted != code {
                thread::sleep(Duration::from_secs(1));
                return Err("Invalid pairing code".into());
            }
            if mats.contains_key(&mat) {
                return Err("This mat is already connected".into());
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
            mats.insert(mat, session);
            tracing::info!(peer = ?stream.peer_addr(), mat, bytes = bytes.len(), "Secretary LAN sent tournament snapshot");
        }
        Request::Results { token, mat, rows } => {
            if mats.get(&mat) != Some(&token) {
                return Err("Mat pairing is no longer valid".into());
            }
            let count = apply_results(path, mat, rows)?;
            write_response(stream, true, &count.to_be_bytes()).map_err(message)?;
        }
    }
    Ok(())
}

pub(crate) fn join(address: &str, code: &str, mat: u16, path: PathBuf) -> Result<Client, String> {
    let ip = address.trim().parse::<IpAddr>();
    let server = match ip {
        Ok(ip) => SocketAddr::new(ip, PORT),
        Err(_) => address.trim().parse::<SocketAddr>().map_err(message)?,
    };
    if !lan_ip(server.ip()) {
        return Err("Use the secretary's local network address".into());
    }
    let (mut stream, session) = request(
        server,
        &Request::Join {
            code: code.trim().to_owned(),
            mat,
        },
    )?;
    let token = String::from_utf8(session).map_err(message)?;
    let bytes = read_packet(&mut stream, MAX_PACKET).map_err(message)?;
    fs::write(&path, bytes).map_err(message)?;
    let mut store = Store::open(&path).map_err(message)?;
    store.save_mat_state(None).map_err(message)?;
    let baseline = store
        .load_outbox()
        .map_err(message)?
        .into_iter()
        .map(|row| row.id)
        .collect();
    Ok(Client {
        path,
        server,
        mat,
        token,
        sent: Arc::new(Mutex::new(baseline)),
    })
}

impl Client {
    pub(crate) fn send(&self) -> Result<u32, String> {
        let mut sent = self
            .sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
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
        let request_packet = Request::Results {
            token: self.token.clone(),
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
    let mut by_division = BTreeMap::<DivisionId, Vec<OutboxItem>>::new();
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
        let expected_id = match row.bout {
            BoutKey::Main { round, pair } => {
                format!("{}-{round}-{pair}-{}", row.division.0, row.attempt_seq)
            }
            BoutKey::ThirdPlace => format!("{}-3rd-0-{}", row.division.0, row.attempt_seq),
        };
        if row.id != expected_id {
            return Err("This result type is not supported over the LAN yet".into());
        }
        if row.journal.is_empty()
            || row.journal.contains(['/', '\\'])
            || !row.journal.ends_with(".jnl")
        {
            return Err("Invalid result journal name".into());
        }
        by_division.entry(row.division).or_default().push(row);
    }
    let mut count = 0u32;
    for (division, rows) in by_division {
        let (division, bracket, _) = store.load_division(division).map_err(message)?;
        let mut bracket = bracket.ok_or("Only bouts with a bracket can be sent")?;
        for row in &rows {
            match serde_json::from_str(&row.payload_json).map_err(message)? {
                ResultPayload::Attempt { attempt } if attempt.seq == row.attempt_seq => {
                    bracket.record_attempt(row.bout, attempt).map_err(message)?;
                }
                ResultPayload::TulPass { seq, pass } if seq == row.attempt_seq => {
                    bracket
                        .record_tul_pass(row.bout, seq, pass, division.tuls_per_meeting)
                        .map_err(message)?;
                }
                ResultPayload::Decided { side, method } => {
                    bracket.decide(row.bout, side, method).map_err(message)?;
                }
                _ => return Err("Invalid result number".into()),
            }
        }
        store
            .save_bout_result(&division, &bracket, &rows)
            .map_err(message)?;
        count = count.saturating_add(u32::try_from(rows.len()).unwrap_or(u32::MAX));
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_core::{AttemptOutcome, AttemptScores};
    use serde_json::json;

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
        assert_eq!(host.info.code.len(), 6);
        assert!(host.info.code.bytes().all(|digit| digit.is_ascii_digit()));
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
        assert_eq!(client.send().unwrap(), 1);
        let retry = Request::Results {
            token: client.token.clone(),
            mat: 2,
            rows: vec![item.into()],
        };
        assert_eq!(
            request(client.server, &retry).unwrap().1,
            0u32.to_be_bytes()
        );
    }
}
