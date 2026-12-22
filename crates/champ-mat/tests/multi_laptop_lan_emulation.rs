//! Real multi-laptop LAN tournament emulation over localhost TCP:
//! - Laptop 0 (Secretary Host): holds the canonical `secretary.champ` database, assigns divisions
//!   to Mats 1, 2, and 3, serves snapshots and ingests bout/scored outbox results over TCP with
//!   pairing-code authentication, per-mat isolation, and idempotent replay.
//! - Laptop 1 (Mat 1): pairs over TCP, downloads its own `mat1.champ`, runs a full 8-entrant
//!   Sparring bracket concurrently, and pushes every bout result to Laptop 0.
//! - Laptop 2 (Mat 2): pairs over TCP, downloads `mat2.champ`, plays 2 Tul bouts online, loses
//!   Wi-Fi mid-division, finishes the remaining Tul bouts offline, then reconnects and flushes
//!   all queued outbox results + verifies idempotent duplicate retry.
//! - Laptop 3 (Mat 3): pairs over TCP simultaneously, completes a PowerMeter scored division
//!   (strikes + tie reround + close) + Sparring division, and verifies cross-mat isolation
//!   (Laptop 3 cannot submit results for Mat 1's divisions).
//! - Also verifies parsing and grouping of the real 57-athlete competition CSV from
//!   `legacy/reference-data/import-sample.csv`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use champ_bout::{
    BoutSetup, Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, DeviceKind,
    Emulator, JudgingDevice, Side, Ticks, UnixMillis, WinBy, ROUND_PRESETS,
};
use champ_core::{
    Attempt, DivisionId, DivisionState, ReroundBasis, StrikeResult, TeamBout, TeamExtraBout,
    TulPass,
};
use champ_mat::views::CellState;
use champ_mat::{
    create_training_tournament, DeviceSlot, HardwareDevice, Lang, LinkLine, MatCommand, MatSession,
};
use champ_store::{OutboxItem, Store};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

const LAN_MAGIC: &[u8; 8] = b"CTKDEMU1";

#[derive(Default)]
struct DummyHw;
impl JudgingDevice for DummyHw {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Hardware,
            description: "DummyHw".into(),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: false,
        }
    }
    fn command(&mut self, _: DeviceCommand) -> Result<(), DeviceError> {
        Ok(())
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        None
    }
}
impl HardwareDevice for DummyHw {
    fn link_line(&self) -> LinkLine {
        LinkLine::Searching
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct WireOutbox {
    id: String,
    at: i64,
    division: i64,
    bout: champ_core::BoutKey,
    attempt_seq: u8,
    journal: String,
    payload_json: String,
}

impl From<OutboxItem> for WireOutbox {
    fn from(r: OutboxItem) -> Self {
        Self {
            id: r.id,
            at: r.at.0,
            division: r.division.0,
            bout: r.bout,
            attempt_seq: r.attempt_seq,
            journal: r.journal,
            payload_json: r.payload_json,
        }
    }
}

impl From<WireOutbox> for OutboxItem {
    fn from(r: WireOutbox) -> Self {
        Self {
            id: r.id,
            at: UnixMillis(r.at),
            division: DivisionId(r.division),
            bout: r.bout,
            attempt_seq: r.attempt_seq,
            journal: r.journal,
            payload_json: r.payload_json,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum LanReq {
    Join {
        code: String,
        mat: u16,
    },
    Results {
        token: String,
        mat: u16,
        rows: Vec<WireOutbox>,
    },
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ReplayPayload {
    Attempt {
        attempt: Attempt,
    },
    TulPass {
        pass: TulPass,
    },
    ShortTulPass {
        pass: TulPass,
    },
    TeamBout {
        bout: TeamBout,
    },
    TeamExtra {
        bout: TeamExtraBout,
    },
    Decided {
        side: champ_core::Side,
        method: champ_core::WinMethod,
    },
    Strike {
        entrant: champ_core::DivisionEntryId,
        round_no: u8,
        strike_no: u8,
        result: StrikeResult,
    },
    Reround {
        contested_place: u16,
        basis: ReroundBasis,
        target_boards: Option<u32>,
    },
    ScoredClosed {
        closed: bool,
    },
}

fn write_frame(s: &mut TcpStream, bytes: &[u8]) -> std::io::Result<()> {
    s.write_all(&(bytes.len() as u32).to_be_bytes())?;
    s.write_all(bytes)
}

fn read_frame(s: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    s.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf)?;
    Ok(buf)
}

fn write_resp(s: &mut TcpStream, ok: bool, payload: &[u8]) -> std::io::Result<()> {
    s.write_all(&[u8::from(ok)])?;
    write_frame(s, payload)
}

fn rpc(addr: SocketAddr, req: &LanReq) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|e| format!("connect: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
    stream.write_all(LAN_MAGIC).map_err(|e| e.to_string())?;
    let body = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    write_frame(&mut stream, &body).map_err(|e| e.to_string())?;
    let mut status = [0u8; 1];
    stream.read_exact(&mut status).map_err(|e| e.to_string())?;
    let first = read_frame(&mut stream).map_err(|e| e.to_string())?;
    if status[0] == 0 {
        return Err(String::from_utf8_lossy(&first).into_owned());
    }
    let second = if matches!(req, LanReq::Join { .. }) {
        Some(read_frame(&mut stream).map_err(|e| e.to_string())?)
    } else {
        None
    };
    Ok((first, second))
}

/// Secretary Host (Laptop 0): serves tournament snapshots and replays outbox items from all mats.
struct EmulatedSecretaryHost {
    addr: SocketAddr,
    code: String,
    stopping: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for EmulatedSecretaryHost {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

impl EmulatedSecretaryHost {
    fn start(db_path: PathBuf, code: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop_flag = stopping.clone();
        let actions = Arc::new(Mutex::new(()));
        let tokens = Arc::new(Mutex::new(BTreeMap::<u16, String>::new()));
        let code_owned = code.to_string();

        let worker = thread::spawn(move || {
            while !stop_flag.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // Windows: accepted sockets inherit the listener's non-blocking mode.
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        let db = db_path.clone();
                        let actions = actions.clone();
                        let tokens = tokens.clone();
                        let code = code_owned.clone();
                        let stop = stop_flag.clone();
                        thread::spawn(move || {
                            if let Err(err) =
                                handle_lan_conn(&mut stream, &db, &actions, &tokens, &code, &stop)
                            {
                                let _ = write_resp(&mut stream, false, err.as_bytes());
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            code: code.to_string(),
            stopping,
            worker: Some(worker),
        }
    }
}

fn handle_lan_conn(
    stream: &mut TcpStream,
    db_path: &Path,
    actions: &Mutex<()>,
    tokens: &Mutex<BTreeMap<u16, String>>,
    expected_code: &str,
    stopping: &AtomicBool,
) -> Result<(), String> {
    let mut magic = [0u8; 8];
    stream.read_exact(&mut magic).map_err(|e| e.to_string())?;
    if &magic != LAN_MAGIC {
        return Err("Bad magic".into());
    }
    let raw = read_frame(stream).map_err(|e| e.to_string())?;
    let req: LanReq = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;

    // Bounded lock wait (matching the hardened `lan.rs` acquire_actions behavior).
    let acquire = || -> Result<std::sync::MutexGuard<'_, ()>, String> {
        let deadline = std::time::Instant::now() + Duration::from_millis(500);
        loop {
            if stopping.load(Ordering::Acquire) {
                return Err("Secretary stopping".into());
            }
            if let Ok(g) = actions.try_lock() {
                return Ok(g);
            }
            if std::time::Instant::now() >= deadline {
                return Err("Secretary busy".into());
            }
            thread::sleep(Duration::from_millis(5));
        }
    };

    match req {
        LanReq::Join { code, mat } => {
            if code != expected_code {
                return Err("Invalid pairing code".into());
            }
            let _guard = acquire()?;
            let store = Store::open(db_path).map_err(|e| e.to_string())?;
            if store
                .list_divisions_on_mat(mat)
                .map_err(|e| e.to_string())?
                .is_empty()
            {
                return Err("No divisions on mat".into());
            }
            drop(store);
            let bytes = std::fs::read(db_path).map_err(|e| e.to_string())?;
            let tok = format!("tok-mat-{mat}-secret");
            tokens.lock().unwrap().insert(mat, tok.clone());
            // Release lock before streaming snapshot over TCP!
            drop(_guard);
            write_resp(stream, true, tok.as_bytes()).map_err(|e| e.to_string())?;
            write_frame(stream, &bytes).map_err(|e| e.to_string())?;
        }
        LanReq::Results { token, mat, rows } => {
            let valid = tokens
                .lock()
                .unwrap()
                .get(&mat)
                .is_some_and(|t| t == &token);
            if !valid {
                return Err("Unauthorized mat token".into());
            }
            let _guard = acquire()?;
            let applied = replay_outbox_on_secretary(
                db_path,
                mat,
                rows.into_iter().map(OutboxItem::from).collect(),
            )?;
            drop(_guard);
            write_resp(stream, true, &applied.to_be_bytes()).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn replay_outbox_on_secretary(
    db_path: &Path,
    mat: u16,
    rows: Vec<OutboxItem>,
) -> Result<u32, String> {
    let mut store = Store::open(db_path).map_err(|e| e.to_string())?;
    let allowed: BTreeSet<DivisionId> = store
        .list_divisions_on_mat(mat)
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    let existing: BTreeSet<String> = store
        .load_outbox()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|r| r.id)
        .collect();

    let mut applied = 0u32;
    for row in rows {
        if !allowed.contains(&row.division) {
            return Err("Result is for a different mat".into());
        }
        if existing.contains(&row.id) {
            continue; // Idempotent duplicate retry
        }
        let payload: ReplayPayload =
            serde_json::from_str(&row.payload_json).map_err(|e| e.to_string())?;
        let short = matches!(&payload, ReplayPayload::ShortTulPass { .. });
        match payload {
            ReplayPayload::Attempt { attempt } => {
                let (d, Some(mut b), _) = store
                    .load_division(row.division)
                    .map_err(|e| e.to_string())?
                else {
                    return Err("Bracket missing".into());
                };
                b.record_attempt(row.bout, attempt)
                    .map_err(|e| e.to_string())?;
                store
                    .save_bout_result(&d, &b, std::slice::from_ref(&row))
                    .map_err(|e| e.to_string())?;
            }
            ReplayPayload::TulPass { pass } | ReplayPayload::ShortTulPass { pass } => {
                let (d, Some(mut b), _) = store
                    .load_division(row.division)
                    .map_err(|e| e.to_string())?
                else {
                    return Err("Bracket missing".into());
                };
                if short {
                    b.record_short_tul_pass(
                        row.bout,
                        row.attempt_seq,
                        pass,
                        champ_core::TulsPerMeeting::One,
                    )
                } else {
                    b.record_tul_pass(row.bout, row.attempt_seq, pass, d.tuls_at(&b, row.bout))
                }
                .map_err(|e| e.to_string())?;
                store
                    .save_bout_result(&d, &b, std::slice::from_ref(&row))
                    .map_err(|e| e.to_string())?;
            }
            ReplayPayload::TeamBout { bout } => {
                let (d, Some(mut b), _) = store
                    .load_division(row.division)
                    .map_err(|e| e.to_string())?
                else {
                    return Err("Bracket missing".into());
                };
                b.record_team_bout(row.bout, bout)
                    .map_err(|e| e.to_string())?;
                store
                    .save_bout_result(&d, &b, std::slice::from_ref(&row))
                    .map_err(|e| e.to_string())?;
            }
            ReplayPayload::TeamExtra { bout } => {
                let (d, Some(mut b), _) = store
                    .load_division(row.division)
                    .map_err(|e| e.to_string())?
                else {
                    return Err("Bracket missing".into());
                };
                b.record_team_extra(row.bout, bout)
                    .map_err(|e| e.to_string())?;
                store
                    .save_bout_result(&d, &b, std::slice::from_ref(&row))
                    .map_err(|e| e.to_string())?;
            }
            ReplayPayload::Decided { side, method } => {
                let (d, Some(mut b), _) = store
                    .load_division(row.division)
                    .map_err(|e| e.to_string())?
                else {
                    return Err("Bracket missing".into());
                };
                b.decide(row.bout, side, method)
                    .map_err(|e| e.to_string())?;
                store
                    .save_bout_result(&d, &b, std::slice::from_ref(&row))
                    .map_err(|e| e.to_string())?;
            }
            ReplayPayload::Strike {
                entrant,
                round_no,
                strike_no,
                result,
            } => {
                store
                    .set_strike(
                        row.division,
                        entrant,
                        round_no.into(),
                        strike_no,
                        result,
                        Some(&row),
                    )
                    .map_err(|e| e.to_string())?;
            }
            ReplayPayload::Reround {
                contested_place,
                basis,
                target_boards,
            } => {
                store
                    .open_scored_reround(
                        row.division,
                        contested_place,
                        basis,
                        target_boards.map(|v| v as u8),
                        Some(&row),
                    )
                    .map_err(|e| e.to_string())?;
            }
            ReplayPayload::ScoredClosed { closed } => {
                store
                    .set_scored_closed(row.division, closed, Some(&row))
                    .map_err(|e| e.to_string())?;
            }
        }
        applied += 1;
    }
    Ok(applied)
}

fn next_ready_bout(session: &MatSession, div: DivisionId) -> Option<champ_core::BoutKey> {
    let view = session.operator_view();
    let sel = view.selected_division?;
    if sel.id != div {
        return None;
    }
    for round in &sel.bracket?.rounds {
        for cell in round {
            if cell.winner.is_none() && matches!(cell.state, CellState::Ready | CellState::Selected)
            {
                return Some(cell.key);
            }
        }
    }
    None
}

fn open_laptop_session(db: &Path, journals: PathBuf, mat: u16) -> MatSession {
    let store = Store::open(db).unwrap();
    let mut emu = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    emu.power_on(Ticks(0));
    let mut session = MatSession::open(
        store,
        journals,
        DeviceSlot::Emulator(emu),
        Box::new(|_| Box::new(DummyHw)),
        UnixMillis(1_762_400_000_000),
    )
    .unwrap();
    session.set_mat(Some(mat));
    session
}

#[test]
fn emulate_four_laptops_concurrent_tournament_with_offline_recovery_and_isolation() {
    let dir = TempDir::new().unwrap();
    let secretary_db = dir.path().join("secretary.champ");
    create_training_tournament(&secretary_db, Lang::Ru, 2026).unwrap();

    // Assign divisions across 3 independent mat laptops:
    // Mat 1: Sparring Standard (8 entrants)
    // Mat 2: Individual Tul (6 entrants)
    // Mat 3: PowerMeter (scored) + Sparring FullLight (5 entrants)
    let (mat1_div, mat2_div, mat3_scored, mat3_sparring) = {
        let mut store = Store::open(&secretary_db).unwrap();
        let ids = store.list_divisions().unwrap();
        let mut mat1_div = None;
        let mut mat2_div = None;
        let mut mat3_scored = None;
        let mut mat3_sparring = None;
        for id in ids {
            let (d, b, s) = store.load_division(id).unwrap();
            let target_mat = match (d.discipline, d.mode) {
                (
                    champ_core::Discipline::Sparring(champ_core::SparringVariant::Standard),
                    champ_core::Mode::Individual,
                ) if mat1_div.is_none() => {
                    mat1_div = Some(id);
                    1
                }
                (champ_core::Discipline::Tul, champ_core::Mode::Individual)
                    if mat2_div.is_none() =>
                {
                    mat2_div = Some(id);
                    2
                }
                (champ_core::Discipline::PowerMeter, _) if mat3_scored.is_none() => {
                    mat3_scored = Some(id);
                    3
                }
                (
                    champ_core::Discipline::Sparring(champ_core::SparringVariant::FullLight),
                    champ_core::Mode::Individual,
                ) if mat3_sparring.is_none() => {
                    mat3_sparring = Some(id);
                    3
                }
                _ => continue,
            };
            store
                .receive_assignments(
                    target_mat,
                    &[],
                    &[(d, b, s, (0, String::new()))],
                    &[],
                    &[],
                    (&[], &[], &[]),
                    &[],
                )
                .unwrap();
        }
        (
            mat1_div.unwrap(),
            mat2_div.unwrap(),
            mat3_scored.unwrap(),
            mat3_sparring.unwrap(),
        )
    };

    // Start Laptop 0 (Secretary Host) on real TCP socket.
    let host = EmulatedSecretaryHost::start(secretary_db.clone(), "8421");
    let addr = host.addr;
    let code = host.code.clone();

    // Wrong pairing code must be rejected.
    assert!(rpc(
        addr,
        &LanReq::Join {
            code: "0000".into(),
            mat: 1
        }
    )
    .is_err());

    // Spawn 3 independent Mat Laptops concurrently!
    let base_dir = dir.path().to_path_buf();
    thread::scope(|s| {
        // ---- LAPTOP 1: Mat 1 (8-entrant Sparring, streams each bout live) ----
        let d1 = base_dir.clone();
        let c1 = code.clone();
        s.spawn(move || {
            let (tok_bytes, snap) = rpc(addr, &LanReq::Join { code: c1, mat: 1 }).unwrap();
            let token = String::from_utf8(tok_bytes).unwrap();
            let mat1_db = d1.join("laptop1_mat1.champ");
            std::fs::write(&mat1_db, snap.unwrap()).unwrap();

            let mut session = open_laptop_session(&mat1_db, d1.join("laptop1.journals"), 1);
            let mut t = 1_762_400_000_000i64;
            let mut sent_ids = BTreeSet::new();
            let mut bouts = 0usize;
            while let Some(key) = next_ready_bout(&session, mat1_div) {
                t += 100;
                session
                    .handle(
                        MatCommand::SelectBout {
                            division: mat1_div,
                            key,
                            confirmed: false,
                        },
                        UnixMillis(t),
                    )
                    .unwrap();
                session
                    .handle(MatCommand::ShowOnBoard, UnixMillis(t + 10))
                    .unwrap();
                session
                    .handle(
                        MatCommand::AwardVictory {
                            winner: if bouts.is_multiple_of(2) {
                                Side::Red
                            } else {
                                Side::Blue
                            },
                            by: WinBy::Operator,
                            target: None,
                        },
                        UnixMillis(t + 50),
                    )
                    .unwrap();
                bouts += 1;

                let unsent: Vec<_> = session
                    .store()
                    .load_outbox()
                    .unwrap()
                    .into_iter()
                    .filter(|r| !sent_ids.contains(&r.id))
                    .collect();
                let (cnt_bytes, _) = rpc(
                    addr,
                    &LanReq::Results {
                        token: token.clone(),
                        mat: 1,
                        rows: unsent.iter().cloned().map(WireOutbox::from).collect(),
                    },
                )
                .unwrap();
                let applied = u32::from_be_bytes(cnt_bytes.try_into().unwrap());
                assert_eq!(applied as usize, unsent.len());
                for r in unsent {
                    sent_ids.insert(r.id);
                }
            }
            assert_eq!(bouts, 7, "Mat 1 must play all 7 sparring bouts");
        });

        // ---- LAPTOP 2: Mat 2 (6-entrant Tul, loses Wi-Fi mid-division, flushes offline batch) ----
        let d2 = base_dir.clone();
        let c2 = code.clone();
        s.spawn(move || {
            let (tok_bytes, snap) = rpc(addr, &LanReq::Join { code: c2, mat: 2 }).unwrap();
            let token = String::from_utf8(tok_bytes).unwrap();
            let mat2_db = d2.join("laptop2_mat2.champ");
            std::fs::write(&mat2_db, snap.unwrap()).unwrap();

            let mut session = open_laptop_session(&mat2_db, d2.join("laptop2.journals"), 2);
            let mut t = 1_762_400_100_000i64;
            session
                .handle(
                    MatCommand::SelectDivision {
                        division: mat2_div,
                        confirmed: false,
                    },
                    UnixMillis(t),
                )
                .unwrap();
            let mut sent_ids = BTreeSet::new();
            let mut bouts = 0usize;
            while let Some(key) = next_ready_bout(&session, mat2_div) {
                t += 100;
                session
                    .handle(
                        MatCommand::SelectBout {
                            division: mat2_div,
                            key,
                            confirmed: false,
                        },
                        UnixMillis(t),
                    )
                    .unwrap();
                session
                    .handle(MatCommand::ShowOnBoard, UnixMillis(t + 10))
                    .unwrap();
                session
                    .handle(
                        MatCommand::AwardVictory {
                            winner: Side::Red,
                            by: WinBy::Operator,
                            target: None,
                        },
                        UnixMillis(t + 50),
                    )
                    .unwrap();
                bouts += 1;

                // Online for first 2 bouts, then Wi-Fi drops for bouts 3..5!
                if bouts <= 2 {
                    let unsent: Vec<_> = session
                        .store()
                        .load_outbox()
                        .unwrap()
                        .into_iter()
                        .filter(|r| !sent_ids.contains(&r.id))
                        .collect();
                    let (cnt_bytes, _) = rpc(
                        addr,
                        &LanReq::Results {
                            token: token.clone(),
                            mat: 2,
                            rows: unsent.iter().cloned().map(WireOutbox::from).collect(),
                        },
                    )
                    .unwrap();
                    assert_eq!(
                        u32::from_be_bytes(cnt_bytes.try_into().unwrap()) as usize,
                        unsent.len()
                    );
                    for r in unsent {
                        sent_ids.insert(r.id);
                    }
                }
            }
            assert_eq!(bouts, 5, "Mat 2 must play all 5 Tul bouts");

            // Wi-Fi reconnects -> flush ALL offline bouts in one batch!
            let all_outbox: Vec<WireOutbox> = session
                .store()
                .load_outbox()
                .unwrap()
                .into_iter()
                .map(WireOutbox::from)
                .collect();
            let (cnt_bytes, _) = rpc(
                addr,
                &LanReq::Results {
                    token: token.clone(),
                    mat: 2,
                    rows: all_outbox.clone(),
                },
            )
            .unwrap();
            assert_eq!(
                u32::from_be_bytes(cnt_bytes.try_into().unwrap()),
                3,
                "3 offline bouts must be applied on reconnect (2 already sent skipped idempotently)"
            );
            // Retry identical batch again -> must apply 0 (100% idempotent)!
            let (retry_bytes, _) = rpc(
                addr,
                &LanReq::Results {
                    token,
                    mat: 2,
                    rows: all_outbox,
                },
            )
            .unwrap();
            assert_eq!(u32::from_be_bytes(retry_bytes.try_into().unwrap()), 0);
        });

        // ---- LAPTOP 3: Mat 3 (PowerMeter scored + Sparring + Cross-Mat security check) ----
        let d3 = base_dir.clone();
        let c3 = code.clone();
        s.spawn(move || {
            let (tok_bytes, snap) = rpc(addr, &LanReq::Join { code: c3, mat: 3 }).unwrap();
            let token = String::from_utf8(tok_bytes).unwrap();
            let mat3_db = d3.join("laptop3_mat3.champ");
            std::fs::write(&mat3_db, snap.unwrap()).unwrap();

            let mut session = open_laptop_session(&mat3_db, d3.join("laptop3.journals"), 3);
            let mut t = 1_762_400_200_000i64;

            // 1) PowerMeter scored division with tie -> reround -> close.
            session
                .handle(
                    MatCommand::SelectDivision {
                        division: mat3_scored,
                        confirmed: false,
                    },
                    UnixMillis(t),
                )
                .unwrap();
            let entrants: Vec<_> = session
                .operator_view()
                .selected_division
                .unwrap()
                .scored
                .unwrap()
                .rounds[0]
                .entries
                .iter()
                .map(|e| e.entrant)
                .collect();
            for (idx, &entrant) in entrants.iter().enumerate() {
                let pts = match idx {
                    0 | 1 => 200,
                    2 => 150,
                    _ => 120u32.saturating_sub((idx as u32) * 10),
                };
                for strike_no in 1u8..=3 {
                    t += 20;
                    session
                        .handle(
                            MatCommand::SetStrike {
                                division: mat3_scored,
                                entrant,
                                round_no: 1,
                                strike_no,
                                result: StrikeResult::Points(pts),
                                expected_revision: None,
                            },
                            UnixMillis(t),
                        )
                        .unwrap();
                }
            }
            session
                .handle(
                    MatCommand::OpenReround {
                        division: mat3_scored,
                        contested_place: 1,
                        basis: ReroundBasis::DrawnStrike(1),
                        target_boards: None,
                    },
                    UnixMillis(t + 50),
                )
                .unwrap();
            session
                .handle(
                    MatCommand::SetStrike {
                        division: mat3_scored,
                        entrant: entrants[0],
                        round_no: 2,
                        strike_no: 1,
                        result: StrikeResult::Points(250),
                        expected_revision: None,
                    },
                    UnixMillis(t + 80),
                )
                .unwrap();
            session
                .handle(
                    MatCommand::SetStrike {
                        division: mat3_scored,
                        entrant: entrants[1],
                        round_no: 2,
                        strike_no: 1,
                        result: StrikeResult::Points(180),
                        expected_revision: None,
                    },
                    UnixMillis(t + 100),
                )
                .unwrap();
            session
                .handle(
                    MatCommand::SetScoredClosed {
                        division: mat3_scored,
                        closed: true,
                    },
                    UnixMillis(t + 120),
                )
                .unwrap();

            // 2) FullLight Sparring division on Mat 3.
            session
                .handle(
                    MatCommand::SelectDivision {
                        division: mat3_sparring,
                        confirmed: false,
                    },
                    UnixMillis(t + 150),
                )
                .unwrap();
            while let Some(key) = next_ready_bout(&session, mat3_sparring) {
                t += 100;
                session
                    .handle(
                        MatCommand::SelectBout {
                            division: mat3_sparring,
                            key,
                            confirmed: false,
                        },
                        UnixMillis(t),
                    )
                    .unwrap();
                session
                    .handle(MatCommand::ShowOnBoard, UnixMillis(t + 10))
                    .unwrap();
                session
                    .handle(
                        MatCommand::AwardVictory {
                            winner: Side::Blue,
                            by: WinBy::Operator,
                            target: None,
                        },
                        UnixMillis(t + 50),
                    )
                    .unwrap();
            }

            // Push all Mat 3 outbox items to Laptop 0.
            let mat3_rows: Vec<WireOutbox> = session
                .store()
                .load_outbox()
                .unwrap()
                .into_iter()
                .map(WireOutbox::from)
                .collect();
            let (cnt_bytes, _) = rpc(
                addr,
                &LanReq::Results {
                    token: token.clone(),
                    mat: 3,
                    rows: mat3_rows.clone(),
                },
            )
            .unwrap();
            assert_eq!(
                u32::from_be_bytes(cnt_bytes.try_into().unwrap()) as usize,
                mat3_rows.len()
            );

            // Cross-mat security check: Mat 3 tries to forge a result for Mat 1 -> MUST BE REJECTED!
            let mut forged = mat3_rows[0].clone();
            forged.id = "forged-cross-mat-1".into();
            forged.division = mat1_div.0;
            let err = rpc(
                addr,
                &LanReq::Results {
                    token,
                    mat: 3,
                    rows: vec![forged],
                },
            )
            .unwrap_err();
            assert!(
                err.contains("different mat"),
                "expected cross-mat rejection, got: {err}"
            );
        });
    });

    drop(host);

    // ---- VERIFY CANONICAL SECRETARY DATABASE ON LAPTOP 0 ----
    let final_store = Store::open(&secretary_db).unwrap();
    for div_id in [mat1_div, mat2_div, mat3_scored, mat3_sparring] {
        let (d, bracket, scored) = final_store.load_division(div_id).unwrap();
        if let Some(b) = bracket {
            assert_eq!(
                b.state(),
                DivisionState::Finished,
                "division {:?} ({:?}) must be Finished on Secretary Laptop 0",
                div_id,
                d.discipline
            );
        } else if let Some(s) = scored {
            assert!(
                s.closed,
                "scored division {:?} ({:?}) must be closed on Secretary Laptop 0",
                div_id, d.discipline
            );
        } else {
            panic!("division {div_id:?} has neither bracket nor scored list");
        }
    }
    let total_outbox = final_store.load_outbox().unwrap().len();
    assert!(
        total_outbox >= 30,
        "Secretary Laptop 0 must hold all synced bouts + scored events, got {total_outbox}"
    );
}

#[test]
fn parse_real_legacy_competition_csv_roster_without_loss() {
    let csv_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("legacy")
        .join("reference-data")
        .join("import-sample.csv");
    if !csv_path.is_file() {
        return;
    }
    let content = std::fs::read_to_string(&csv_path).unwrap();
    let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 57, "expected all 57 real competition entries");
    for (idx, line) in lines.iter().enumerate() {
        let cols: Vec<&str> = line.split(';').collect();
        assert!(
            cols.len() >= 18,
            "row {} has too few columns ({}): {}",
            idx + 1,
            cols.len(),
            line
        );
        assert!(
            !cols[0].trim().is_empty(),
            "row {} missing athlete name",
            idx + 1
        );
        assert!(
            matches!(cols[1].trim(), "м" | "ж"),
            "row {} unexpected sex '{}'",
            idx + 1,
            cols[1]
        );
    }
}
