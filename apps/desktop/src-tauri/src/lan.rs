//! A secretary stream and independent mat copies. The canonical database is only opened
//! by its owner. A result is replayed against that owner's bracket, never copied over it.
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::Duration,
};

use crate::competition_logs::{self, Collection, Frame, Progress, Receipt, Upload};
use crate::mat_monitor::{Live, Seen};
use champ_bout::UnixMillis;
use champ_core::{
    Attempt, BoutKey, Bracket, BracketError, Division, DivisionEntryId, DivisionId, ReroundBasis,
    Side, StrikeResult, TeamBout, TeamExtraBout, TulPass, WinMethod,
};
use champ_store::{AssignmentMetadata, OutboxItem, Store};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod categories;
#[cfg(test)]
mod log_tests;
pub(crate) use categories::CategoryRequest;

const PORT: u16 = 47831;
const MAX_PACKET: usize = 64 * 1024 * 1024;
const MAX_REQUEST: usize = 1024 * 1024;
const MAX_ACTIVE_CONNECTIONS: usize = 64;
const MAX_CONNS_PER_IP: usize = 8;
const MAX_CODE_FAILURES: u32 = 5;
const CODE_LOCKOUT: Duration = Duration::from_secs(30);
const TIMEOUT: Duration = Duration::from_secs(25);
const MAGIC: &[u8; 8] = b"CTKD0001";
pub(crate) const BRACKET_CONFLICT: &str = "lan.bracketConflict";
pub(crate) const BRACKET_WAITING: &str = "lan.bracketWaiting";
pub(crate) const PAIRING_EXPIRED: &str = "lan.pairingExpired";
const INVALID_CODE: &str = "Invalid pairing code";
const NOT_PAIRED: &str = "This mat has not paired with the secretary";
const HISTORY_UPGRADE_REQUIRED: &str =
    "Обновите ChampTKD на ковре, чтобы получить категорию с исправленными результатами.";
const STAGE_UPGRADE_REQUIRED: &str =
    "Обновите ChampTKD на ковре, чтобы получить правила для разных этапов соревнований.";
const MULTIPLE_STAGES_UPGRADE_REQUIRED: &str =
    "Обновите ChampTKD на ковре. В назначенной категории задано несколько правил по этапам, а эта версия поддерживает только одно.";
const HISTORY_HEAD_UPGRADE_REQUIRED: &str =
    "Обновите ChampTKD у секретариата, чтобы получить сетку вместе с историей исправлений.";
pub(crate) const BACKUP_RECOVERY_CONFLICT: &str = "lan.backupRecoveryConflict";
pub(crate) const BRACKET_STATUS_EVENT: &str = "lan-bracket-sync";

#[derive(Clone, Serialize)]
pub struct HostInfo {
    pub(crate) address: String,
    code: String,
}

pub(crate) struct Host {
    pub(crate) path: PathBuf,
    pub(crate) info: HostInfo,
    pairing: Arc<Mutex<HostPairing>>,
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
    server: Arc<Mutex<SocketAddr>>,
    sync_gate: Arc<Mutex<()>>,
    stopped: Arc<AtomicBool>,
    pairing_expired: Arc<AtomicBool>,
    pub(crate) mat: u16,
    /// The pairing code this mat joined with: a restarted secretary takes it again.
    code: String,
    token: Arc<Mutex<String>>,
    sent: Arc<Mutex<BTreeSet<String>>>,
    assignment_view_pending: Arc<AtomicBool>,
    receipt_epoch: Arc<Mutex<Option<String>>>,
    monitor_supported: Arc<AtomicBool>,
    log_epoch: Arc<Mutex<Option<String>>>,
}

/// What a mat keeps to find its secretary again: written beside its own tournament file.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Pairing {
    pub(crate) address: String,
    pub(crate) code: String,
    pub(crate) mat: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    token: String,
}

/// What a secretary keeps between restarts: the code to show the mats and the session of each
/// connected mat, so a restart does not send every mat back to the pairing screen.
#[derive(Default, Clone, Serialize, Deserialize)]
struct HostPairing {
    #[serde(skip)]
    seen: BTreeMap<u16, Seen>,
    #[serde(skip)]
    log_progress: BTreeMap<u16, (std::time::Instant, Progress)>,
    #[serde(skip)]
    log_revision: BTreeMap<u16, u64>,
    #[serde(skip)]
    log_io: BTreeMap<u16, Arc<Mutex<()>>>,
    code: String,
    #[serde(default)]
    mats: BTreeMap<u16, String>,
    /// Last authenticated capabilities. Older .lan files have no evidence until the next poll.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    stage_support: BTreeMap<u16, StageSupport>,
    #[serde(skip)]
    failed_by_ip: BTreeMap<IpAddr, PairingFailures>,
}

#[derive(Default, Clone)]
struct PairingFailures {
    count: u32,
    blocked_until: Option<std::time::Instant>,
    rejected_resume: Option<(u16, [u8; 32])>,
}

impl PairingFailures {
    fn record(&mut self, now: std::time::Instant, resuming_mat: Option<u16>, submitted: &str) {
        // Older clients keep resending the same obsolete Resume. Reject and
        // delay every copy, but count that one credential once per mat and IP.
        // Manual Join attempts always count, even if the submitted code repeats.
        if let Some(mat) = resuming_mat {
            let key = (mat, Sha256::digest(submitted.as_bytes()).into());
            if self.rejected_resume == Some(key) {
                return;
            }
            self.rejected_resume = Some(key);
        }
        self.count = self.count.saturating_add(1);
        if self.count >= MAX_CODE_FAILURES {
            self.blocked_until = Some(now + CODE_LOCKOUT);
        }
    }
}

fn mat_file(path: &Path) -> PathBuf {
    path.with_extension("mat")
}

fn host_file(path: &Path) -> PathBuf {
    path.with_extension("lan")
}

pub(crate) fn write_json<T: Serialize>(file: &Path, value: &T) -> Result<(), String> {
    let parent = file
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(message)?;
    serde_json::to_writer_pretty(&mut temp, value).map_err(message)?;
    temp.as_file().sync_all().map_err(message)?;
    temp.persist(file).map_err(message)?;
    Ok(())
}

fn read_host_pairing(path: &Path) -> Option<HostPairing> {
    let bytes = fs::read(host_file(path)).ok()?;
    let pairing: HostPairing = serde_json::from_slice(&bytes).ok()?;
    (!pairing.code.trim().is_empty()).then_some(pairing)
}

pub(crate) fn offline_collection(path: &Path) -> Collection {
    let mut collection = Collection::default();
    if let Some(pairing) = read_host_pairing(path) {
        collection.pending.extend(pairing.mats.into_keys());
    }
    collection
}

pub(crate) fn has_saved_host(path: &Path) -> bool {
    path.is_file() && read_host_pairing(path).is_some()
}

pub(crate) fn has_paired_mats(path: &Path) -> bool {
    read_host_pairing(path).is_some_and(|pairing| !pairing.mats.is_empty())
}

pub(crate) fn was_shared(path: &Path, mat: u16) -> bool {
    // A missing file is normal for a local tournament. A damaged or temporarily
    // inaccessible pairing file must not unlock an operator's remote copy.
    read_host_pairing(path).map_or_else(
        || host_file(path).try_exists().unwrap_or(true),
        |pairing| pairing.mats.contains_key(&mat),
    )
}

impl Pairing {
    fn load(path: &Path) -> Option<Self> {
        fs::read(mat_file(path))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    }
}

// v5 clients sent neither field. ChampTKD 1.2.0 advertised only stage_formats.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct StageSupport {
    stage_formats: bool,
    multiple_stage_formats: bool,
}

impl StageSupport {
    const CURRENT: Self = Self {
        stage_formats: true,
        multiple_stage_formats: true,
    };

    fn supports_all(self) -> bool {
        self.stage_formats && self.multiple_stage_formats
    }

    fn check(self, json: &str) -> Result<(), &'static str> {
        if !self.stage_formats {
            return Err(STAGE_UPGRADE_REQUIRED);
        }
        // The v1.2.0 reader expects exactly one object, even in a raw SQLite snapshot.
        if !self.multiple_stage_formats
            && serde_json::from_str::<champ_core::StageFormat>(json).is_err()
        {
            return Err(MULTIPLE_STAGES_UPGRADE_REQUIRED);
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Request {
    Categories {
        token: String,
        mat: u16,
        operation: CategoryRequest,
    },
    LogRevision {
        token: String,
        mat: u16,
    },
    CompetitionLogs {
        revision: u64,
        token: String,
        mat: u16,
        epoch: String,
        frame: Frame,
    },
    LiveMat {
        token: String,
        mat: u16,
        live: Box<Live>,
    },
    AssignmentRefresh {
        token: String,
        mat: u16,
        #[serde(flatten)]
        stages: StageSupport,
        known: Vec<i64>,
        #[serde(default)]
        metadata: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cached_codes: Vec<(DivisionId, String)>,
        /// Some(empty) advertises support before the first history is received.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        history_proofs: Option<Vec<(i64, AssignmentHistoryProof)>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transfer_after: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        banner_revision: Option<String>,
    },
    AssignmentReleased {
        token: String,
        mat: u16,
        divisions: Vec<(i64, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        attendance: Option<Vec<champ_store::attendance::Mark>>,
    },
    Join {
        code: String,
        mat: u16,
        #[serde(flatten)]
        stages: StageSupport,
        #[serde(default)]
        canonical_history: bool,
    },
    /// Prove knowledge of the existing pairing without receiving either credential.
    AddressProof {
        mat: u16,
        challenge: [u8; 32],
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
    /// A legacy secretary cannot quietly ignore a nonzero draw version.
    RevisionedResults {
        token: String,
        mat: u16,
        rows: Vec<WireRow>,
    },
    /// Version negotiation works even when there are no results to send.
    ReceiptEpoch {
        token: String,
        mat: u16,
    },
    ReceiptMissing {
        token: String,
        mat: u16,
        division: DivisionId,
        ids: Vec<(String, [u8; 32])>,
    },
    ReceiptPrefix {
        token: String,
        mat: u16,
        division: DivisionId,
    },
    RestoreResultSuffix {
        token: String,
        mat: u16,
        division: DivisionId,
        prefix: OutboxPrefix,
        rows: Vec<WireRow>,
    },
    BracketRefresh {
        token: String,
        mat: u16,
        #[serde(flatten)]
        stages: StageSupport,
        revisions: Vec<(i64, BracketRevision)>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct OutboxPrefix {
    count: usize,
    digest: [u8; 32],
}

#[derive(Clone, Serialize, Deserialize)]
struct AssignmentHistoryProof {
    revision: BracketRevision,
    prefix: OutboxPrefix,
}

fn outbox_prefix<'a>(
    rows: impl IntoIterator<Item = &'a OutboxItem>,
) -> Result<OutboxPrefix, String> {
    let mut digest = Sha256::new();
    let mut count = 0;
    for row in rows {
        let encoded = serde_json::to_vec(&(
            &row.id,
            row.division,
            row.bout,
            row.attempt_seq,
            &row.journal,
            &row.payload_json,
        ))
        .map_err(message)?;
        digest.update((encoded.len() as u64).to_le_bytes());
        digest.update(encoded);
        count += 1;
    }
    Ok(OutboxPrefix {
        count,
        digest: digest.finalize().into(),
    })
}

fn host_outbox_prefix(path: &Path, mat: u16, division: DivisionId) -> Result<OutboxPrefix, String> {
    let store = Store::open_read_only(path).map_err(message)?;
    if !store
        .list_divisions_on_mat(mat)
        .map_err(message)?
        .contains(&division)
    {
        return Err(BACKUP_RECOVERY_CONFLICT.into());
    }
    let outbox = store.load_outbox().map_err(message)?;
    outbox_prefix(outbox.iter().filter(|row| row.division == division))
}

fn bracket_has_protest_history(bracket: &Bracket) -> bool {
    bracket.bouts.values().any(|bout| {
        bout.reverted
            .iter()
            .any(|result| matches!(result.cause, champ_core::RevertCause::Protest(_)))
    })
}

type BracketRevision = (i64, String);
type NetworkBracket = (Division, Bracket, BracketRevision);
type NetworkAssignment = (
    Division,
    Option<Bracket>,
    Option<champ_core::ScoredList>,
    BracketRevision,
);
#[derive(Serialize, Deserialize)]
struct AssignmentSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    banner: Option<crate::tournament_banner::Banner>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    transfers: Vec<crate::category_assignment::Transfer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attendance: Option<Vec<champ_store::attendance::Mark>>,
    #[serde(default)]
    monitor: bool,
    #[serde(default)]
    log_epoch: Option<String>,
    current: Vec<i64>,
    assigned: Vec<NetworkAssignment>,
    release: Vec<(i64, String)>,
    delegations: Vec<champ_core::Delegation>,
    entries: Vec<champ_core::AthleteEntry>,
    teams: Vec<champ_core::Team>,
    receipts: Vec<WireRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    canonical_history: Vec<DivisionId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    metadata: Vec<AssignmentMetadata>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    stale_codes: Vec<(DivisionId, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report_officials: Option<champ_store::ReportOfficials>,
}

const ASSIGNMENT_WAITING: &str = "operator.assignment.waiting";
const ASSIGNMENT_STAGE_UPGRADE: &str = "operator.assignment.stageUpgradeRequired";

fn assignment_connection(path: &Path) -> Result<rusqlite::Connection, String> {
    let c = rusqlite::Connection::open(path).map_err(message)?;
    let _ = c.busy_timeout(std::time::Duration::from_secs(5));
    c.execute_batch("CREATE TABLE IF NOT EXISTS lan_assignment_release(division_id INTEGER PRIMARY KEY, old_mat INTEGER NOT NULL, new_mat INTEGER, released INTEGER NOT NULL DEFAULT 0, request_id TEXT NOT NULL, claim_until INTEGER, approved_revision TEXT)").map_err(message)?;
    if !c.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('lan_assignment_release') WHERE name='claim_until')", [], |row| row.get::<_, bool>(0)).map_err(message)? {
        c.execute_batch("ALTER TABLE lan_assignment_release ADD COLUMN claim_until INTEGER").map_err(message)?;
    }
    // Never auto-approve requests left by a previous version.
    if !c.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('lan_assignment_release') WHERE name='approved_revision')", [], |row| row.get::<_, bool>(0)).map_err(message)? {
        c.execute_batch("ALTER TABLE lan_assignment_release ADD COLUMN approved_revision TEXT").map_err(message)?;
    }
    // A disconnected requester must not strand the old mat.
    c.execute(
        "DELETE FROM lan_assignment_release
        WHERE (claim_until <= unixepoch() AND (released=0 OR approved_revision IS NULL))
           OR NOT EXISTS(SELECT 1 FROM division d WHERE d.id=division_id AND d.mat_id=old_mat)",
        [],
    )
    .map_err(message)?;
    Ok(c)
}

/// Caller holds the host action lock. Offline/legacy operators cannot acknowledge release.
#[cfg(test)]
pub(crate) fn change_assignment<T>(
    path: &Path,
    division: DivisionId,
    new_mat: Option<u16>,
    action: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    change_assignment_by(path, division, new_mat, None, action)
}

pub(crate) fn change_assignment_by<T>(
    path: &Path,
    division: DivisionId,
    new_mat: Option<u16>,
    requested_by: Option<u16>,
    action: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    // An unreadable host file is not proof that the previous mat never received
    // a copy. Do not bypass the release handshake in that case.
    let claim = requested_by.is_some_and(|m| m != 0);
    let pairing = read_host_pairing(path);
    if pairing.is_none() && (claim || host_file(path).try_exists().unwrap_or(true)) {
        return Err("operator.assignment.unavailable".into());
    }
    let c = assignment_connection(path)?;
    let old: Option<u16> = c
        .query_row(
            "SELECT mat_id FROM division WHERE id=?1",
            [division.0],
            |r| r.get(0),
        )
        .map_err(message)?;
    if old == new_mat {
        c.execute(
            "DELETE FROM lan_assignment_release WHERE division_id=?1",
            [division.0],
        )
        .map_err(message)?;
        return action();
    }
    check_destination(&c, division, new_mat, pairing.as_ref())?;
    let shared_source =
        old.filter(|mat| pairing.as_ref().is_some_and(|p| p.mats.contains_key(mat)));
    if let Some(old) = shared_source {
        // The trigger also catches an intervening B -> C -> B move by the day planner.
        crate::category_assignment::track_assignments(&c).map_err(message)?;
        let changed = c.execute(
            "INSERT INTO lan_assignment_release(division_id,old_mat,new_mat,request_id,claim_until,approved_revision)
             VALUES(?1,?2,?3,?4,CASE WHEN ?5 THEN unixepoch()+90 ELSE NULL END,
               CASE WHEN ?6 THEN COALESCE((SELECT revision FROM host_assignment_revision WHERE division_id=?1),'') END)
             ON CONFLICT(division_id) DO UPDATE SET new_mat=excluded.new_mat,claim_until=excluded.claim_until,
                approved_revision=excluded.approved_revision
             WHERE lan_assignment_release.old_mat=excluded.old_mat
               AND (lan_assignment_release.approved_revision IS NULL OR
                 (lan_assignment_release.new_mat IS excluded.new_mat AND
                  (lan_assignment_release.claim_until IS NOT NULL)=?5 AND
                  lan_assignment_release.approved_revision=excluded.approved_revision))
               AND (NOT ?5 OR (lan_assignment_release.new_mat=excluded.new_mat
                    AND lan_assignment_release.claim_until IS NOT NULL))",
            (division.0, old, new_mat, token()?, claim, requested_by.is_some()),
        )
        .map_err(message)?;
        if changed != 1 {
            return Err("operator.assignment.claimed".into());
        }
        let (target, released): (Option<u16>, bool) = c
            .query_row(
                "SELECT new_mat,released FROM lan_assignment_release WHERE division_id=?1",
                [division.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(message)?;
        if target != new_mat || !released {
            tracing::info!(target:"champtkd_sync", division=division.0, from_mat=old, to_mat=new_mat.unwrap_or(0), requested_by=requested_by.unwrap_or(0), "Category transfer awaiting release");
            return Err(ASSIGNMENT_WAITING.into());
        }
    }
    let result = action()?;
    c.execute(
        "DELETE FROM lan_assignment_release WHERE division_id=?1",
        [division.0],
    )
    .map_err(message)?;
    Ok(result)
}

// Check both when accepting the request and when committing a delayed handover.
fn check_destination(
    c: &rusqlite::Connection,
    division: DivisionId,
    new_mat: Option<u16>,
    pairing: Option<&HostPairing>,
) -> Result<(), String> {
    if let Some(stages) = new_mat
        .and_then(|mat| {
            let pairing = pairing?;
            pairing.mats.get(&mat)?;
            Some(pairing.stage_support.get(&mat).copied())
        })
        .filter(|stages| !stages.is_some_and(StageSupport::supports_all))
    {
        let json: Option<String> = c
            .query_row(
                "SELECT stage_format_json FROM division WHERE id = ?1",
                [division.0],
                |r| r.get(0),
            )
            .map_err(message)?;
        if let Some(json) = json {
            let stages = stages.ok_or("operator.assignment.stageSyncRequired")?;
            stages.check(&json).map_err(|_| ASSIGNMENT_STAGE_UPGRADE)?;
        }
    }
    Ok(())
}

/// A durable ACK means the previous laptop has already removed the category,
/// synced its results and refreshed its screens. Recover a crash between that
/// commit and the assignment commit on the next ordinary poll from either mat.
fn finish_approved(path: &Path, c: &rusqlite::Connection) -> Result<(), String> {
    let pending = c
        .prepare(
            "SELECT division_id,old_mat,new_mat,approved_revision,claim_until IS NOT NULL
         FROM lan_assignment_release WHERE released=1 AND approved_revision IS NOT NULL",
        )
        .map_err(message)?
        .query_map([], |r| {
            Ok((
                DivisionId(r.get(0)?),
                r.get::<_, u16>(1)?,
                r.get::<_, Option<u16>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, bool>(4)?,
            ))
        })
        .map_err(message)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(message)?;
    for (id, source, target, revision, claim) in pending {
        let pairing = read_host_pairing(path).ok_or("operator.assignment.unavailable")?;
        if claim && target.is_none_or(|m| !pairing.mats.contains_key(&m)) {
            cancel_assignment(path, id)?;
            continue;
        }
        let result = check_destination(c, id, target, Some(&pairing)).and_then(|()| {
            crate::category_assignment::write_assignment(
                path,
                id,
                target,
                Some(source),
                Some(&revision),
                if claim { target.unwrap_or(0) } else { 0 },
            )
        });
        if let Err(error) = result {
            tracing::warn!(target:"champtkd_sync", division=id.0,from_mat=source,to_mat=target.unwrap_or(0),%error,"Category transfer could not complete");
            if matches!(
                error.as_str(),
                "operator.assignment.stale"
                    | ASSIGNMENT_STAGE_UPGRADE
                    | "operator.assignment.stageSyncRequired"
                    | "operator.assignment.onBoard"
            ) {
                cancel_assignment(path, id)?;
            } else {
                return Err(error);
            }
        }
    }
    Ok(())
}

pub(crate) fn cancel_assignment(path: &Path, division: DivisionId) -> Result<(), String> {
    assignment_connection(path)?
        .execute(
            "DELETE FROM lan_assignment_release WHERE division_id=?1",
            [division.0],
        )
        .map_err(message)?;
    Ok(())
}

#[cfg(test)]
fn acknowledge_release(path: &Path, mat: u16, divisions: Vec<(i64, String)>) -> Result<(), String> {
    acknowledge_release_with_marks(path, mat, divisions, None)
}

fn acknowledge_release_with_marks(
    path: &Path,
    mat: u16,
    divisions: Vec<(i64, String)>,
    attendance: Option<&[champ_store::attendance::Mark]>,
) -> Result<(), String> {
    let mut c = assignment_connection(path)?;
    let tx = c.transaction().map_err(message)?;
    for (id, request_id) in divisions {
        let fresh = tx.execute("UPDATE lan_assignment_release SET released=1 WHERE division_id=?1 AND old_mat=?2 AND request_id=?3 AND released=0", (id,mat,request_id)).map_err(message)?;
        if let Some(rows) = attendance.filter(|_| fresh == 1) {
            champ_store::attendance::install(&tx, id, rows).map_err(message)?;
        }
    }
    tx.commit().map_err(message)?;
    finish_approved(path, &c)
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
    #[serde(default)]
    bracket_revision: BracketRevision,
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
            bracket_revision: BracketRevision::default(),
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
    ShortTulPass {
        seq: u8,
        pass: TulPass,
    },
    TeamBout {
        bout: TeamBout,
        // Older mats only sent the fight, so the head had to have a setup already.
        setup: Option<champ_core::TeamMatch>,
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
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(message)?;
    let mut value = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut value, "{byte:02x}");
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

fn udp_local_ip() -> Option<IpAddr> {
    let addr = std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|sock| {
            sock.connect("192.0.2.1:80")?;
            sock.local_addr()
        })
        .ok()?
        .ip();
    let is_apipa = matches!(addr, IpAddr::V4(v4) if v4.is_link_local());
    (!addr.is_loopback() && !is_apipa && lan_ip(addr)).then_some(addr)
}

#[cfg(windows)]
pub(crate) fn all_local_ips() -> Vec<IpAddr> {
    use std::{os::windows::process::CommandExt, process::Command};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = r#"
        $adapters = Get-NetAdapter | Where-Object Status -eq Up
        $addresses = foreach ($adapter in $adapters) {
            $config = Get-NetIPConfiguration -InterfaceIndex $adapter.ifIndex
            foreach ($ip in $config.IPv4Address) {
                if ($ip.AddressState -eq 'Preferred' -and
                    $ip.IPAddress -notlike '169.254.*') {
                    $desc = "$($adapter.InterfaceDescription) $($adapter.Name)"
                    $isTunnelOrTether = $desc -match 'VPN|TAP|TUN|WireGuard|Tailscale|ZeroTier|Outline|MantaRay|Hyper-V|WSL|Virtual|Bluetooth|RNDIS|NDIS|Mobile|Cellular|Android|Tether'
                    $nonLan192 = ($ip.IPAddress -notlike '192.168.*') -or ($ip.IPAddress -like '192.168.137.*')
                    [pscustomobject]@{
                        Address = $ip.IPAddress
                        IsTunnelOrTether = [int]$isTunnelOrTether
                        NonLan192 = [int]$nonLan192
                        NoGateway = [int](!$config.IPv4DefaultGateway)
                        Metric = $config.NetIPv4Interface.InterfaceMetric
                        Index = $adapter.ifIndex
                    }
                }
            }
        }
        $addresses | Sort-Object IsTunnelOrTether, NonLan192, NoGateway, Metric, Index, Address |
            Select-Object -ExpandProperty Address
    "#;
    let mut ips = Vec::new();
    if let Ok(output) = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if output.status.success() {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Ok(ip) = line.trim().parse::<IpAddr>() {
                    let is_apipa = matches!(ip, IpAddr::V4(v4) if v4.is_link_local());
                    if !ip.is_loopback() && !is_apipa && lan_ip(ip) && !ips.contains(&ip) {
                        ips.push(ip);
                    }
                }
            }
        }
    }
    if let Some(ip) = udp_local_ip() {
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    ips
}

#[cfg(not(windows))]
pub(crate) fn all_local_ips() -> Vec<IpAddr> {
    udp_local_ip().into_iter().collect()
}

fn local_ip() -> IpAddr {
    all_local_ips()
        .into_iter()
        .next()
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

fn bind_host_listener(address: IpAddr) -> io::Result<TcpListener> {
    if address.is_loopback() {
        TcpListener::bind((address, PORT))
    } else {
        TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))
            .or_else(|_| TcpListener::bind((address, PORT)))
    }
}

fn pairing_lock(pairing: &Mutex<HostPairing>) -> MutexGuard<'_, HostPairing> {
    pairing.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ct_eq(a: &str, b: &str) -> bool {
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

fn check_mat_token(pairing: &Mutex<HostPairing>, mat: u16, token: &str) -> Result<(), String> {
    if !pairing_lock(pairing)
        .mats
        .get(&mat)
        .is_some_and(|saved| ct_eq(saved, token))
    {
        return Err("Mat pairing is no longer valid".into());
    }
    Ok(())
}

fn remember_stage_support(
    path: &Path,
    pairing: &Mutex<HostPairing>,
    mat: u16,
    token: &str,
    stages: StageSupport,
) -> Result<(), String> {
    let mut guard = pairing_lock(pairing);
    if !guard
        .mats
        .get(&mat)
        .is_some_and(|saved| ct_eq(saved, token))
    {
        return Err("Mat pairing is no longer valid".into());
    }
    if guard.stage_support.get(&mat) != Some(&stages) {
        let previous = guard.stage_support.clone();
        guard.stage_support.insert(mat, stages);
        if let Err(error) = write_json(&host_file(path), &*guard) {
            guard.stage_support = previous;
            return Err(error);
        }
    }
    Ok(())
}

fn verify_pairing_code(
    pairing: &Mutex<HostPairing>,
    peer_ip: IpAddr,
    submitted: &str,
    resuming_mat: Option<u16>,
) -> Result<(), String> {
    let now = std::time::Instant::now();
    {
        let mut guard = pairing_lock(pairing);
        if let Some(failures) = guard.failed_by_ip.get_mut(&peer_ip) {
            if let Some(lock_until) = failures.blocked_until {
                if now < lock_until {
                    return Err("Too many invalid pairing attempts; wait 30 seconds".into());
                }
                *failures = PairingFailures::default();
            }
        }
        if ct_eq(submitted, &guard.code) {
            guard.failed_by_ip.remove(&peer_ip);
            return Ok(());
        }
        if guard.failed_by_ip.len() >= 128 && !guard.failed_by_ip.contains_key(&peer_ip) {
            guard
                .failed_by_ip
                .retain(|_, failures| failures.blocked_until.is_some_and(|t| now < t));
        }
        guard
            .failed_by_ip
            .entry(peer_ip)
            .or_default()
            .record(now, resuming_mat, submitted);
    }
    thread::sleep(Duration::from_secs(1));
    Err(INVALID_CODE.into())
}

struct ActiveConnectionGuard {
    total: Arc<AtomicUsize>,
    by_ip: Arc<Mutex<BTreeMap<IpAddr, usize>>>,
    ip: IpAddr,
}

impl Drop for ActiveConnectionGuard {
    fn drop(&mut self) {
        if !self.ip.is_loopback() {
            let mut map = self.by_ip.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(count) = map.get_mut(&self.ip) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    map.remove(&self.ip);
                }
            }
        }
        self.total.fetch_sub(1, Ordering::AcqRel);
    }
}

fn lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    }
}

pub(crate) fn available_host_address() -> Option<IpAddr> {
    let address = local_ip();
    (!address.is_loopback() && lan_ip(address)).then_some(address)
}

impl Host {
    pub(crate) fn collection(&self) -> Collection {
        let guard = pairing_lock(&self.pairing);
        let mut collection = Collection::default();
        for &mat in guard.mats.keys() {
            collection.add(mat, guard.log_progress.get(&mat));
        }
        collection
    }

    pub(crate) fn observed_mats(&self) -> BTreeMap<u16, Seen> {
        let guard = pairing_lock(&self.pairing);
        guard
            .mats
            .keys()
            .map(|&mat| (mat, guard.seen.get(&mat).cloned().unwrap_or_default()))
            .collect()
    }

    pub(crate) fn start(path: PathBuf, actions: Arc<Mutex<()>>) -> Result<Self, String> {
        let address = local_ip();
        let listener = bind_host_listener(address).map_err(message)?;
        let pairing = read_host_pairing(&path).unwrap_or_default();
        Self::serve_with_actions(path, listener, address, actions, pairing)
    }

    pub(crate) fn restore(
        path: PathBuf,
        address: IpAddr,
        actions: Arc<Mutex<()>>,
    ) -> Result<Option<Self>, String> {
        Self::restore_advertised(path, Some(address), actions, || bind_host_listener(address))
    }

    #[cfg(test)]
    fn restore_with(
        path: PathBuf,
        actions: Arc<Mutex<()>>,
        listen: impl FnOnce() -> io::Result<TcpListener>,
    ) -> Result<Option<Self>, String> {
        Self::restore_advertised(path, None, actions, listen)
    }

    fn restore_advertised(
        path: PathBuf,
        advertised: Option<IpAddr>,
        actions: Arc<Mutex<()>>,
        listen: impl FnOnce() -> io::Result<TcpListener>,
    ) -> Result<Option<Self>, String> {
        let Some(pairing) = read_host_pairing(&path).filter(|_| path.is_file()) else {
            return Ok(None);
        };
        let listener = listen().map_err(message)?;
        let bound_ip = listener.local_addr().map_err(message)?.ip();
        let address = if bound_ip.is_unspecified() {
            advertised.unwrap_or_else(local_ip)
        } else {
            bound_ip
        };
        Self::serve_with_actions(path, listener, address, actions, pairing).map(Some)
    }

    #[cfg(test)]
    fn serve(path: PathBuf, listener: TcpListener, address: IpAddr) -> Result<Self, String> {
        let pairing = read_host_pairing(&path).unwrap_or_default();
        Self::serve_with_actions(path, listener, address, Arc::default(), pairing)
    }

    fn serve_with_actions(
        path: PathBuf,
        listener: TcpListener,
        address: IpAddr,
        actions: Arc<Mutex<()>>,
        mut pairing: HostPairing,
    ) -> Result<Self, String> {
        let address = SocketAddr::new(address, listener.local_addr().map_err(message)?.port());
        // The code and the mats' sessions outlive a restart: a mat keeps working through one.
        if pairing.code.is_empty() {
            pairing.code = pairing_code()?;
            write_json(&host_file(&path), &pairing)?;
        }
        let code = pairing.code.clone();
        listener.set_nonblocking(true).map_err(message)?;
        let stopping = Arc::new(AtomicBool::new(false));
        let server_stopping = stopping.clone();
        let server_path = Arc::new(path.clone());
        let shared_pairing = Arc::new(Mutex::new(pairing));
        let host_pairing = shared_pairing.clone();
        let receipt_epoch = Arc::new(token()?);
        let active_connections = Arc::new(AtomicUsize::new(0));
        let connections_by_ip = Arc::new(Mutex::new(BTreeMap::<IpAddr, usize>::new()));
        let worker = thread::Builder::new()
            .name("secretary-lan".into())
            .spawn(move || {
                while !server_stopping.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, peer)) if lan_ip(peer.ip()) => {
                            tracing::info!(target:"champtkd_sync",%peer, "Secretary LAN accepted TCP connection");
                            if active_connections.fetch_add(1, Ordering::AcqRel)
                                >= MAX_ACTIVE_CONNECTIONS
                            {
                                active_connections.fetch_sub(1, Ordering::AcqRel);
                                drop(stream);
                                continue;
                            }
                            if !peer.ip().is_loopback() {
                                let mut map = connections_by_ip
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner);
                                let count = map.entry(peer.ip()).or_insert(0);
                                if *count >= MAX_CONNS_PER_IP {
                                    drop(map);
                                    active_connections.fetch_sub(1, Ordering::AcqRel);
                                    drop(stream);
                                    continue;
                                }
                                *count += 1;
                            }
                            let conn_guard = ActiveConnectionGuard {
                                total: active_connections.clone(),
                                by_ip: connections_by_ip.clone(),
                                ip: peer.ip(),
                            };
                            let conn_path = server_path.clone();
                            let conn_pairing = shared_pairing.clone();
                            let conn_actions = actions.clone();
                            let conn_stopping = server_stopping.clone();
                            let conn_epoch = receipt_epoch.clone();
                            let spawned = thread::Builder::new()
                                .name("secretary-lan-conn".into())
                                .spawn(move || {
                                    let _guard = conn_guard;
                                    if let Err(error) = configure(&stream)
                                        .map_err(message)
                                        .and_then(|()| {
                                            handle(
                                                &mut stream,
                                                peer.ip(),
                                                &conn_path,
                                                &conn_pairing,
                                                &conn_actions,
                                                &conn_stopping,
                                                &conn_epoch,
                                            )
                                        })
                                    {
                                        tracing::warn!(%peer, %error, "Secretary LAN request failed");
                                        if let Err(reply_error) =
                                            write_response(&mut stream, false, error.as_bytes())
                                        {
                                            tracing::warn!(%peer, %reply_error, "Secretary LAN error reply failed");
                                        }
                                    }
                                });
                            if let Err(error) = spawned {
                                tracing::warn!(%peer, %error, "Secretary LAN could not spawn worker");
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
            pairing: host_pairing,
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

enum RequestFailure {
    Local(String),
    Transport(String),
    Refused(String),
}

impl RequestFailure {
    fn into_message(self) -> String {
        match self {
            Self::Local(error) | Self::Transport(error) | Self::Refused(error) => error,
        }
    }
}

fn request(server: SocketAddr, request: &Request) -> Result<(TcpStream, Vec<u8>), String> {
    exchange(server, request).map_err(RequestFailure::into_message)
}

fn exchange(server: SocketAddr, request: &Request) -> Result<(TcpStream, Vec<u8>), RequestFailure> {
    exchange_with_limit(server, request, MAX_PACKET)
}

fn exchange_with_limit(
    server: SocketAddr,
    request: &Request,
    max_response: usize,
) -> Result<(TcpStream, Vec<u8>), RequestFailure> {
    let packet =
        serde_json::to_vec(request).map_err(|error| RequestFailure::Local(message(error)))?;
    if packet.len() > MAX_REQUEST {
        return Err(RequestFailure::Local(
            "Too many results to send in one request".into(),
        ));
    }
    let transport = |error| RequestFailure::Transport(message(error));
    let mut stream =
        TcpStream::connect_timeout(&server, Duration::from_secs(3)).map_err(transport)?;
    configure(&stream).map_err(transport)?;
    stream.write_all(MAGIC).map_err(transport)?;
    write_packet(&mut stream, &packet).map_err(transport)?;
    let mut ok = [0];
    stream.read_exact(&mut ok).map_err(transport)?;
    let packet = read_packet(
        &mut stream,
        if ok[0] == 1 {
            max_response
        } else {
            MAX_REQUEST
        },
    )
    .map_err(transport)?;
    if ok[0] != 1 {
        return Err(RequestFailure::Refused(
            String::from_utf8_lossy(&packet).into_owned(),
        ));
    }
    Ok((stream, packet))
}

fn result_request(revised: bool, token: String, mat: u16, rows: Vec<WireRow>) -> Request {
    if revised {
        Request::RevisionedResults { token, mat, rows }
    } else {
        Request::Results { token, mat, rows }
    }
}

fn result_batch(
    pending: &mut std::iter::Peekable<impl Iterator<Item = WireRow>>,
    envelope: usize,
) -> Result<Vec<WireRow>, String> {
    let mut size = envelope;
    let mut batch = Vec::new();
    while let Some(row) = pending.peek() {
        let length = serde_json::to_vec(row).map_err(message)?.len();
        let next_size = size + length + usize::from(!batch.is_empty());
        if next_size > MAX_REQUEST {
            if batch.is_empty() {
                return Err("A result is too large to send".into());
            }
            break;
        }
        size = next_size;
        batch.push(pending.next().expect("row was peeked"));
    }
    Ok(batch)
}

fn check_legacy_stage_formats(
    db: &rusqlite::Connection,
    mat: u16,
    releasing: &[(i64, String)],
    stages: StageSupport,
) -> Result<(), String> {
    if stages.supports_all() {
        return Ok(());
    }
    let mut statement = db
        .prepare("SELECT id, stage_format_json FROM division WHERE mat_id = ?1 AND stage_format_json IS NOT NULL")
        .map_err(message)?;
    let mut rows = statement.query([mat]).map_err(message)?;
    while let Some(row) = rows.next().map_err(message)? {
        let id: i64 = row.get(0).map_err(message)?;
        // A release sends no category data. The old mat must still be able to acknowledge it.
        if releasing.iter().any(|(released, _)| *released == id) {
            continue;
        }
        let json: String = row.get(1).map_err(message)?;
        stages.check(&json)?;
    }
    Ok(())
}

fn snapshot_bytes(path: &Path, mat: u16, stages: StageSupport) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().map_err(message)?;
    let copy = dir.path().join("mat.champ");
    crate::commands::copy_tournament(path, &copy)?;
    // Work only on the temporary snapshot. Cascades remove other brackets, attempts,
    // score sheets and their children. Entries can also belong to a team on this mat.
    let db = rusqlite::Connection::open(&copy).map_err(message)?;
    db.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON; BEGIN;")
        .map_err(message)?;
    db.execute("DELETE FROM division WHERE mat_id IS NOT ?1", [mat])
        .map_err(message)?;
    check_legacy_stage_formats(&db, mat, &[], stages)?;
    if !stages.stage_formats {
        // Only the isolated, mat-filtered v6 copy can be made readable by a v5 client.
        // Never downgrade a future schema or remove a populated rule.
        let version: u32 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(message)?;
        if version != 6 {
            return Err(STAGE_UPGRADE_REQUIRED.into());
        }
        db.execute_batch(
            "ALTER TABLE division DROP COLUMN stage_format_json; PRAGMA user_version = 5;",
        )
        .map_err(message)?;
    }
    db.execute("DELETE FROM brigade WHERE mat_id IS NOT ?1", [mat])
        .map_err(message)?;
    db.execute("DELETE FROM mat WHERE id <> ?1", [mat])
        .map_err(message)?;
    // A fresh pair starts at the snapshot, without replaying older handovers.
    let cursor = crate::category_assignment::transfers(&db, Some(mat), 0, 1)
        .map_err(message)?
        .first()
        .map_or(0, |row| row.seq);
    db.execute_batch("CREATE TABLE IF NOT EXISTS lan_transfer_cursor(id INTEGER PRIMARY KEY,seq INTEGER NOT NULL)").map_err(message)?;
    db.execute(
        "INSERT OR REPLACE INTO lan_transfer_cursor(id,seq) VALUES (1,?1)",
        [cursor],
    )
    .map_err(message)?;
    db.execute_batch(
        "DELETE FROM judge WHERE id NOT IN (SELECT judge_id FROM brigade_member);
        DELETE FROM weigh_in;
        DELETE FROM unassigned;
        DELETE FROM auto_placement;
        DELETE FROM team WHERE id NOT IN
            (SELECT participant_id FROM division_entry WHERE participant_kind = 'team');
        DELETE FROM athlete_entry WHERE id NOT IN
            (SELECT participant_id FROM division_entry WHERE participant_kind = 'athlete'
             UNION SELECT entry_id FROM team_member);
        DELETE FROM delegation WHERE id NOT IN
            (SELECT delegation_id FROM athlete_entry UNION SELECT delegation_id FROM team);
        DELETE FROM disqualification WHERE entry_id NOT IN (SELECT id FROM athlete_entry)
            OR (origin_division_id IS NOT NULL AND origin_division_id NOT IN (SELECT id FROM division));
        DROP TABLE IF EXISTS secretary_protest_audit;
        DELETE FROM protest;
        DELETE FROM mat_state;
        DROP TABLE IF EXISTS mat_rule_clock;
        DROP TABLE IF EXISTS lan_assignment_release;
        DROP TABLE IF EXISTS host_category_transfer;
        DROP TRIGGER IF EXISTS host_track_mat_change;
        DROP TABLE IF EXISTS host_assignment_revision;
        DELETE FROM mat_outbox WHERE division_id NOT IN (SELECT id FROM division);
        DROP TABLE IF EXISTS secretary_document;
        UPDATE athlete_entry SET document_kind = NULL, document_number = NULL, source_file_id = NULL;
        DELETE FROM ldj_row;
        DELETE FROM ldj_file;
        DELETE FROM medical_admission;
        DELETE FROM entry_correction_change;
        DELETE FROM entry_correction;
        CREATE TABLE IF NOT EXISTS lan_result_receipt(id TEXT PRIMARY KEY);
        DELETE FROM lan_result_receipt;
        INSERT OR IGNORE INTO lan_result_receipt(id) SELECT id FROM mat_outbox;
        DROP TABLE IF EXISTS lan_local_result_receipt;
        COMMIT;
        VACUUM;",
    )
    .map_err(message)?;
    drop(db);
    if fs::metadata(&copy).map_err(message)?.len() > MAX_PACKET as u64 {
        return Err("Tournament is too large for direct transfer".into());
    }
    fs::read(copy).map_err(message)
}

/// Brief bounded wait for the secretary action lock so concurrent mat laptops (e.g. 4–8 mats
/// finishing bouts or pairing at the same moment) do not spuriously bounce with "busy", while still
/// aborting immediately on server shutdown (`stopping`) so `Host::drop` can never deadlock.
fn acquire_actions<'a>(
    actions: &'a Mutex<()>,
    stopping: &AtomicBool,
    busy_msg: &'static str,
) -> Result<MutexGuard<'a, ()>, String> {
    let deadline = std::time::Instant::now() + Duration::from_millis(250);
    loop {
        if stopping.load(Ordering::Acquire) {
            return Err(busy_msg.into());
        }
        match actions.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Err(busy_msg.into());
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

fn try_lock_available<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

fn try_lock_or_busy<'a, T>(
    mutex: &'a Mutex<T>,
    busy: &'static str,
) -> Result<MutexGuard<'a, T>, String> {
    try_lock_available(mutex).ok_or_else(|| busy.to_owned())
}

fn handle(
    stream: &mut TcpStream,
    peer_ip: IpAddr,
    path: &Path,
    pairing: &Mutex<HostPairing>,
    actions: &Mutex<()>,
    stopping: &AtomicBool,
    receipt_epoch: &str,
) -> Result<(), String> {
    let mut magic = [0; 8];
    stream.read_exact(&mut magic).map_err(message)?;
    if &magic != MAGIC {
        return Err("Incompatible ChampTKD connection".into());
    }
    let request = read_packet(stream, MAX_REQUEST).map_err(message)?;
    match serde_json::from_slice(&request).map_err(message)? {
        Request::Categories {
            token,
            mat,
            operation,
        } => {
            check_mat_token(pairing, mat, &token)?;
            let _actions = acquire_actions(actions, stopping, "operator.assignment.busy")?;
            let bytes = categories::handle(path, pairing, mat, &token, operation)?;
            drop(_actions);
            write_response(stream, true, &bytes).map_err(message)?;
        }
        Request::LogRevision { token, mat } => {
            check_mat_token(pairing, mat, &token)?;
            let revision = pairing_lock(pairing)
                .log_revision
                .get(&mat)
                .copied()
                .unwrap_or_default();
            write_response(stream, true, &revision.to_be_bytes()).map_err(message)?;
        }
        Request::CompetitionLogs {
            revision,
            token,
            mat,
            epoch,
            frame,
        } => {
            if epoch != receipt_epoch {
                return Err("Log receiver restarted".into());
            }
            check_mat_token(pairing, mat, &token)?;
            // Neither the tournament nor the pairing mutex is held across log file I/O.
            let gate = pairing_lock(pairing).log_io.entry(mat).or_default().clone();
            let _guard = gate.lock().unwrap_or_else(PoisonError::into_inner);
            check_mat_token(pairing, mat, &token)?;
            let result = competition_logs::receive(path, mat, frame);
            let progress = result
                .as_ref()
                .map_or(Progress::Failed, |(_, state)| *state);
            {
                let mut guard = pairing_lock(pairing);
                if guard.mats.get(&mat) != Some(&token) {
                    return Err("Mat session changed".into());
                }
                // A receipt for an earlier snapshot must not turn a just-finished
                // bout green before its last journal frame has arrived.
                let progress = if progress == Progress::Ready
                    && guard.log_revision.get(&mat).copied().unwrap_or_default() != revision
                {
                    Progress::Pending
                } else {
                    progress
                };
                guard
                    .log_progress
                    .insert(mat, (std::time::Instant::now(), progress));
            }
            drop(_guard);
            let bytes = serde_json::to_vec(&result?.0).map_err(message)?;
            write_response(stream, true, &bytes).map_err(message)?;
        }
        Request::LiveMat { token, mat, live } => {
            if request.len() > 16 * 1024 || !live.valid() {
                return Err("Invalid live mat snapshot".into());
            }
            // No tournament DB or action lock. The pairing check and publication
            // are atomic so a replaced laptop cannot refresh its old session.
            {
                let mut guard = pairing_lock(pairing);
                if !guard
                    .mats
                    .get(&mat)
                    .is_some_and(|saved| ct_eq(saved, &token))
                {
                    return Err("Mat pairing is no longer valid".into());
                }
                guard.seen.insert(mat, Seen::now(Some(*live)));
            }
            write_response(stream, true, b"ok").map_err(message)?;
        }
        Request::AssignmentRefresh {
            token,
            mat,
            stages,
            known,
            metadata,
            cached_codes,
            history_proofs,
            transfer_after,
            banner_revision,
        } => {
            check_mat_token(pairing, mat, &token)?;
            // Old mats still appear in the monitor, but a normal poll must
            // never make a stale score look fresh.
            let mut guard = pairing_lock(pairing);
            if guard.seen.get(&mat).is_none_or(|seen| seen.live.is_none()) {
                guard.seen.insert(mat, Seen::now(None));
            }
            drop(guard);
            let _actions =
                acquire_actions(actions, stopping, "Secretary is busy; retry assignments")?;
            remember_stage_support(path, pairing, mat, &token, stages)?;
            let c = assignment_connection(path)?;
            finish_approved(path, &c)?;
            let release = c
                .prepare(
                    "SELECT division_id,request_id FROM lan_assignment_release WHERE old_mat=?1",
                )
                .map_err(message)?
                .query_map([mat], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map_err(message)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(message)?;
            let store = Store::open(path).map_err(message)?;
            check_legacy_stage_formats(&c, mat, &release, stages)?;
            let corrected: BTreeSet<_> = store
                .protest_corrected_divisions()
                .map_err(message)?
                .into_iter()
                .collect();
            let history_proofs =
                history_proofs.map(|items| items.into_iter().collect::<BTreeMap<_, _>>());
            let mut canonical_outbox = None;
            let mut assigned = Vec::new();
            let mut canonical_history = Vec::new();
            let mut current = Vec::new();
            let mut plan = Vec::new();
            for item in store.assignment_metadata(mat).map_err(message)? {
                let id = item.id;
                if release.iter().any(|(released, _)| *released == id.0) {
                    continue;
                }
                current.push(id.0);
                if corrected.contains(&id) {
                    let proofs = history_proofs.as_ref().ok_or(HISTORY_UPGRADE_REQUIRED)?;
                    let revision = store.bracket_revision(id).map_err(message)?;
                    let history_matches = if let Some(proof) = proofs
                        .get(&id.0)
                        .filter(|proof| known.contains(&id.0) && proof.revision == revision)
                    {
                        if canonical_outbox.is_none() {
                            canonical_outbox = Some(store.load_outbox().map_err(message)?);
                        }
                        let prefix = outbox_prefix(
                            canonical_outbox
                                .iter()
                                .flatten()
                                .filter(|row| row.division == id),
                        )?;
                        proof.prefix == prefix
                    } else {
                        false
                    };
                    if !history_matches {
                        let (division, bracket, scored) =
                            store.load_division(id).map_err(message)?;
                        assigned.push((division, bracket, scored, revision));
                        canonical_history.push(id);
                        continue;
                    }
                }
                if known.contains(&id.0) {
                    if let Some(proof) =
                        history_proofs.as_ref().and_then(|proofs| proofs.get(&id.0))
                    {
                        let revision = store.bracket_revision(id).map_err(message)?;
                        let empty_prefix =
                            outbox_prefix(std::iter::empty::<&champ_store::OutboxItem>())?;
                        if proof.revision != revision && proof.prefix == empty_prefix {
                            let (division, bracket, scored) =
                                store.load_division(id).map_err(message)?;
                            assigned.push((division, bracket, scored, revision));
                            canonical_history.push(id);
                            continue;
                        }
                    }
                    if metadata {
                        plan.push(item);
                    }
                    continue;
                }
                let (division, bracket, scored) = store.load_division(id).map_err(message)?;
                assigned.push((
                    division,
                    bracket,
                    scored,
                    store.bracket_revision(id).map_err(message)?,
                ));
            }
            // Polling a settled queue needs category metadata only. Load the roster and
            // historical receipts when a category is actually coming from another mat.
            let (delegations, entries, teams, receipts) = if assigned.is_empty() {
                (Vec::new(), Vec::new(), Vec::new(), Vec::new())
            } else {
                let mut snapshot = store.load_results_snapshot().map_err(message)?;
                let incoming_ids: BTreeSet<_> = assigned.iter().map(|(d, _, _, _)| d.id).collect();
                let receipts = match canonical_outbox {
                    Some(rows) => rows,
                    None => store.load_outbox().map_err(message)?,
                }
                .into_iter()
                .filter(|r| incoming_ids.contains(&r.division))
                .map(WireRow::from)
                .collect();
                let mut athletes = BTreeSet::new();
                let mut team_ids = BTreeSet::new();
                for (division, _, _, _) in &assigned {
                    for entry in &division.entrants {
                        match entry.participant {
                            champ_core::Participant::Athlete(id) => {
                                athletes.insert(id);
                            }
                            champ_core::Participant::Team(id) => {
                                team_ids.insert(id);
                            }
                        }
                    }
                }
                snapshot.teams.retain(|team| team_ids.contains(&team.id));
                for team in &snapshot.teams {
                    athletes.extend(team.members.iter().map(|m| m.entry_id));
                }
                snapshot
                    .entries
                    .retain(|entry| athletes.contains(&entry.id));
                for entry in &mut snapshot.entries {
                    entry.document = None;
                    entry.source_file = None;
                }
                let delegations: BTreeSet<_> = snapshot
                    .entries
                    .iter()
                    .map(|e| e.delegation_id)
                    .chain(snapshot.teams.iter().map(|t| t.delegation_id))
                    .collect();
                snapshot.delegations.retain(|d| delegations.contains(&d.id));
                (
                    snapshot.delegations,
                    snapshot.entries,
                    snapshot.teams,
                    receipts,
                )
            };
            let claimed_codes: BTreeSet<_> = assigned
                .iter()
                .filter_map(|(division, _, _, _)| division.code.as_deref())
                .chain(plan.iter().filter_map(|item| item.code.as_deref()))
                .collect();
            let mut stale_codes = Vec::new();
            for (id, old_code) in cached_codes {
                if !current.contains(&id.0)
                    && claimed_codes.contains(old_code.as_str())
                    && store
                        .division_code(id)
                        .map_err(message)?
                        .is_some_and(|code| code.as_deref() != Some(old_code.as_str()))
                {
                    stale_codes.push((id, old_code));
                }
            }
            let mut attendance = Vec::new();
            for (division, _, _, _) in &assigned {
                attendance.extend(
                    champ_store::attendance::for_division(&c, division.id.0).map_err(message)?,
                );
            }
            let bytes = serde_json::to_vec(&AssignmentSnapshot {
                banner: banner_revision.as_deref().and_then(|revision| {
                    crate::tournament_banner::changed(&c, Some(revision)).unwrap_or_else(|error| {
                        tracing::warn!(%error, "Cannot read tournament banner");
                        None
                    })
                }),
                transfers: match transfer_after {
                    Some(seq) => crate::category_assignment::transfers(&c, Some(mat), seq, -1)
                        .map_err(message)?,
                    None => Vec::new(),
                },
                attendance: Some(attendance),
                monitor: true,
                log_epoch: Some(receipt_epoch.to_owned()),
                current,
                assigned,
                release,
                delegations,
                entries,
                teams,
                report_officials: metadata
                    .then(|| store.load_report_officials())
                    .transpose()
                    .map_err(message)?,
                receipts,
                canonical_history,
                metadata: plan,
                stale_codes,
            })
            .map_err(message)?;
            drop(_actions);
            if bytes.len() > MAX_PACKET {
                return Err("Assignments are too large for direct transfer".into());
            }
            write_response(stream, true, &bytes).map_err(message)?;
        }
        Request::AssignmentReleased {
            token,
            mat,
            divisions,
            attendance,
        } => {
            check_mat_token(pairing, mat, &token)?;
            let _actions = acquire_actions(actions, stopping, "Secretary is busy; retry release")?;
            check_mat_token(pairing, mat, &token)?;
            acknowledge_release_with_marks(path, mat, divisions, attendance.as_deref())?;
            drop(_actions);
            write_response(stream, true, b"ok").map_err(message)?;
        }
        Request::Join {
            code: submitted,
            mat,
            stages,
            canonical_history,
        } => {
            tracing::info!(peer = ?stream.peer_addr(), mat, "Secretary LAN received pairing request");
            verify_pairing_code(pairing, peer_ip, &submitted, None)?;
            let _actions = acquire_actions(actions, stopping, "Secretary is busy; retry pairing")?;
            let c = assignment_connection(path)?;
            if c.query_row(
                "SELECT EXISTS(SELECT 1 FROM lan_assignment_release WHERE old_mat=?1)",
                [mat],
                |r| r.get::<_, bool>(0),
            )
            .map_err(message)?
            {
                return Err("A category transfer is pending; resume the existing mat copy or cancel the transfer".into());
            }
            let store = Store::open(path).map_err(message)?;
            let assigned = store.list_divisions_on_mat(mat).map_err(message)?;
            if assigned.is_empty() {
                return Err("This mat has no assigned groups".into());
            }
            if store
                .load_mat_state()
                .map_err(message)?
                .is_some_and(|active| active.on_board && assigned.contains(&active.division))
            {
                return Err("operator.assignment.onBoard".into());
            }
            if !canonical_history
                && store
                    .protest_corrected_divisions()
                    .map_err(message)?
                    .iter()
                    .any(|id| assigned.contains(id))
            {
                return Err(HISTORY_UPGRADE_REQUIRED.into());
            }
            drop(store);
            let bytes = snapshot_bytes(path, mat, stages)?;
            let session = token()?;
            {
                let mut guard = pairing_lock(pairing);
                let mut next = guard.clone();
                next.mats.insert(mat, session.clone());
                next.log_progress.remove(&mat);
                next.stage_support.insert(mat, stages);
                next.seen.insert(mat, Seen::now(None));
                write_json(&host_file(path), &next)?;
                *guard = next;
            }
            // Release the secretary lock before streaming the multi-MB snapshot over hall Wi-Fi.
            drop(_actions);
            write_response(stream, true, session.as_bytes()).map_err(message)?;
            write_packet(stream, &bytes).map_err(message)?;
            tracing::info!(peer = ?stream.peer_addr(), mat, bytes = bytes.len(), "Secretary LAN sent tournament snapshot");
        }
        Request::AddressProof { mat, challenge } => {
            let token = pairing_lock(pairing)
                .mats
                .get(&mat)
                .cloned()
                .ok_or("Mat pairing is no longer valid")?;
            let proof = address_proof(&token, mat, &challenge)
                .finalize()
                .into_bytes();
            write_response(stream, true, &proof).map_err(message)?;
        }
        Request::Resume {
            code: submitted,
            mat,
        } => {
            verify_pairing_code(pairing, peer_ip, &submitted, Some(mat))?;
            // Rotating the session must not race a release ACK or a category move.
            let _actions = acquire_actions(actions, stopping, "Secretary is busy; retry pairing")?;
            let session = token()?;
            {
                let mut guard = pairing_lock(pairing);
                if !guard.mats.contains_key(&mat) {
                    return Err(NOT_PAIRED.into());
                }
                let mut next = guard.clone();
                next.mats.insert(mat, session.clone());
                next.log_progress.remove(&mat);
                next.seen.insert(mat, Seen::now(None));
                write_json(&host_file(path), &next)?;
                *guard = next;
            }
            drop(_actions);
            write_response(stream, true, session.as_bytes()).map_err(message)?;
        }
        Request::Results { token, mat, rows } | Request::RevisionedResults { token, mat, rows } => {
            check_mat_token(pairing, mat, &token)?;
            // A structural edit and a result replay must see each other's committed state.
            let _actions = acquire_actions(actions, stopping, "Secretary is busy; retry results")?;
            check_mat_token(pairing, mat, &token)?;
            let count = apply_results(path, mat, rows)?;
            if count != 0 {
                let mut guard = pairing_lock(pairing);
                *guard.log_revision.entry(mat).or_default() += 1;
                guard.log_progress.remove(&mat);
            }
            drop(_actions);
            write_response(stream, true, &count.to_be_bytes()).map_err(message)?;
        }
        Request::ReceiptEpoch { token, mat } => {
            check_mat_token(pairing, mat, &token)?;
            write_response(stream, true, receipt_epoch.as_bytes()).map_err(message)?;
        }
        Request::ReceiptMissing {
            token,
            mat,
            division,
            ids,
        } => {
            check_mat_token(pairing, mat, &token)?;
            let _actions = acquire_actions(actions, stopping, "Secretary is busy; retry recovery")?;
            let store = Store::open_read_only(path).map_err(message)?;
            if !store
                .list_divisions_on_mat(mat)
                .map_err(message)?
                .contains(&division)
            {
                return Err("Division is not assigned to this mat".into());
            }
            let rows = store.load_outbox().map_err(message)?;
            let existing: BTreeMap<_, _> = rows
                .iter()
                .filter(|row| row.division == division)
                .map(|row| (&row.id, row))
                .collect();
            let mut missing = false;
            for (id, digest) in ids {
                match existing.get(&id) {
                    Some(row) if outbox_prefix([*row])?.digest != digest => {
                        return Err(BACKUP_RECOVERY_CONFLICT.into());
                    }
                    Some(_) => {}
                    None => missing = true,
                }
            }
            drop(_actions);
            write_response(stream, true, &[u8::from(missing)]).map_err(message)?;
        }
        Request::ReceiptPrefix {
            token,
            mat,
            division,
        } => {
            check_mat_token(pairing, mat, &token)?;
            let _actions = acquire_actions(actions, stopping, "Secretary is busy; retry recovery")?;
            let prefix = host_outbox_prefix(path, mat, division)?;
            drop(_actions);
            write_response(stream, true, &serde_json::to_vec(&prefix).map_err(message)?)
                .map_err(message)?;
        }
        Request::RestoreResultSuffix {
            token,
            mat,
            division,
            prefix,
            rows,
        } => {
            check_mat_token(pairing, mat, &token)?;
            let _actions = acquire_actions(actions, stopping, "Secretary is busy; retry recovery")?;
            check_mat_token(pairing, mat, &token)?;
            if rows.iter().any(|row| row.division != division.0)
                || host_outbox_prefix(path, mat, division)? != prefix
            {
                return Err(BACKUP_RECOVERY_CONFLICT.into());
            }
            let count = apply_results(path, mat, rows)?;
            if count != 0 {
                let mut guard = pairing_lock(pairing);
                *guard.log_revision.entry(mat).or_default() += 1;
                guard.log_progress.remove(&mat);
            }
            drop(_actions);
            write_response(stream, true, &count.to_be_bytes()).map_err(message)?;
        }
        Request::BracketRefresh {
            token,
            mat,
            stages,
            revisions,
        } => {
            check_mat_token(pairing, mat, &token)?;
            let _actions = acquire_actions(actions, stopping, "Secretary is busy; retry refresh")?;
            remember_stage_support(path, pairing, mat, &token, stages)?;
            let store = Store::open(path).map_err(message)?;
            if !stages.supports_all() {
                let db = rusqlite::Connection::open_with_flags(
                    path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .map_err(message)?;
                check_legacy_stage_formats(&db, mat, &[], stages)?;
            }
            let revisions = revisions.into_iter().collect::<BTreeMap<_, _>>();
            let corrected: BTreeSet<_> = store
                .protest_corrected_divisions()
                .map_err(message)?
                .into_iter()
                .collect();
            let mut changed = Vec::<NetworkBracket>::new();
            for division in store.list_divisions_on_mat(mat).map_err(message)? {
                let revision = store.bracket_revision(division).map_err(message)?;
                let supplied = revisions.get(&division.0).cloned().unwrap_or_default();
                if revision.0 < supplied.0 || (revision.0 == supplied.0 && revision != supplied) {
                    return Err(BRACKET_CONFLICT.into());
                }
                if revision.0 > supplied.0 {
                    // A revisioned bracket without its correction history is not usable.
                    if corrected.contains(&division) {
                        return Err(HISTORY_UPGRADE_REQUIRED.into());
                    }
                    let (division, bracket, _) = store.load_division(division).map_err(message)?;
                    changed.push((
                        division,
                        bracket.ok_or("Updated bracket is missing")?,
                        revision,
                    ));
                }
            }
            drop(_actions);
            let bytes = serde_json::to_vec(&changed).map_err(message)?;
            if bytes.len() > MAX_PACKET {
                return Err("Updated brackets are too large for direct transfer".into());
            }
            write_response(stream, true, &bytes).map_err(message)?;
        }
    }
    Ok(())
}

fn address_proof(token: &str, mat: u16, challenge: &[u8; 32]) -> Hmac<Sha256> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("HMAC accepts any key length");
    mac.update(b"ChampTKD address proof v1");
    mac.update(&mat.to_be_bytes());
    mac.update(challenge);
    mac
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
            stages: StageSupport::CURRENT,
            canonical_history: true,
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
            token: token.clone(),
        },
    )?;
    let sent = saved_result_receipts(&path);
    Ok(Client {
        path,
        server: Arc::new(Mutex::new(server)),
        sync_gate: Arc::new(Mutex::new(())),
        stopped: Arc::default(),
        pairing_expired: Arc::default(),
        mat,
        code,
        token: Arc::new(Mutex::new(token)),
        sent: Arc::new(Mutex::new(sent)),
        assignment_view_pending: Arc::new(AtomicBool::new(false)),
        receipt_epoch: Arc::new(Mutex::new(None)),
        monitor_supported: Arc::default(),
        log_epoch: Arc::default(),
    })
}

fn saved_result_receipts(path: &Path) -> BTreeSet<String> {
    let read = || -> rusqlite::Result<BTreeSet<String>> {
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let _ = db.busy_timeout(Duration::from_secs(5));
        let has_receipts: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='lan_result_receipt')",
            [],
            |row| row.get(0),
        )?;
        if !has_receipts {
            return Ok(BTreeSet::new());
        }
        let mut statement = db.prepare("SELECT id FROM lan_result_receipt")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        rows.collect()
    };
    read().unwrap_or_else(|error| {
        // An older or temporarily unreadable copy can still rely on the host's idempotent ACK.
        tracing::warn!("could not load saved LAN acknowledgements: {error}");
        BTreeSet::new()
    })
}

fn saved_local_receipts(path: &Path) -> Result<BTreeSet<String>, String> {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(message)?;
    let _ = db.busy_timeout(Duration::from_secs(5));
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='lan_local_result_receipt')",
            [],
            |row| row.get(0),
        )
        .map_err(message)?;
    if !exists {
        return Ok(BTreeSet::new());
    }
    let mut statement = db
        .prepare("SELECT id FROM lan_local_result_receipt")
        .map_err(message)?;
    let rows = statement.query_map([], |row| row.get(0)).map_err(message)?;
    rows.collect::<Result<_, _>>().map_err(message)
}

/// Joining downloads a separate copy and retires the old sender. Refuse the switch while
/// the current copy holds locally recorded results that it still owns and has not sent.
pub(crate) fn ensure_join_preserves_results(
    path: &Path,
    current: Option<&Client>,
) -> Result<(), String> {
    let current = current.filter(|client| client.path == path);
    let mat = current
        .map(|client| client.mat)
        .or_else(|| Pairing::load(path).map(|pairing| pairing.mat));
    let Some(mat) = mat else {
        return Ok(());
    };

    let mut sent = saved_result_receipts(path);
    if let Some(cached) = current.and_then(|client| try_lock_available(&client.sent)) {
        sent.extend(cached.iter().cloned());
    }
    let store = Store::open_read_only(path).map_err(message)?;
    let assigned = store.list_divisions_on_mat(mat).map_err(message)?;
    if store
        .load_outbox()
        .map_err(message)?
        .iter()
        .any(|row| assigned.contains(&row.division) && !sent.contains(&row.id))
    {
        return Err("lan.pendingBeforeJoin".into());
    }
    Ok(())
}

impl Client {
    /// Called under mat_actions. Do not wait for sync_gate: an offline peer may
    /// take seconds to time out and a concurrent rebind may itself need mat_actions.
    /// Keep the database, pairing file and outbox available for explicit recovery.
    pub(crate) fn with_stopped_sender<T>(
        &self,
        finish: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return Err("lan.rebindNotReady".into());
        }
        let result = finish();
        if result.is_err() {
            self.stopped.store(false, Ordering::Release);
        }
        result
    }

    fn check_sender(&self) -> Result<(), String> {
        if self.stopped.load(Ordering::Acquire) {
            return Err("lan.rebindNotReady".into());
        }
        if self.pairing_expired.load(Ordering::Acquire) {
            return Err(PAIRING_EXPIRED.into());
        }
        Ok(())
    }

    fn request(&self, packet: &Request) -> Result<(TcpStream, Vec<u8>), String> {
        self.check_sender()?;
        request(self.server(), packet)
    }

    pub(crate) fn sync_logs(
        &self,
        upload: &mut Upload,
        active: impl Fn() -> bool,
    ) -> Result<(), String> {
        if self.check_sender().is_err() || !active() {
            return Ok(());
        }
        let Some(epoch) = self
            .log_epoch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return Ok(());
        };
        let token = self
            .token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let (_, reply) = exchange_with_limit(
            self.server(),
            &Request::LogRevision {
                token: token.clone(),
                mat: self.mat,
            },
            8,
        )
        .map_err(RequestFailure::into_message)?;
        let revision = u64::from_be_bytes(reply.try_into().map_err(|_| "Invalid log revision")?);
        upload.sync(&self.path, &epoch, |mut frame| {
            // Strike attempts have no .jnl. Never report their history delivered until
            // the normal results channel has received the secretary's acknowledgment.
            if let Frame::Report(source, Progress::Ready) = frame {
                frame = Frame::Report(
                    source,
                    match ensure_join_preserves_results(&self.path, Some(self)) {
                        Ok(()) => Progress::Ready,
                        Err(error) if error == "lan.pendingBeforeJoin" => Progress::Pending,
                        Err(_) => Progress::Failed,
                    },
                );
            }
            if !active() || self.check_sender().is_err() {
                return Err("Mat changed".into());
            }
            let (_, reply) = exchange_with_limit(
                self.server(),
                &Request::CompetitionLogs {
                    revision,
                    token: token.clone(),
                    mat: self.mat,
                    epoch: epoch.clone(),
                    frame,
                },
                512,
            )
            .map_err(RequestFailure::into_message)?;
            serde_json::from_slice::<Receipt>(&reply).map_err(message)
        })
    }

    pub(crate) fn monitor_supported(&self) -> bool {
        self.monitor_supported.load(Ordering::Acquire) && self.check_sender().is_ok()
    }

    pub(crate) fn publish_live(&self, live: Live) -> Result<(), String> {
        if !self.monitor_supported() {
            return Ok(());
        }
        let token = self
            .token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        exchange_with_limit(
            self.server(),
            &Request::LiveMat {
                token,
                mat: self.mat,
                live: Box::new(live),
            },
            256,
        )
        .map_err(RequestFailure::into_message)?;
        Ok(())
    }

    /// The client of a mat that has already been joined by this app: the tournament file and the
    /// pairing beside it are enough, and a stale session is renewed on the first send.
    pub(crate) fn restored(path: PathBuf) -> Option<Self> {
        let pairing = Pairing::load(&path)?;
        let server = server_addr(&pairing.address).ok()?;
        let sent = saved_result_receipts(&path);
        Some(Client {
            path,
            server: Arc::new(Mutex::new(server)),
            sync_gate: Arc::new(Mutex::new(())),
            stopped: Arc::default(),
            pairing_expired: Arc::default(),
            mat: pairing.mat,
            code: pairing.code,
            token: Arc::new(Mutex::new(pairing.token)),
            sent: Arc::new(Mutex::new(sent)),
            assignment_view_pending: Arc::new(AtomicBool::new(false)),
            receipt_epoch: Arc::new(Mutex::new(None)),
            monitor_supported: Arc::default(),
            log_epoch: Arc::default(),
        })
    }

    pub(crate) fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.server, &other.server)
    }

    fn server(&self) -> SocketAddr {
        *self
            .server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn save_connection(&self, server: SocketAddr, token: &str) -> Result<(), String> {
        write_json(
            &mat_file(&self.path),
            &Pairing {
                address: server.to_string(),
                code: self.code.clone(),
                mat: self.mat,
                token: token.to_owned(),
            },
        )
    }

    pub(crate) fn rebind<T>(
        &self,
        address: &str,
        confirm_current: impl FnOnce() -> Result<T, String>,
    ) -> Result<(), String> {
        let server = server_addr(address).map_err(|_| "lan.rebindInvalidAddress")?;
        let _sync = try_lock_or_busy(&self.sync_gate, "lan.rebindBusy")?;
        if self.stopped.load(Ordering::Acquire) {
            return Err("lan.rebindNotReady".into());
        }
        let token = self
            .token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if token.is_empty() {
            return Err("lan.rebindNotReady".into());
        }
        let mut challenge = [0; 32];
        getrandom::fill(&mut challenge).map_err(|_| "lan.rebindUnavailable")?;
        let (_, proof) = exchange_with_limit(
            server,
            &Request::AddressProof {
                mat: self.mat,
                challenge,
            },
            32,
        )
        .map_err(|error| match error {
            RequestFailure::Refused(_) => "lan.rebindIdentity",
            _ => "lan.rebindUnavailable",
        })?;
        address_proof(&token, self.mat, &challenge)
            .verify_slice(&proof)
            .map_err(|_| "lan.rebindIdentity")?;
        let _current = confirm_current()?;
        if self.stopped.load(Ordering::Acquire) {
            return Err("lan.rebindNotReady".into());
        }
        self.save_connection(server, &token).map_err(|error| {
            tracing::warn!("could not save changed secretary address: {error}");
            "lan.rebindSaveFailed"
        })?;
        *self
            .server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = server;
        *self
            .receipt_epoch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        // AddressProof confirmed the original secretary, even when it moved
        // while a different tournament was listening at the previous address.
        self.pairing_expired.store(false, Ordering::Release);
        Ok(())
    }

    fn resume(&self) -> Result<(), String> {
        self.check_sender()?;
        let server = self.server();
        let (_, session) = exchange(
            server,
            &Request::Resume {
                code: self.code.clone(),
                mat: self.mat,
            },
        )
        .map_err(|error| match error {
            // An obsolete code must not keep consuming the operator's manual
            // pairing attempts on every automatic sync or result confirmation.
            RequestFailure::Refused(reason) if reason == INVALID_CODE || reason == NOT_PAIRED => {
                self.pairing_expired.store(true, Ordering::Release);
                PAIRING_EXPIRED.to_owned()
            }
            other => other.into_message(),
        })?;
        self.check_sender()?;
        let token = String::from_utf8(session).map_err(message)?;
        if let Err(error) = self.save_connection(server, &token) {
            tracing::warn!("could not persist renewed secretary pairing: {error}");
        }
        *self
            .token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = token;
        Ok(())
    }

    /// Sends what the secretary has not taken yet. A session the secretary forgot (it was
    /// restarted or the tournament was reopened) is renewed once, so the operator sees nothing.
    pub(crate) fn send(&self) -> Result<u32, String> {
        let _sync = self
            .sync_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.check_sender()?;
        let pending = {
            let sent = self
                .sent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let store = Store::open_read_only(&self.path).map_err(message)?;
            let owned = store.list_divisions_on_mat(self.mat).map_err(message)?;
            store
                .load_outbox()
                .map_err(message)?
                .iter()
                .any(|row| owned.contains(&row.division) && !sent.contains(&row.id))
        };
        if !pending {
            return Ok(0);
        }
        let recovered = self.recover_missing_results()?;
        self.send_results()
            .map(|count| count.saturating_add(recovered))
            .map_err(RequestFailure::into_message)
    }

    fn send_results(&self) -> Result<u32, RequestFailure> {
        let mut sent = self
            .sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match self.send_once(&mut sent) {
            Err(RequestFailure::Refused(error)) if error == "Mat pairing is no longer valid" => {
                self.resume().map_err(RequestFailure::Local)?;
                self.send_once(&mut sent)
            }
            other => other,
        }
    }

    fn send_once(&self, sent: &mut BTreeSet<String>) -> Result<u32, RequestFailure> {
        let store =
            Store::open(&self.path).map_err(|error| RequestFailure::Local(message(error)))?;
        let allowed = store
            .list_divisions_on_mat(self.mat)
            .map_err(|error| RequestFailure::Local(message(error)))?;
        let versions = allowed
            .iter()
            .map(|&division| {
                Ok((
                    division,
                    store
                        .bracket_revision(division)
                        .map_err(|error| RequestFailure::Local(message(error)))?,
                ))
            })
            .collect::<Result<BTreeMap<_, _>, RequestFailure>>()?;
        let mut groups = BTreeMap::<DivisionId, Vec<WireRow>>::new();
        for item in store
            .load_outbox()
            .map_err(|error| RequestFailure::Local(message(error)))?
        {
            if let Some(bracket_revision) = versions.get(&item.division) {
                if !sent.contains(&item.id) {
                    groups.entry(item.division).or_default().push(WireRow {
                        bracket_revision: bracket_revision.clone(),
                        ..item.into()
                    });
                }
            }
        }
        let token = self
            .token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let mut count = 0u32;
        let mut stale = false;
        let mut failure = None;
        for (division, rows) in groups {
            let revised = rows.iter().any(|row| row.bracket_revision.0 != 0);
            let envelope = serde_json::to_vec(&result_request(
                revised,
                token.clone(),
                self.mat,
                Vec::new(),
            ))
            .map_err(|error| RequestFailure::Local(message(error)))?
            .len();
            let mut pending = rows.into_iter().peekable();
            while pending.peek().is_some() {
                let (applied, ids) = match result_batch(&mut pending, envelope)
                    .map_err(RequestFailure::Local)
                    .and_then(|batch| self.send_batch(revised, &token, batch))
                {
                    Ok(receipt) => receipt,
                    Err(RequestFailure::Refused(error))
                        if error == BRACKET_CONFLICT
                            || (revised
                                && error.contains("unknown variant")
                                && error.contains("revisioned_results")) =>
                    {
                        stale = true;
                        break;
                    }
                    Err(RequestFailure::Refused(error))
                        if error == "Mat pairing is no longer valid"
                            || error == "Secretary is busy; retry results" =>
                    {
                        return Err(RequestFailure::Refused(error));
                    }
                    Err(error @ RequestFailure::Transport(_)) => return Err(error),
                    Err(error) => {
                        failure.get_or_insert_with(|| {
                            format!("Category {}: {}", division.0, error.into_message())
                        });
                        break;
                    }
                };
                self.save_result_receipts(&ids, usize::try_from(applied).ok() == Some(ids.len()))
                    .map_err(RequestFailure::Local)?;
                sent.extend(ids);
                count = count.saturating_add(applied);
            }
        }
        if stale {
            Err(RequestFailure::Refused(BRACKET_CONFLICT.into()))
        } else if let Some(error) = failure {
            Err(RequestFailure::Local(error))
        } else {
            Ok(count)
        }
    }

    fn send_batch(
        &self,
        revised: bool,
        token: &str,
        rows: Vec<WireRow>,
    ) -> Result<(u32, Vec<String>), RequestFailure> {
        self.check_sender().map_err(RequestFailure::Local)?;
        let ids = rows.iter().map(|row| row.id.clone()).collect();
        let packet = result_request(revised, token.to_owned(), self.mat, rows);
        let (_, response) = exchange(self.server(), &packet)?;
        let bytes = response
            .try_into()
            .map_err(|_| RequestFailure::Transport("Invalid result acknowledgement".into()))?;
        Ok((u32::from_be_bytes(bytes), ids))
    }

    fn save_result_receipts(&self, ids: &[String], locally_applied: bool) -> Result<(), String> {
        let mut c = rusqlite::Connection::open(&self.path).map_err(message)?;
        let _ = c.busy_timeout(Duration::from_secs(5));
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS lan_result_receipt(id TEXT PRIMARY KEY);
         CREATE TABLE IF NOT EXISTS lan_local_result_receipt(id TEXT PRIMARY KEY)",
        )
        .map_err(message)?;
        let tx = c.transaction().map_err(message)?;
        for id in ids {
            tx.execute(
                "INSERT OR IGNORE INTO lan_result_receipt(id) VALUES(?1)",
                [id],
            )
            .map_err(message)?;
            if locally_applied {
                tx.execute(
                    "INSERT OR IGNORE INTO lan_local_result_receipt(id) VALUES(?1)",
                    [id],
                )
                .map_err(message)?;
            }
        }
        tx.commit().map_err(message)
    }

    fn refresh_assignments(
        &self,
        actions: &Mutex<()>,
        refresh_view: &mut Option<impl FnOnce() -> Result<(), String>>,
    ) -> Result<bool, String> {
        let mut sent = self
            .sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self
            .token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
        {
            self.resume()?;
        }
        let mut local = Store::open(&self.path).map_err(message)?;
        let local_metadata: BTreeMap<_, _> = local
            .assignment_metadata(self.mat)
            .map_err(message)?
            .into_iter()
            .map(|item| (item.id, item))
            .collect();
        let cached_codes = local.cached_assignment_codes(self.mat).map_err(message)?;
        let banner_revision;
        let transfer_after = {
            let db = rusqlite::Connection::open(&self.path).map_err(message)?;
            let _ = db.busy_timeout(Duration::from_secs(5));
            banner_revision = crate::tournament_banner::revision(&db).unwrap_or_default();
            if db
                .table_exists(None, "lan_transfer_cursor")
                .map_err(message)?
            {
                db.query_row(
                    "SELECT COALESCE(MAX(seq),0) FROM lan_transfer_cursor",
                    [],
                    |row| row.get(0),
                )
                .map_err(message)?
            } else {
                0
            }
        };
        let history_revisions = local
            .received_assignment_history(self.mat)
            .map_err(message)?;
        let history_proofs = if history_revisions.is_empty() {
            Vec::new()
        } else {
            let outbox = local.load_outbox().map_err(message)?;
            history_revisions
                .into_iter()
                .map(|(id, revision)| {
                    let prefix = outbox_prefix(
                        outbox
                            .iter()
                            .filter(|row| row.division.0 == id && sent.contains(&row.id)),
                    )?;
                    Ok((id, AssignmentHistoryProof { revision, prefix }))
                })
                .collect::<Result<Vec<_>, String>>()?
        };
        let receive = || {
            let token = self
                .token
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            self.request(&Request::AssignmentRefresh {
                token,
                mat: self.mat,
                stages: StageSupport::CURRENT,
                known: local_metadata.keys().map(|id| id.0).collect(),
                metadata: true,
                cached_codes: cached_codes.clone(),
                history_proofs: Some(history_proofs.clone()),
                transfer_after: Some(transfer_after),
                banner_revision: Some(banner_revision.clone()),
            })
        };
        let response = match receive() {
            Err(error) if error == "Mat pairing is no longer valid" => {
                self.resume()?;
                receive()
            }
            other => other,
        };
        let bytes = match response {
            Ok((_, bytes)) => bytes,
            Err(error)
                if error.contains("unknown variant") && error.contains("assignment_refresh") =>
            {
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        let snapshot: AssignmentSnapshot = serde_json::from_slice(&bytes).map_err(message)?;
        self.monitor_supported
            .store(snapshot.monitor, Ordering::Release);
        *self
            .log_epoch
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = snapshot.log_epoch;
        let _actions = try_lock_or_busy(actions, BRACKET_WAITING)?;
        self.check_sender()?;
        if let Some(banner) = snapshot.banner {
            // A bad image or a busy cache must never block result delivery.
            if let Err(error) = crate::tournament_banner::save(
                &self.path,
                banner.data_url.as_deref(),
                banner.date.as_deref(),
            ) {
                tracing::warn!(%error, "Cannot cache tournament banner");
            }
        }
        if let Some(officials) = snapshot.report_officials.as_ref() {
            if local.load_report_officials().map_err(message)? != *officials {
                local.save_report_officials(officials).map_err(message)?;
            }
        }
        let desired: BTreeSet<_> = snapshot.current.iter().map(|id| DivisionId(*id)).collect();
        let mut history_ids: BTreeSet<_> = snapshot.canonical_history.into_iter().collect();
        // Even older heads send the full receipt history for incoming draws.
        // Install it with the draw so a transferred final retains the semifinal
        // timestamp. The store verifies the revision and all cached local rows,
        // and records imported results as acknowledged before the queue opens.
        for (division, bracket, scored, _) in &snapshot.assigned {
            let incoming_draw = (bracket.is_some() || scored.is_some())
                && !local_metadata.contains_key(&division.id);
            if bracket.as_ref().is_some_and(bracket_has_protest_history)
                || snapshot.receipts.iter().any(|row| {
                    row.division == division.id.0
                        && (incoming_draw || row.id.starts_with("protest-"))
                })
            {
                history_ids.insert(division.id);
            }
        }
        let removed: Vec<_> = local_metadata
            .keys()
            .filter(|id| !desired.contains(id))
            .copied()
            .collect();
        let incoming: Vec<_> = snapshot
            .assigned
            .into_iter()
            .filter(|(d, _, _, _)| {
                history_ids.contains(&d.id) || !local_metadata.contains_key(&d.id)
            })
            .collect();
        if !history_ids.iter().all(|id| {
            desired.contains(id)
                && incoming
                    .iter()
                    .any(|(division, _, _, _)| division.id == *id)
        }) {
            return Err(BRACKET_CONFLICT.into());
        }
        let membership_changed = !removed.is_empty() || !incoming.is_empty();
        let metadata = snapshot
            .metadata
            .into_iter()
            .filter(|item| {
                desired.contains(&item.id)
                    && local_metadata.get(&item.id).is_some_and(|old| old != item)
            })
            .collect::<Vec<_>>();
        let changed = membership_changed || !metadata.is_empty();
        let pure_removal = !removed.is_empty() && incoming.is_empty() && metadata.is_empty();
        if changed
            && local
                .load_mat_state()
                .map_err(message)?
                .is_some_and(|state| {
                    state.on_board && (!pure_removal || removed.contains(&state.division))
                })
        {
            return Err(BRACKET_WAITING.into());
        }
        let mut history: BTreeMap<_, Vec<OutboxItem>> =
            history_ids.iter().map(|&id| (id, Vec::new())).collect();
        if membership_changed {
            let c = rusqlite::Connection::open(&self.path).map_err(message)?;
            let _ = c.busy_timeout(Duration::from_secs(5));
            c.execute_batch("CREATE TABLE IF NOT EXISTS lan_result_receipt(id TEXT PRIMARY KEY)")
                .map_err(message)?;
            let outbox = local.load_outbox().map_err(message)?;
            for receipt in snapshot.receipts {
                if let Some(rows) = history.get_mut(&DivisionId(receipt.division)) {
                    rows.push(receipt.into());
                    continue;
                }
                if outbox.iter().any(|row| {
                    row.id == receipt.id
                        && row.division.0 == receipt.division
                        && row.bout == receipt.bout
                        && row.attempt_seq == receipt.attempt_seq
                        && row.payload_json == receipt.payload_json
                }) {
                    c.execute(
                        "INSERT OR IGNORE INTO lan_result_receipt(id) VALUES(?1)",
                        [&receipt.id],
                    )
                    .map_err(message)?;
                }
            }
            let receipts = c
                .prepare("SELECT id FROM lan_result_receipt")
                .map_err(message)?
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(message)?
                .collect::<Result<BTreeSet<_>, _>>()
                .map_err(message)?;
            let pending: BTreeSet<_> = local
                .load_outbox()
                .map_err(message)?
                .into_iter()
                .filter(|r| !sent.contains(&r.id) && !receipts.contains(&r.id))
                .map(|r| r.division)
                .collect();
            if removed.iter().any(|id| pending.contains(id))
                || incoming
                    .iter()
                    .any(|(d, _, _, _)| !history_ids.contains(&d.id) && pending.contains(&d.id))
            {
                return Err(BRACKET_CONFLICT.into());
            }
        }
        if changed {
            let history: Vec<_> = history.into_iter().collect();
            local
                .receive_assignments_with_marks(
                    self.mat,
                    &removed,
                    &incoming,
                    &metadata,
                    &snapshot.stale_codes,
                    (&snapshot.delegations, &snapshot.entries, &snapshot.teams),
                    &history,
                    snapshot.attendance.as_deref(),
                )
                .map_err(|error| match error {
                    champ_store::StoreError::AssignmentHistoryConflict => BRACKET_CONFLICT.into(),
                    other => message(other),
                })?;
            sent.extend(
                history
                    .into_iter()
                    .flat_map(|(_, rows)| rows.into_iter().map(|row| row.id)),
            );
            self.assignment_view_pending.store(true, Ordering::Release);
        }
        let view_pending = self.assignment_view_pending.load(Ordering::Acquire);
        if view_pending {
            if let Some(refresh) = refresh_view.take() {
                refresh()?;
                self.assignment_view_pending.store(false, Ordering::Release);
            }
        }
        // Record only completed moves involving this mat, once per local copy.
        if let Some(latest) = snapshot.transfers.first() {
            let db = rusqlite::Connection::open(&self.path).map_err(message)?;
            let _ = db.busy_timeout(Duration::from_secs(5));
            db.execute_batch("CREATE TABLE IF NOT EXISTS lan_transfer_cursor(id INTEGER PRIMARY KEY,seq INTEGER NOT NULL)").map_err(message)?;
            db.execute(
                "INSERT OR REPLACE INTO lan_transfer_cursor(id,seq) VALUES (1,?1)",
                [latest.seq],
            )
            .map_err(message)?;
            for event in snapshot.transfers.iter().rev() {
                event.log(self.mat);
            }
        }
        // The queue removal is durable before acknowledgement. A lost ACK is retried.
        if !snapshot.release.is_empty() {
            if let Some(refresh) = refresh_view.take() {
                refresh()?;
            }
            // Read only after queue removal. Writes now require ownership and
            // cannot race the durable snapshot, even after a lost release ACK.
            let c = rusqlite::Connection::open(&self.path).map_err(message)?;
            let _ = c.busy_timeout(Duration::from_secs(5));
            let mut attendance = Vec::new();
            for &(id, _) in &snapshot.release {
                attendance.extend(champ_store::attendance::for_division(&c, id).map_err(message)?);
            }
            self.request(&Request::AssignmentReleased {
                attendance: Some(attendance),
                token: self
                    .token
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone(),
                mat: self.mat,
                divisions: snapshot.release,
            })?;
        }
        Ok(changed || view_pending || refresh_view.is_none())
    }

    fn refresh(
        &self,
        actions: &Mutex<()>,
        refresh_view: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut refresh_view = Some(refresh_view);
        if self.refresh_assignments(actions, &mut refresh_view)? {
            return Ok(());
        }
        let sent = self
            .sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut local = Store::open(&self.path).map_err(message)?;
        let assigned = local.list_divisions_on_mat(self.mat).map_err(message)?;
        let revisions = assigned
            .iter()
            .map(|&division| {
                Ok((
                    division.0,
                    local.bracket_revision(division).map_err(message)?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let receive = || {
            let token = self
                .token
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            self.request(&Request::BracketRefresh {
                token,
                mat: self.mat,
                stages: StageSupport::CURRENT,
                revisions: revisions.clone(),
            })
        };
        let response = match receive() {
            Err(error) if error == "Mat pairing is no longer valid" => {
                self.resume()?;
                receive()
            }
            other => other,
        };
        let (_, bytes) = match response {
            // An older secretary understands results but does not have draw updates.
            Err(error)
                if error.contains("unknown variant") && error.contains("bracket_refresh") =>
            {
                return Ok(());
            }
            other => other?,
        };
        let changed: Vec<NetworkBracket> = serde_json::from_slice(&bytes).map_err(message)?;
        if changed.is_empty() {
            return Ok(());
        }
        if changed
            .iter()
            .any(|(_, bracket, _)| bracket_has_protest_history(bracket))
        {
            return Err(HISTORY_HEAD_UPGRADE_REQUIRED.into());
        }
        let _actions = try_lock_or_busy(actions, BRACKET_WAITING)?;
        self.check_sender()?;
        if local
            .load_mat_state()
            .map_err(message)?
            .is_some_and(|state| state.on_board)
        {
            return Err(BRACKET_WAITING.into());
        }
        let ids: BTreeSet<_> = changed.iter().map(|(division, _, _)| division.id).collect();
        if !ids.iter().all(|division| assigned.contains(division)) {
            return Err(BRACKET_CONFLICT.into());
        }
        // A historical result holds only its own division on the previous revision.
        let pending: BTreeSet<_> = local
            .load_outbox()
            .map_err(message)?
            .into_iter()
            .filter(|row| !sent.contains(&row.id))
            .map(|row| row.division)
            .collect();
        let conflict = !ids.is_disjoint(&pending);
        let ready: Vec<_> = changed
            .into_iter()
            .filter(|(division, _, _)| !pending.contains(&division.id))
            .collect();
        if !ready.is_empty() {
            local.receive_brackets(&ready).map_err(message)?;
            if let Some(refresh) = refresh_view.take() {
                refresh()?;
            }
        }
        if conflict {
            Err(BRACKET_CONFLICT.into())
        } else {
            Ok(())
        }
    }

    // A new head can have opened an older database. Verify its result history before
    // accepting its category plan, even when the mat has no unsent results.
    fn recover_missing_results(&self) -> Result<u32, String> {
        let mut epoch = self
            .receipt_epoch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if epoch.as_deref() == Some("") {
            return Ok(0); // Legacy peer, until the connection changes or the mat restarts.
        }
        let sent = self
            .sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if sent.is_empty() {
            return Ok(0);
        }
        let current_token = || {
            self.token
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        };
        let probe = || {
            self.request(&Request::ReceiptEpoch {
                token: current_token(),
                mat: self.mat,
            })
        };
        let response = match probe() {
            Err(error) if error == "Mat pairing is no longer valid" => {
                self.resume()?;
                probe()
            }
            other => other,
        };
        let (_, bytes) = match response {
            Err(error) if error.contains("unknown variant") && error.contains("receipt_epoch") => {
                *epoch = Some(String::new());
                return Ok(0);
            }
            other => other?,
        };
        let peer_epoch = String::from_utf8(bytes).map_err(message)?;
        if peer_epoch.is_empty() {
            return Err("Invalid secretary recovery acknowledgement".into());
        }
        if epoch.as_deref() == Some(peer_epoch.as_str()) {
            return Ok(0);
        }
        let store = Store::open_read_only(&self.path).map_err(message)?;
        let local_origins = saved_local_receipts(&self.path)?;
        let outbox = store.load_outbox().map_err(message)?;
        let mut plans = Vec::new();
        for division in store.list_divisions_on_mat(self.mat).map_err(message)? {
            let local: Vec<_> = outbox
                .iter()
                .filter(|row| row.division == division)
                .collect();
            let known = local
                .iter()
                .copied()
                .filter(|row| sent.contains(&row.id))
                .collect::<Vec<_>>();
            let mut missing = false;
            // This is a bounded query even when the mat has a large result history.
            for batch in known.chunks(512) {
                let ids = batch
                    .iter()
                    .map(|&row| Ok((row.id.clone(), outbox_prefix([row])?.digest)))
                    .collect::<Result<_, String>>()?;
                let (_, bytes) = self.request(&Request::ReceiptMissing {
                    token: current_token(),
                    mat: self.mat,
                    division,
                    ids,
                })?;
                match bytes.as_slice() {
                    [0] => {}
                    [1] => missing = true,
                    _ => return Err("Invalid receipt reconciliation acknowledgement".into()),
                }
            }
            if !missing {
                continue;
            }
            let (_, bytes) = self.request(&Request::ReceiptPrefix {
                token: current_token(),
                mat: self.mat,
                division,
            })?;
            let prefix: OutboxPrefix = serde_json::from_slice(&bytes).map_err(message)?;
            // Only a missing suffix is safe to replay, in particular when a cancellation
            // follows a decision. The head's prefix must match every local row in order.
            let Some(accepted) = local.get(..prefix.count) else {
                return Err(BACKUP_RECOVERY_CONFLICT.into());
            };
            if outbox_prefix(accepted.iter().copied())? != prefix {
                return Err(BACKUP_RECOVERY_CONFLICT.into());
            }
            let mut end = prefix.count;
            for row in &local[prefix.count..] {
                if !sent.contains(&row.id) {
                    break;
                }
                if !local_origins.contains(&row.id) && !has_local_journal(&self.path, row) {
                    return Err(BACKUP_RECOVERY_CONFLICT.into());
                }
                end += 1;
            }
            if local[end..].iter().any(|row| sent.contains(&row.id)) {
                return Err(BACKUP_RECOVERY_CONFLICT.into());
            }
            if end > prefix.count {
                plans.push((
                    division,
                    store.bracket_revision(division).map_err(message)?,
                    local,
                    prefix.count,
                    end,
                ));
            }
        }
        drop(store);
        let mut recovered = 0u32;
        for (division, revision, local, mut offset, end) in plans {
            let token = current_token();
            let envelope = serde_json::to_vec(&Request::RestoreResultSuffix {
                token: token.clone(),
                mat: self.mat,
                division,
                prefix: OutboxPrefix {
                    count: usize::MAX,
                    digest: [u8::MAX; 32],
                },
                rows: Vec::new(),
            })
            .map_err(message)?
            .len();
            let mut pending = local[offset..end]
                .iter()
                .map(|&row| WireRow {
                    bracket_revision: revision.clone(),
                    ..row.clone().into()
                })
                .peekable();
            while pending.peek().is_some() {
                let rows = result_batch(&mut pending, envelope)?;
                let count = rows.len();
                let (_, bytes) = self
                    .request(&Request::RestoreResultSuffix {
                        token: token.clone(),
                        mat: self.mat,
                        division,
                        prefix: outbox_prefix(local[..offset].iter().copied())?,
                        rows,
                    })
                    .map_err(|error| {
                        if error == BRACKET_CONFLICT {
                            BACKUP_RECOVERY_CONFLICT.to_owned()
                        } else {
                            error
                        }
                    })?;
                let applied = u32::from_be_bytes(
                    bytes
                        .try_into()
                        .map_err(|_| "Invalid recovery acknowledgement")?,
                );
                if usize::try_from(applied).ok() != Some(count) {
                    return Err(BACKUP_RECOVERY_CONFLICT.into());
                }
                offset += count;
                recovered = recovered.saturating_add(applied);
            }
        }
        *epoch = Some(peer_epoch);
        Ok(recovered)
    }

    pub(crate) fn synchronize(
        &self,
        actions: &Mutex<()>,
        refresh_view: impl FnOnce() -> Result<(), String>,
    ) -> Result<u32, String> {
        let _sync = self
            .sync_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.check_sender()?;
        let recovered = self.recover_missing_results()?;
        let sent = match self.send_results() {
            Err(RequestFailure::Transport(error)) => return Err(error),
            other => other.map_err(RequestFailure::into_message),
        };
        self.check_sender()?;
        let refreshed = self.refresh(actions, refresh_view);
        match (sent, refreshed) {
            (Err(error), _) if error == BRACKET_CONFLICT => Err(error),
            (Ok(count), Ok(())) => Ok(count.saturating_add(recovered)),
            (Err(error), _) | (_, Err(error)) => Err(error),
        }
    }
}

fn has_local_journal(db: &Path, row: &OutboxItem) -> bool {
    let name = &row.journal;
    if !name.ends_with(".jnl")
        || !name.starts_with("bout-")
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    {
        return false;
    }
    crate::mat::journals_dir(db)
        .join(row.division.0.to_string())
        .join(name)
        .is_file()
}

/// A roster may have changed while the mat was offline. Never attach a result to
/// another team's athlete, even when both entry IDs still exist in the tournament.
fn check_team_fighters(
    division: &Division,
    bracket: &Bracket,
    key: BoutKey,
    teams: &[champ_core::Team],
    red: Option<champ_core::EntryId>,
    blue: Option<champ_core::EntryId>,
) -> Result<(), String> {
    if champ_mat::device_mode(division).ok() != Some(champ_bout::Mode::TeamSparring) {
        return Err(BRACKET_CONFLICT.into());
    }
    let (a, b) = bracket.bout_entrants(key).map_err(message)?;
    let member = |entrant, fighter| {
        division
            .entrants
            .iter()
            .find(|e| Some(e.id) == entrant)
            .and_then(|e| match e.participant {
                champ_core::Participant::Team(id) => teams.iter().find(|t| t.id == id),
                _ => None,
            })
            .is_some_and(|team| team.members.iter().any(|m| m.entry_id == fighter))
    };
    match (red, blue) {
        (None, None) => Ok(()),
        (Some(r), Some(s)) if r != s && member(a, r) && member(b, s) => Ok(()),
        _ => Err(BRACKET_CONFLICT.into()),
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
    let mut batch_ids = BTreeSet::<String>::new();
    for row in rows {
        let revision = row.bracket_revision.clone();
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
        if store.bracket_revision(row.division).map_err(message)? != revision {
            return Err(BRACKET_CONFLICT.into());
        }
        if row.id.is_empty()
            || row.id.chars().count() > 200
            || row.id.contains(['/', '\\'])
            || row.id.starts_with("protest-")
            || !batch_ids.insert(row.id.clone())
        {
            return Err("Invalid result id".into());
        }
        // A scored event's row names no journal; a bout's row names the mat's own.
        if !row.journal.is_empty()
            && (!row.journal.ends_with(".jnl")
                || row.journal.contains("..")
                || row.journal.len() > 128
                || !row
                    .journal
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')))
        {
            return Err("Invalid result journal name".into());
        }
        fresh.push(row);
    }
    let mut count = 0u32;
    let mut rosters = None;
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
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    brackets.entry(row.division)
                {
                    let (division, bracket, _) =
                        store.load_division(row.division).map_err(message)?;
                    let bracket = bracket.ok_or("Only bouts with a bracket can be sent")?;
                    entry.insert((division, bracket));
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
                            .record_tul_pass(
                                row.bout,
                                seq,
                                pass,
                                division.tuls_at(bracket, row.bout),
                            )
                            .map_err(message)?;
                    }
                    ResultPayload::ShortTulPass { seq, pass } if seq == row.attempt_seq => {
                        bracket
                            .record_short_tul_pass(
                                row.bout,
                                seq,
                                pass,
                                champ_core::TulsPerMeeting::One,
                            )
                            .map_err(message)?;
                    }
                    ResultPayload::TeamBout { bout, setup } => {
                        if rosters.is_none() {
                            rosters = Some(store.load_teams().map_err(message)?);
                        }
                        check_team_fighters(
                            division,
                            bracket,
                            row.bout,
                            rosters.as_deref().unwrap_or_default(),
                            bout.red_fighter,
                            bout.blue_fighter,
                        )?;
                        if let Some(setup) = setup {
                            if !setup.bouts.is_empty() || !setup.extra.is_empty() {
                                return Err(BRACKET_CONFLICT.into());
                            }
                            bracket
                                .start_team_match(
                                    row.bout,
                                    setup.coin_winner,
                                    setup.first_out,
                                    setup.red_absent,
                                    setup.blue_absent,
                                    setup.absent_penalty,
                                )
                                .map_err(message)?;
                        }
                        bracket.record_team_bout(row.bout, bout).map_err(message)?;
                    }
                    ResultPayload::TeamExtra { extra } => {
                        if rosters.is_none() {
                            rosters = Some(store.load_teams().map_err(message)?);
                        }
                        check_team_fighters(
                            division,
                            bracket,
                            row.bout,
                            rosters.as_deref().unwrap_or_default(),
                            Some(extra.red_fighter),
                            Some(extra.blue_fighter),
                        )?;
                        bracket
                            .record_team_extra(row.bout, extra)
                            .map_err(message)?;
                    }
                    ResultPayload::Decided { side, method } => {
                        bracket.decide(row.bout, side, method).map_err(message)?;
                    }
                    ResultPayload::Cancelled { cancels }
                        if !cancels.is_empty()
                            && bracket.bout(row.bout).map_err(message)?.team.is_some() =>
                    {
                        // The outbox holds one row per fight, but the bracket only one match.
                        bracket.reset_team_match(row.bout).map_err(message)?;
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
mod team_rehearsal;

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use champ_core::{AttemptOutcome, AttemptScores};
    use serde_json::json;

    /// A tournament prepared on the secretary's side with one mat's groups on it.
    pub(crate) fn prepared(
        dir: &Path,
        name: &str,
        mat: u16,
        extra: serde_json::Value,
    ) -> std::path::PathBuf {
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
        assert_eq!(client.synchronize(&Mutex::new(()), || Ok(())).unwrap(), 0);
        let mut upload = crate::competition_logs::Upload::default();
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
                    expected_revision: None,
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
                    expected_revision: None,
                },
                UnixMillis(4),
            )
            .unwrap();
        }
        let unavailable = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut offline = client.clone();
        offline.server = Arc::new(Mutex::new(unavailable.local_addr().unwrap()));
        drop(unavailable);
        assert!(offline.send().is_err());
        let secretary_store = Store::open(&secretary).unwrap();
        assert_eq!(secretary_store.load_outbox().unwrap().len(), 2);
        // A power meter has no .jnl. Copying all log files is not enough until
        // the secretary has accepted the tie-break and both of its readings.
        let local = Store::open_read_only(&operator).unwrap();
        let waiting = local.load_outbox().unwrap();
        assert_eq!(waiting.len(), 5);
        client.sync_logs(&mut upload, || true).unwrap();
        assert!(host.collection().pending.contains(&2));
        assert_eq!(local.load_outbox().unwrap(), waiting);
        assert_eq!(secretary_store.load_outbox().unwrap().len(), 2);
        assert_eq!(client.send().unwrap(), 3);
        assert!(host.collection().pending.contains(&2));
        assert_eq!(client.send().unwrap(), 0);
        client.sync_logs(&mut upload, || true).unwrap();
        assert!(host.collection().ready.contains(&2));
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
        let old_revision = pairing_lock(&host.pairing).log_revision[&2];
        assert_eq!(client.send().unwrap(), 1);
        assert!(host.collection().pending.contains(&2));
        // A delayed Ready from the previous sweep must not mask this close.
        request(
            client.server(),
            &Request::CompetitionLogs {
                token: client.token.lock().unwrap().clone(),
                epoch: client.log_epoch.lock().unwrap().clone().unwrap(),
                mat: 2,
                revision: old_revision,
                frame: Frame::Report("a".repeat(32), Progress::Ready),
            },
        )
        .unwrap();
        assert!(host.collection().pending.contains(&2));
        assert_eq!(client.send().unwrap(), 0);
        let (_, _, list) = secretary_store.load_division(division).unwrap();
        let list = list.unwrap();
        assert!(list.closed);
        assert_eq!(list.leaderboard()[0].id, red);
        assert_eq!(secretary_store.load_outbox().unwrap().len(), 6);
        let original = local.load_outbox().unwrap();
        let local_list = local.load_division(division).unwrap().2.unwrap();
        client.sync_logs(&mut upload, || true).unwrap();
        let events = dir.path().join("events.json");
        fs::write(&events, b"[]").unwrap();
        let out = dir.path().join("power.zip");
        let collection =
            crate::competition_logs::export(&secretary, &out, &events, host.collection()).unwrap();
        assert!(collection.ready.contains(&2) && !collection.local_error);
        let mut archive = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
        let content = io::read_to_string(archive.by_name("results.jsonl").unwrap()).unwrap();
        let rows: Vec<serde_json::Value> = content
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 6);
        assert_eq!(original.len(), 6);
        for (row, item) in rows.iter().zip(&original) {
            assert_eq!(row["id"], item.id);
            assert_eq!(row["journal"], "");
            assert_eq!(
                row["payload"],
                serde_json::from_str::<serde_json::Value>(&item.payload_json).unwrap()
            );
        }
        assert_eq!(rows[2]["payload"]["kind"], "reround");
        assert_eq!(rows[2]["payload"]["contested_place"], 1);
        assert_eq!(rows[3]["payload"]["result"]["Points"], 11);
        assert_eq!(rows[4]["payload"]["result"]["Points"], 9);
        assert_eq!(rows[5]["payload"]["kind"], "scored_closed");
        assert_eq!(local.load_outbox().unwrap(), original);
        assert_eq!(
            local.load_division(division).unwrap().2.unwrap(),
            local_list
        );
        assert_eq!(client.send().unwrap(), 0);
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
    fn automatic_host_requires_saved_pairing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secretary.champ");
        fs::write(&path, []).unwrap();
        for invalid in [None, Some("{broken"), Some(r#"{"code":""}"#)] {
            let file = host_file(&path);
            if let Some(invalid) = invalid {
                fs::write(&file, invalid).unwrap();
            }
            let restored = Host::restore_with(path.clone(), Arc::default(), || {
                panic!("restore must not listen without an existing pairing")
            })
            .unwrap();
            assert!(restored.is_none());
            assert_eq!(fs::read_to_string(file).ok().as_deref(), invalid);
        }
    }

    #[test]
    fn queued_result_and_changed_plan_are_synchronized_after_both_apps_restart() {
        let dir = tempfile::tempdir().unwrap();
        let secretary = dir.path().join("secretary.champ");
        let mut input: crate::secretary::SecretaryInput = serde_json::from_value(json!({
            "name": "LAN restart rehearsal",
            "signups": "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60\nRed Two\tRed Club\t2010\tЖ\t60\nBlue Two\tBlue Club\t2010\tЖ\t60"
        }))
        .unwrap();
        let preview = crate::secretary::preview(input.clone()).unwrap();
        assert_eq!(preview.divisions.len(), 2);
        for (index, division) in preview.divisions.iter().enumerate() {
            input.mat_by_division.insert(division.id.clone(), 2);
            input
                .category_codes
                .insert(division.id.clone(), format!("1020{}", index + 1));
        }
        crate::secretary::prepare(&secretary, input).unwrap();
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
        let original_plan = mat.assignment_metadata(2).unwrap();
        let [first, second] = original_plan.as_slice() else {
            panic!("two assigned categories")
        };
        let id = first.id;
        let first_key = crate::secretary_groups::key(&mat.load_division(id).unwrap().0);
        let second_key = crate::secretary_groups::key(&mat.load_division(second.id).unwrap().0);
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

        // The head changes the plan while the mat's result is still only on disk locally.
        let plan = serde_json::from_value(json!({
            "matByDivision": { (first_key.clone()): 2, (second_key.clone()): 2 },
            "categoryCodes": { (first_key.clone()): second.code, (second_key.clone()): first.code },
            "orderByDivision": { (first_key): 2, (second_key): 1 }
        }))
        .unwrap();
        crate::secretary::save_plan(&secretary, plan).unwrap();
        let host = Host::restore_with(secretary.clone(), Arc::default(), || Ok(listener))
            .unwrap()
            .expect("the previously enabled secretary restores itself");
        assert_eq!(host.info.code, code);
        let client = Client::restored(operator.clone()).unwrap();
        let refreshes = std::cell::Cell::new(0);
        let actions = Mutex::new(());
        assert_eq!(
            client
                .synchronize(&actions, || {
                    refreshes.set(refreshes.get() + 1);
                    Ok(())
                })
                .unwrap(),
            1
        );
        assert_eq!(refreshes.get(), 1);
        let local = Store::open(&operator).unwrap();
        let updated_plan = local.assignment_metadata(2).unwrap();
        assert_eq!(updated_plan[0].id, second.id);
        assert_eq!(updated_plan[0].code, first.code);
        assert_eq!(updated_plan[1].id, id);
        assert_eq!(updated_plan[1].code, second.code);
        assert_eq!(
            updated_plan,
            Store::open(&secretary)
                .unwrap()
                .assignment_metadata(2)
                .unwrap()
        );
        assert_eq!(local.load_outbox().unwrap().len(), 1);
        drop(local);

        assert_eq!(
            Client::restored(operator)
                .unwrap()
                .synchronize(&actions, || panic!("unchanged plan must not refresh"))
                .unwrap(),
            0
        );

        let saved = Store::open(&secretary).unwrap();
        let (_, bracket, _) = saved.load_division(id).unwrap();
        let bout = bracket.unwrap().bouts.remove(&bout).unwrap();
        assert_eq!(bout.winner, Some(Side::Red));
        assert_eq!(bout.attempts.len(), 1);
        assert_eq!(saved.load_outbox().unwrap().len(), 1);
    }

    #[test]
    fn mat_reset_retains_offline_result_and_allows_clean_join_to_next_tournament() {
        let (dir, head, host, client, division, bout) = swap_fixture();
        finish_fixture_bout(&client, division, bout);
        let settings = crate::settings::Settings {
            last_tournament: Some(client.path.clone()),
            last_mat: Some(client.mat),
            last_mat_practice: Some(false),
            ..Default::default()
        };
        let state = crate::commands::AppState::new(dir.path().into(), dir.path().into(), settings);
        assert_eq!(
            state.finish_mat(false).unwrap_err(),
            "lan.pendingBeforeJoin"
        );
        assert_eq!(state.current().last_tournament.as_ref(), Some(&client.path));
        let backup = state.finish_mat(true).unwrap().unwrap();
        let queue = Store::open_read_only(&client.path)
            .unwrap()
            .load_outbox()
            .unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(
            Store::open_read_only(&backup)
                .unwrap()
                .load_outbox()
                .unwrap(),
            queue
        );
        assert!(Client::restored(backup).is_none());
        assert!(crate::settings::load(dir.path()).last_tournament.is_none());
        assert!(Store::open_read_only(&head)
            .unwrap()
            .load_outbox()
            .unwrap()
            .is_empty());
        let path = dir.path().join("fresh.champ");
        let next = join(&host.info.address, &host.info.code, client.mat, path).unwrap();
        assert_eq!(next.send().unwrap(), 0);
        assert_eq!(
            Store::open_read_only(&client.path)
                .unwrap()
                .load_outbox()
                .unwrap(),
            queue
        );
    }

    #[test]
    fn joining_preserves_unacknowledged_results_in_the_current_mat_copy() {
        let (dir, head, _host, client, division, bout) = swap_fixture();
        assert!(ensure_join_preserves_results(&dir.path().join("new.champ"), None).is_ok());
        assert!(ensure_join_preserves_results(&client.path, Some(&client)).is_ok());

        finish_fixture_bout(&client, division, bout);
        assert_eq!(
            ensure_join_preserves_results(&client.path, Some(&client)).unwrap_err(),
            "lan.pendingBeforeJoin"
        );
        assert_eq!(
            ensure_join_preserves_results(&client.path, None).unwrap_err(),
            "lan.pendingBeforeJoin",
            "the persisted pairing protects the queue after a restart as well"
        );
        assert!(Store::open(&head)
            .unwrap()
            .load_outbox()
            .unwrap()
            .is_empty());
        assert_eq!(
            Store::open(&client.path)
                .unwrap()
                .load_outbox()
                .unwrap()
                .len(),
            1
        );

        assert_eq!(client.send().unwrap(), 1);
        assert!(ensure_join_preserves_results(&client.path, Some(&client)).is_ok());
        assert!(ensure_join_preserves_results(&client.path, None).is_ok());
        assert_eq!(Store::open(&head).unwrap().load_outbox().unwrap().len(), 1);
    }

    #[test]
    fn changing_address_keeps_the_mat_file_queue_and_journals() {
        let (dir, head, host, client, division, bout) = swap_fixture();
        let first_address = host.info.address.clone();
        let new_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let wrong_path = prepared(dir.path(), "another-event.champ", 2, json!({}));
        write_json(
            &host_file(&wrong_path),
            &HostPairing {
                code: host.info.code.clone(),
                mats: [(2, token().unwrap())].into(),
                ..HostPairing::default()
            },
        )
        .unwrap();
        let wrong = Host::serve(
            wrong_path,
            TcpListener::bind("127.0.0.1:0").unwrap(),
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap();
        drop(host);

        finish_fixture_bout(&client, division, bout);
        let journal = client
            .path
            .with_extension("champ.journals")
            .join("test.jnl");
        fs::create_dir_all(journal.parent().unwrap()).unwrap();
        fs::write(&journal, b"local journal").unwrap();
        let saved_db = fs::read(&client.path).unwrap();
        let previous_pairing = fs::read(mat_file(&client.path)).unwrap();
        let restored = Client::restored(client.path.clone()).unwrap();
        assert_eq!(
            restored.rebind::<()>(&wrong.info.address, || panic!(
                "must not commit a wrong host"
            )),
            Err("lan.rebindIdentity".into())
        );
        assert_eq!(fs::read(mat_file(&client.path)).unwrap(), previous_pairing);
        assert_eq!(restored.server().to_string(), first_address);

        let migrated = Host::restore_with(head.clone(), Arc::default(), || Ok(new_listener))
            .unwrap()
            .unwrap();
        assert_ne!(first_address, migrated.info.address);
        let cloned = restored.clone();
        restored.rebind(&migrated.info.address, || Ok(())).unwrap();
        assert_eq!(cloned.server().to_string(), migrated.info.address);
        assert_eq!(fs::read(&client.path).unwrap(), saved_db);
        assert_eq!(fs::read(&journal).unwrap(), b"local journal");

        let reopened = Client::restored(client.path.clone()).unwrap();
        assert_eq!(reopened.server().to_string(), migrated.info.address);
        assert_eq!(reopened.synchronize(&Mutex::new(()), || Ok(())).unwrap(), 1);
        assert_eq!(reopened.synchronize(&Mutex::new(()), || Ok(())).unwrap(), 0);
        assert_eq!(Store::open(&head).unwrap().load_outbox().unwrap().len(), 1);
    }

    #[test]
    fn old_mat_files_learn_the_identity_by_syncing_at_the_saved_address() {
        let (_dir, _head, host, client, _division, _bout) = swap_fixture();
        let mut legacy = Pairing::load(&client.path).unwrap();
        legacy.token.clear();
        write_json(&mat_file(&client.path), &legacy).unwrap();
        let restored = Client::restored(client.path.clone()).unwrap();
        assert_eq!(
            restored.rebind(&host.info.address, || Ok(())),
            Err("lan.rebindNotReady".into())
        );
        assert_eq!(restored.synchronize(&Mutex::new(()), || Ok(())).unwrap(), 0);
        assert!(!Pairing::load(&client.path).unwrap().token.is_empty());
        Client::restored(client.path.clone())
            .unwrap()
            .rebind(&host.info.address, || Ok(()))
            .unwrap();
    }

    fn swap_fixture() -> (
        tempfile::TempDir,
        PathBuf,
        Host,
        Client,
        DivisionId,
        BoutKey,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let head = prepared(dir.path(), "secretary.champ", 2, json!({}));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::serve(head.clone(), listener, "127.0.0.1".parse().unwrap()).unwrap();
        let client = join(
            &host.info.address,
            &host.info.code,
            2,
            dir.path().join("mat.champ"),
        )
        .unwrap();
        let store = Store::open(&head).unwrap();
        let division = store.list_divisions_on_mat(2).unwrap()[0];
        let (_, bracket, _) = store.load_division(division).unwrap();
        let bout = bracket.unwrap().pending_bouts()[0];
        (dir, head, host, client, division, bout)
    }

    fn test_result(
        id: &str,
        division: DivisionId,
        bout: BoutKey,
        payload: serde_json::Value,
        padding: usize,
    ) -> OutboxItem {
        OutboxItem {
            id: id.into(),
            at: UnixMillis(1),
            division,
            bout,
            attempt_seq: 1,
            journal: "training.jnl".into(),
            // Legal JSON whitespace permits exercising the real wire limit with a short fixture.
            payload_json: format!("{payload}{}", " ".repeat(padding)),
        }
    }

    #[test]
    fn stage_final_short_tul_pass_decides_the_bout_once_even_after_retry() {
        use champ_core::{
            JudgeTulScore, StageFormat, StageFrom, TulPassKind, TulScore, TulSelection,
            TulsPerMeeting,
        };
        let dir = tempfile::tempdir().unwrap();
        let head = prepared(
            dir.path(),
            "secretary.champ",
            2,
            json!({"discipline":"tul"}),
        );
        let mut store = Store::open(&head).unwrap();
        let id = store.list_divisions_on_mat(2).unwrap()[0];
        let (mut division, bracket, _) = store.load_division(id).unwrap();
        let mut local = bracket.unwrap();
        let key = local.pending_bouts()[0];
        division.stage_format = Some(
            champ_core::StageSchedule::new(vec![StageFormat::Tul {
                from: StageFrom::LastRounds,
                count: 1,
                tuls: TulsPerMeeting::Two,
            }])
            .unwrap(),
        );
        assert_eq!(division.tuls_at(&local, key), TulsPerMeeting::Two);
        store.save_division(&division, Some(&local), None).unwrap();
        let pass = TulPass {
            kind: TulPassKind::Regular,
            red_tul: None,
            blue_tul: None,
            selection: TulSelection::Manual,
            scores: (0..5)
                .map(|seat| JudgeTulScore {
                    seat,
                    red: TulScore::two_part(50, 25).unwrap(),
                    blue: TulScore::two_part(30, 25).unwrap(),
                })
                .collect(),
            red_seconds: None,
            blue_seconds: None,
        };
        let row = test_result(
            "short-final",
            id,
            key,
            json!({"kind":"short_tul_pass","seq":1,"pass":pass}),
            0,
        );
        local
            .record_short_tul_pass(key, 1, pass, TulsPerMeeting::One)
            .unwrap();
        assert_eq!(local.bout(key).unwrap().winner, Some(Side::Red));
        for expected in [1, 0] {
            assert_eq!(
                apply_results(&head, 2, vec![row.clone().into()]).unwrap(),
                expected
            );
            assert_eq!(store.load_division(id).unwrap().1.as_ref(), Some(&local));
            assert_eq!(store.load_outbox().unwrap().len(), 1);
        }
        let preview = crate::secretary::load_live_brackets(&head).unwrap().preview;
        let data = serde_json::to_value(preview).unwrap();
        assert_eq!(
            data["divisions"][0]["liveTiming"]["completedAt"],
            json!([1])
        );
    }

    #[test]
    fn restored_head_recovers_acknowledged_cancel_and_replay_exactly_once() {
        let (dir, head, host, client, id, bout) = swap_fixture();
        let mut local = Store::open(&client.path).unwrap();
        let (division, bracket, _) = local.load_division(id).unwrap();
        let mut bracket = bracket.unwrap();
        let method = WinMethod::OpponentNoShow;
        let first = test_result(
            "first",
            id,
            bout,
            json!({"kind":"decided","side":Side::Red,"method":method}),
            0,
        );
        bracket.decide(bout, Side::Red, method).unwrap();
        local
            .save_bout_result(&division, &bracket, &[first])
            .unwrap();
        assert_eq!(client.send().unwrap(), 1);
        let backup = dir.path().join("backup.champ");
        crate::commands::copy_tournament(&head, &backup).unwrap();

        let cancel = test_result(
            "cancel-first",
            id,
            bout,
            json!({"kind":"cancelled","cancels":["first"]}),
            0,
        );
        let second = test_result(
            "second",
            id,
            bout,
            json!({"kind":"decided","side":Side::Blue,"method":method}),
            0,
        );
        bracket.undo_last_attempt(bout).unwrap();
        bracket.decide(bout, Side::Blue, method).unwrap();
        local
            .save_bout_result(&division, &bracket, &[cancel, second])
            .unwrap();
        assert_eq!(client.send().unwrap(), 2);
        drop(local);
        let mat_path = client.path.clone();
        drop(client);
        drop(host);

        fs::copy(&backup, &head).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::restore_with(head.clone(), Arc::default(), || Ok(listener))
            .unwrap()
            .unwrap();
        let client = Client::restored(mat_path.clone()).unwrap();
        client.rebind(&host.info.address, || Ok(())).unwrap();
        let actions = Mutex::new(());
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 2);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 0);
        assert_eq!(
            Client::restored(mat_path)
                .unwrap()
                .synchronize(&actions, || Ok(()))
                .unwrap(),
            0
        );
        let saved = Store::open_read_only(&head).unwrap();
        assert_eq!(
            saved
                .load_outbox()
                .unwrap()
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["first", "cancel-first", "second"]
        );
        assert_eq!(
            saved.load_division(id).unwrap().1.unwrap().bouts[&bout].winner,
            Some(Side::Blue)
        );
    }

    #[test]
    fn immediate_send_restores_missing_receipts_before_sending_new_result() {
        let (dir, head, host, client, id, bout) = swap_fixture();
        let backup = dir.path().join("before-any-results.champ");
        crate::commands::copy_tournament(&head, &backup).unwrap();
        let mut local = Store::open(&client.path).unwrap();
        let (division, bracket, _) = local.load_division(id).unwrap();
        let mut bracket = bracket.unwrap();
        let method = WinMethod::OpponentNoShow;
        bracket.decide(bout, Side::Red, method).unwrap();
        let first = test_result(
            "first",
            id,
            bout,
            json!({"kind":"decided","side":Side::Red,"method":method}),
            0,
        );
        local
            .save_bout_result(&division, &bracket, &[first])
            .unwrap();
        assert_eq!(client.send().unwrap(), 1);
        bracket.undo_last_attempt(bout).unwrap();
        bracket.decide(bout, Side::Blue, method).unwrap();
        let cancel = test_result(
            "cancel-first",
            id,
            bout,
            json!({"kind":"cancelled","cancels":["first"]}),
            0,
        );
        let second = test_result(
            "second",
            id,
            bout,
            json!({"kind":"decided","side":Side::Blue,"method":method}),
            0,
        );
        local
            .save_bout_result(&division, &bracket, &[cancel, second])
            .unwrap();
        drop(local);
        drop(host);
        fs::copy(&backup, &head).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::restore_with(head.clone(), Arc::default(), || Ok(listener))
            .unwrap()
            .unwrap();
        client.rebind(&host.info.address, || Ok(())).unwrap();
        assert_eq!(client.send().unwrap(), 3);
        assert_eq!(client.synchronize(&Mutex::new(()), || Ok(())).unwrap(), 0);
        let saved = Store::open_read_only(&head).unwrap();
        assert_eq!(
            saved
                .load_outbox()
                .unwrap()
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["first", "cancel-first", "second"]
        );
        assert_eq!(
            saved.load_division(id).unwrap().1.unwrap().bouts[&bout].winner,
            Some(Side::Blue)
        );
    }

    #[test]
    fn matching_receipt_allows_normal_sync_when_head_has_additional_history() {
        let (_dir, head, _host, client, id, bout) = swap_fixture();
        let mut local = Store::open(&client.path).unwrap();
        let (division, bracket, _) = local.load_division(id).unwrap();
        let mut bracket = bracket.unwrap();
        let method = WinMethod::OpponentNoShow;
        let first = test_result(
            "first",
            id,
            bout,
            json!({"kind":"decided","side":Side::Red,"method":method}),
            0,
        );
        bracket.decide(bout, Side::Red, method).unwrap();
        local
            .save_bout_result(&division, &bracket, &[first])
            .unwrap();
        assert_eq!(client.send().unwrap(), 1);

        // The mat has an acknowledged row but lacks unrelated historical rows in this
        // category, as can happen in a copy after an assignment transfer.
        let mut saved = Store::open(&head).unwrap();
        let extra = test_result(
            "head-history",
            id,
            bout,
            json!({"kind":"cancelled","cancels":["first"]}),
            0,
        );
        bracket.undo_last_attempt(bout).unwrap();
        saved
            .save_bout_result(&division, &bracket, &[extra])
            .unwrap();
        assert_eq!(
            Client::restored(client.path.clone())
                .unwrap()
                .synchronize(&Mutex::new(()), || Ok(()))
                .unwrap(),
            0
        );
        assert_eq!(saved.load_outbox().unwrap().len(), 2);
        assert_eq!(local.load_outbox().unwrap().len(), 1);
    }

    #[test]
    fn long_offline_queue_is_batched_in_order_and_receipts_survive_restart() {
        let (_dir, head, _host, client, id, bout) = swap_fixture();
        let mut local = Store::open(&client.path).unwrap();
        let (division, bracket, _) = local.load_division(id).unwrap();
        let mut bracket = bracket.unwrap();
        let method = WinMethod::OpponentNoShow;
        bracket.decide(bout, Side::Blue, method).unwrap();
        let rows = [
            test_result(
                "first",
                id,
                bout,
                json!({"kind":"decided","side":Side::Red,"method":method}),
                MAX_REQUEST / 3,
            ),
            test_result(
                "cancel-first",
                id,
                bout,
                json!({"kind":"cancelled","cancels":["first"]}),
                MAX_REQUEST / 3,
            ),
            test_result(
                "second",
                id,
                bout,
                json!({"kind":"decided","side":Side::Blue,"method":method}),
                MAX_REQUEST / 3,
            ),
        ];
        local.save_bout_result(&division, &bracket, &rows).unwrap();

        assert_eq!(client.send().unwrap(), 3);
        let saved = Store::open(&head).unwrap();
        assert_eq!(
            saved
                .load_outbox()
                .unwrap()
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            ["first", "cancel-first", "second"],
        );
        let (_, bracket, _) = saved.load_division(id).unwrap();
        assert_eq!(bracket.unwrap().bouts[&bout].winner, Some(Side::Blue));
        let mut restored = Client::restored(client.path.clone()).unwrap();
        assert_eq!(restored.sent.lock().unwrap().len(), 3);
        let unavailable = TcpListener::bind("127.0.0.1:0").unwrap();
        restored.server = Arc::new(Mutex::new(unavailable.local_addr().unwrap()));
        drop(unavailable);
        assert_eq!(restored.send().unwrap(), 0);
        assert_eq!(saved.load_outbox().unwrap().len(), 3);
    }

    #[test]
    fn an_oversized_result_stops_only_its_own_division() {
        let dir = tempfile::tempdir().unwrap();
        let head = prepared(
            dir.path(),
            "head.champ",
            1,
            json!({
                "signups": "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60\nRed Two\tRed Club\t2013\tМ\t45\nBlue Two\tBlue Club\t2013\tМ\t45",
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::serve(head.clone(), listener, "127.0.0.1".parse().unwrap()).unwrap();
        let client = join(
            &host.info.address,
            &host.info.code,
            1,
            dir.path().join("mat.champ"),
        )
        .unwrap();
        let mut local = Store::open(&client.path).unwrap();
        let mut ids = local.list_divisions_on_mat(1).unwrap();
        ids.sort_unstable();
        assert_eq!(ids.len(), 2);
        let [first, second] = ids.try_into().unwrap();
        for (id, prefix, padding) in [(first, "blocked", MAX_REQUEST), (second, "independent", 0)] {
            let (division, bracket, _) = local.load_division(id).unwrap();
            let mut bracket = bracket.unwrap();
            let bout = bracket.pending_bouts()[0];
            let method = WinMethod::OpponentNoShow;
            bracket.decide(bout, Side::Red, method).unwrap();
            let mut rows = vec![test_result(
                prefix,
                id,
                bout,
                json!({"kind":"decided","side":Side::Red,"method":method}),
                padding,
            )];
            if id == first {
                rows.push(test_result(
                    "blocked-cancel",
                    id,
                    bout,
                    json!({"kind":"cancelled","cancels":[prefix]}),
                    0,
                ));
            }
            local.save_bout_result(&division, &bracket, &rows).unwrap();
        }
        let saved = Store::open(&head).unwrap();
        for _ in 0..2 {
            assert!(client.send().unwrap_err().contains("too large"));
            let rows = saved.load_outbox().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, "independent");
        }
        assert_eq!(local.load_outbox().unwrap().len(), 3);
    }

    #[test]
    fn only_a_duplicate_resume_from_the_same_mat_is_folded_into_its_first_failure() {
        let now = std::time::Instant::now();
        let mut failures = PairingFailures::default();
        failures.record(now, None, "111111");
        for _ in 0..=MAX_CODE_FAILURES {
            failures.record(now, Some(2), "111111");
        }
        assert_eq!(failures.count, 2);
        assert!(failures.blocked_until.is_none());
        failures.record(now, Some(3), "111111");
        failures.record(now, Some(3), "222222");
        assert_eq!(failures.count, 4);
        failures.record(now, None, "111111");
        assert_eq!(failures.count, MAX_CODE_FAILURES);
        assert_eq!(failures.blocked_until, Some(now + CODE_LOCKOUT));
    }

    #[test]
    fn stale_pairing_stops_retrying_before_manual_join_is_locked_out() {
        let (dir, _head, original, client, id, bout) = swap_fixture();
        finish_fixture_bout(&client, id, bout);
        let other_head = prepared(dir.path(), "other.champ", 2, json!({}));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let other = Host::serve(other_head, listener, address.ip()).unwrap();
        let new_code = if client.code == "123456" {
            "654321"
        } else {
            "123456"
        };
        pairing_lock(&other.pairing).code = new_code.into();
        *client.server.lock().unwrap() = address;
        let observer = client.clone();
        let actions = Mutex::new(());
        for _ in 0..=MAX_CODE_FAILURES {
            assert_eq!(
                client.synchronize(&actions, || Ok(())).unwrap_err(),
                PAIRING_EXPIRED
            );
            assert_eq!(observer.send().unwrap_err(), PAIRING_EXPIRED);
        }
        // A pre-upgrade client retries even after an explicit refusal. The
        // wire response stays identical, but it does not spend a second guess.
        assert_eq!(
            request(
                address,
                &Request::Resume {
                    code: client.code.clone(),
                    mat: client.mat,
                }
            )
            .unwrap_err(),
            INVALID_CODE
        );
        {
            let guard = pairing_lock(&other.pairing);
            let failures = &guard.failed_by_ip[&address.ip()];
            assert_eq!(failures.count, 1);
            assert!(failures.blocked_until.is_none());
        }
        assert_eq!(
            ensure_join_preserves_results(&client.path, Some(&client)).unwrap_err(),
            "lan.pendingBeforeJoin"
        );
        // A different local copy on the same laptop can now pair manually.
        let fresh = join(
            &other.info.address,
            new_code,
            2,
            dir.path().join("fresh.champ"),
        )
        .unwrap();
        assert!(pairing_lock(&other.pairing).failed_by_ip.is_empty());
        assert_eq!(fresh.synchronize(&actions, || Ok(())).unwrap(), 0);
        assert_eq!(
            client.rebind(&other.info.address, || Ok(())).unwrap_err(),
            "lan.rebindIdentity"
        );
        assert_eq!(observer.send().unwrap_err(), PAIRING_EXPIRED);
        client.rebind(&original.info.address, || Ok(())).unwrap();
        assert_eq!(observer.synchronize(&actions, || Ok(())).unwrap(), 1);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 0);
    }

    #[test]
    fn temporary_lockout_neither_allows_manual_join_nor_expires_a_valid_pairing() {
        let (dir, _head, host, client, _id, _bout) = swap_fixture();
        let ip = client.server().ip();
        let path = dir.path().join("manual.champ");
        *client.token.lock().unwrap() = "obsolete".to_owned();
        pairing_lock(&host.pairing).failed_by_ip.insert(
            ip,
            PairingFailures {
                count: MAX_CODE_FAILURES,
                blocked_until: Some(std::time::Instant::now() + CODE_LOCKOUT),
                ..Default::default()
            },
        );
        let blocked = "Too many invalid pairing attempts; wait 30 seconds";
        assert_eq!(
            client.synchronize(&Mutex::new(()), || Ok(())).unwrap_err(),
            blocked
        );
        assert_eq!(
            join(&host.info.address, &host.info.code, 2, path.clone())
                .err()
                .unwrap(),
            blocked
        );
        assert!(!path.exists());
        pairing_lock(&host.pairing)
            .failed_by_ip
            .get_mut(&ip)
            .unwrap()
            .blocked_until = Some(std::time::Instant::now());
        assert_eq!(client.synchronize(&Mutex::new(()), || Ok(())).unwrap(), 0);
        assert!(pairing_lock(&host.pairing).failed_by_ip.is_empty());
    }

    #[test]
    fn stopping_sender_requires_no_network_and_keeps_the_outbox_recoverable() {
        let (_dir, _head, _host, client, id, bout) = swap_fixture();
        let actions = Mutex::new(());
        client.synchronize(&actions, || Ok(())).unwrap();
        assert!(client.monitor_supported());
        let observer = client.clone();
        finish_fixture_bout(&client, id, bout);
        let _action = actions.lock().unwrap();
        // Neither the sender waiting on TCP nor the receipt cache can block exit.
        let _in_flight = observer.sync_gate.lock().unwrap();
        let _sent = observer.sent.lock().unwrap();
        assert_eq!(
            client
                .with_stopped_sender(|| {
                    assert!(!observer.monitor_supported());
                    ensure_join_preserves_results(&client.path, Some(&client))
                })
                .unwrap_err(),
            "lan.pendingBeforeJoin"
        );
        assert!(observer.monitor_supported());
        assert!(client
            .with_stopped_sender(|| Err::<(), _>("backup failed".into()))
            .is_err());
        assert!(observer.monitor_supported());
        client.with_stopped_sender(|| Ok(())).unwrap();
        drop(_sent);
        drop(_in_flight);
        drop(_action);
        assert!(!observer.monitor_supported());
        assert!(observer.send().is_err());
        assert!(observer.synchronize(&actions, || Ok(())).is_err());
        assert!(observer.resume().is_err());
        let recovered = Client::restored(client.path.clone()).unwrap();
        assert_eq!(recovered.synchronize(&actions, || Ok(())).unwrap(), 1);
        assert_eq!(recovered.synchronize(&actions, || Ok(())).unwrap(), 0);
    }

    #[test]
    fn an_interrupted_send_does_not_start_a_second_network_attempt_to_refresh() {
        let (_dir, _head, _host, mut client, id, bout) = swap_fixture();
        finish_fixture_bout(&client, id, bout);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let original = client.server();
        client.server = Arc::new(Mutex::new(listener.local_addr().unwrap()));
        let receiver = listener.try_clone().unwrap();
        let server = thread::spawn(move || drop(receiver.accept().unwrap()));
        assert!(client.synchronize(&Mutex::new(()), || Ok(())).is_err());
        server.join().unwrap();
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(
            Store::open(&client.path)
                .unwrap()
                .load_outbox()
                .unwrap()
                .len(),
            1
        );
        *client.server.lock().unwrap() = original;
        assert_eq!(client.synchronize(&Mutex::new(()), || Ok(())).unwrap(), 1);
        assert_eq!(client.synchronize(&Mutex::new(()), || Ok(())).unwrap(), 0);
    }

    fn swap_fixture_colors(path: &Path, id: DivisionId, bout: BoutKey) {
        let store = Store::open(path).unwrap();
        let (division, bracket, _) = store.load_division(id).unwrap();
        let number = bracket.unwrap().bouts[&bout].number;
        let group = crate::secretary_groups::key(&division);
        drop(store);
        crate::secretary::edit_bracket(
            path,
            crate::secretary::BracketEdit::SwapColors { group, number },
            true,
        )
        .unwrap();
    }

    pub(super) fn assign_sql(path: &Path, id: DivisionId, mat: Option<u16>) -> Result<(), String> {
        let c = rusqlite::Connection::open(path).map_err(message)?;
        if let Some(mat) = mat {
            c.execute(
                "INSERT OR IGNORE INTO mat(id,name,seq) VALUES(?1,'Test',?1)",
                [mat],
            )
            .map_err(message)?;
        }
        c.execute("UPDATE division SET mat_id=?1 WHERE id=?2", (mat, id.0))
            .map_err(message)?;
        Ok(())
    }

    #[test]
    fn join_only_sends_its_mat_then_receives_a_new_roster_on_transfer() {
        let dir = tempfile::tempdir().unwrap();
        let head = prepared(
            dir.path(),
            "secretary.champ",
            2,
            json!({
                "signups": "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60\nRed Two\tRed Club\t2010\tЖ\t60\nBlue Two\tBlue Club\t2010\tЖ\t60"
            }),
        );
        let store = Store::open(&head).unwrap();
        let own = store.list_divisions_on_mat(2).unwrap()[0];
        let other = store
            .list_divisions()
            .unwrap()
            .into_iter()
            .find(|&id| id != own)
            .unwrap();
        assign_sql(&head, other, Some(1)).unwrap();
        let host = Host::serve(
            head.clone(),
            TcpListener::bind("127.0.0.1:0").unwrap(),
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap();
        let client = join(
            &host.info.address,
            &host.info.code,
            2,
            dir.path().join("mat.champ"),
        )
        .unwrap();
        let local = Store::open(&client.path).unwrap();
        let snapshot = local.load_results_snapshot().unwrap();
        assert_eq!(local.list_divisions().unwrap(), vec![own]);
        assert_eq!(snapshot.entries.len(), 2);
        assert_eq!(store.load_entries().unwrap().len(), 4);
        assert_eq!(store.list_divisions().unwrap().len(), 2);
        let db = rusqlite::Connection::open(&client.path).unwrap();
        let violations: i64 = db
            .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(violations, 0);
        drop(db);

        assign_sql(&head, other, Some(2)).unwrap();
        let actions = Mutex::new(());
        client.synchronize(&actions, || Ok(())).unwrap();
        assert_eq!(local.list_divisions_on_mat(2).unwrap().len(), 2);
        assert_eq!(local.load_entries().unwrap().len(), 4);
        let bout = local
            .load_division(other)
            .unwrap()
            .1
            .unwrap()
            .pending_bouts()[0];
        finish_fixture_bout(&client, other, bout);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 1);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 0);
        assert_eq!(store.load_outbox().unwrap().len(), 1);
        let second = dir.path().join("other.champ");
        fs::write(
            &second,
            snapshot_bytes(&head, 1, StageSupport::CURRENT).unwrap(),
        )
        .unwrap();
        let empty = Store::open(&second).unwrap();
        assert!(empty.load_outbox().unwrap().is_empty());
        assert!(empty.load_entries().unwrap().is_empty());
        assert!(empty.list_divisions().unwrap().is_empty());
    }

    #[test]
    fn older_mat_can_poll_assignments_without_receiving_plan_metadata() {
        let (_dir, _head, _host, client, id, _bout) = swap_fixture();
        let token = client.token.lock().unwrap().clone();
        let legacy = json!({"kind":"assignment_refresh", "token":token, "mat":2, "known":[id.0]});
        let mut stream = TcpStream::connect_timeout(&client.server(), TIMEOUT).unwrap();
        configure(&stream).unwrap();
        stream.write_all(MAGIC).unwrap();
        write_packet(&mut stream, &serde_json::to_vec(&legacy).unwrap()).unwrap();
        let mut ok = [0];
        stream.read_exact(&mut ok).unwrap();
        assert_eq!(ok, [1]);
        let payload: serde_json::Value =
            serde_json::from_slice(&read_packet(&mut stream, MAX_PACKET).unwrap()).unwrap();
        assert_eq!(payload["current"], json!([id.0]));
        assert_eq!(payload["assigned"], json!([]));
        assert!(payload.get("metadata").is_none());
        assert!(payload.get("stale_codes").is_none());
        assert!(payload.get("report_officials").is_none());
    }

    #[test]
    fn renamed_division_name_propagates_to_paired_mat() {
        let dir = tempfile::tempdir().unwrap();
        let head = prepared(dir.path(), "secretary.champ", 2, json!({}));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::serve(head.clone(), listener, "127.0.0.1".parse().unwrap()).unwrap();
        let client = join(
            &host.info.address,
            &host.info.code,
            2,
            dir.path().join("mat.champ"),
        )
        .unwrap();
        let renamed = "Туль, Девушки, 10-11 лет, 9-10 гуп";
        let db = rusqlite::Connection::open(&head).unwrap();
        db.execute("UPDATE division SET name = ?1 WHERE mat_id = 2", [renamed])
            .unwrap();
        drop(db);
        let actions = Mutex::new(());
        client.synchronize(&actions, || Ok(())).unwrap();
        let local_db = rusqlite::Connection::open(&client.path).unwrap();
        let name: String = local_db
            .query_row("SELECT name FROM division WHERE mat_id = 2", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(name, renamed);
    }

    #[test]
    fn tournament_banner_follows_join_change_reconnect_and_clear() {
        use crate::tournament_banner::{changed, save};
        let dir = tempfile::tempdir().unwrap();
        let head = prepared(dir.path(), "secretary.champ", 2, json!({}));
        let read = |path: &Path, revision: Option<&str>| {
            let db = rusqlite::Connection::open(path).unwrap();
            changed(&db, revision).unwrap()
        };
        let empty = read(&head, None).unwrap();
        assert!(empty.data_url.is_none());
        assert_eq!(empty.date.unwrap().len(), 10);
        let image = "data:image/png;base64,iVBORw0KGgo=";
        save(&head, Some(image), Some("22.11.2026")).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::serve(head.clone(), listener, "127.0.0.1".parse().unwrap()).unwrap();
        let client = join(
            &host.info.address,
            &host.info.code,
            2,
            dir.path().join("mat.champ"),
        )
        .unwrap();
        let first = read(&client.path, None).unwrap();
        assert_eq!(first.data_url.as_deref(), Some(image));
        assert_eq!(first.date.as_deref(), Some("22.11.2026"));
        assert!(read(&head, Some(&first.revision)).is_none());
        assert!(save(&head, Some("data:image/svg+xml;base64,YQ=="), None).is_err());
        assert!(read(&head, Some(&first.revision)).is_none());
        let next = "data:image/jpeg;base64,/9j/2Q==";
        save(&head, Some(next), Some("23.11.2026")).unwrap();
        let actions = Mutex::new(());
        client.token.lock().unwrap().clear();
        client.synchronize(&actions, || Ok(())).unwrap();
        let updated = read(&client.path, Some(&first.revision)).unwrap();
        assert_eq!(updated.data_url.as_deref(), Some(next));
        assert_eq!(updated.date.as_deref(), Some("23.11.2026"));
        save(&head, None, None).unwrap();
        client.synchronize(&actions, || Ok(())).unwrap();
        assert!(read(&client.path, Some(&updated.revision))
            .unwrap()
            .data_url
            .is_none());
        assert_eq!(read(&head, None), read(&client.path, None));
    }

    #[test]
    fn a_paired_mat_receives_report_officials_without_rejoining() {
        let (_dir, head, _host, client, _, _) = swap_fixture();
        let mut head = Store::open(&head).unwrap();
        let mat = Store::open(&client.path).unwrap();
        assert!(!mat.load_report_officials().unwrap().is_complete());
        let actions = Mutex::new(());
        for secretary in ["Chief Secretary", "Updated Chief Secretary"] {
            let officials = champ_store::ReportOfficials {
                chief_judge: "Chief Judge".into(),
                chief_secretary: secretary.into(),
            };
            head.save_report_officials(&officials).unwrap();
            assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 0);
            assert_eq!(mat.load_report_officials().unwrap(), officials);
        }
    }

    #[test]
    fn incoming_assignment_reclaims_a_host_confirmed_stale_cached_code() {
        let dir = tempfile::tempdir().unwrap();
        let head = prepared(
            dir.path(),
            "secretary.champ",
            2,
            json!({
                "signups": "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60\nRed Two\tRed Club\t2010\tЖ\t60\nBlue Two\tBlue Club\t2010\tЖ\t60"
            }),
        );
        let store = Store::open(&head).unwrap();
        let old = store.list_divisions_on_mat(2).unwrap()[0];
        let incoming = store
            .list_divisions()
            .unwrap()
            .into_iter()
            .find(|id| *id != old)
            .unwrap();
        let set_code = |id: DivisionId, code: &str| {
            rusqlite::Connection::open(&head)
                .unwrap()
                .execute("UPDATE division SET code = ?1 WHERE id = ?2", (code, id.0))
                .unwrap();
        };
        set_code(old, "10201");
        let host = Host::serve(
            head.clone(),
            TcpListener::bind("127.0.0.1:0").unwrap(),
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap();
        let client = join(
            &host.info.address,
            &host.info.code,
            2,
            dir.path().join("mat.champ"),
        )
        .unwrap();
        let local = Store::open(&client.path).unwrap();
        let actions = Mutex::new(());
        let bout = local.load_division(old).unwrap().1.unwrap().pending_bouts()[0];
        finish_fixture_bout(&client, old, bout);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 1);
        assert_eq!(
            change_assignment(&head, old, Some(1), || assign_sql(&head, old, Some(1))).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        client.synchronize(&actions, || Ok(())).unwrap();
        change_assignment(&head, old, Some(1), || assign_sql(&head, old, Some(1))).unwrap();
        let history = local.load_division(old).unwrap().1;
        let outbox = local.load_outbox().unwrap();
        assert_eq!(
            local.division_code(old).unwrap(),
            Some(Some("10201".into()))
        );

        set_code(old, "10102");
        set_code(incoming, "10201");
        assign_sql(&head, incoming, Some(2)).unwrap();
        // An owned code is never silently cleared, even when the host changed it.
        assign_sql(&client.path, old, Some(2)).unwrap();
        assert!(client.synchronize(&actions, || Ok(())).is_err());
        assert_eq!(local.list_divisions_on_mat(2).unwrap(), vec![old]);
        assert_eq!(
            local.division_code(old).unwrap(),
            Some(Some("10201".into()))
        );

        assign_sql(&client.path, old, None).unwrap();
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 0);
        assert_eq!(local.list_divisions_on_mat(2).unwrap(), vec![incoming]);
        assert_eq!(
            local.division_code(incoming).unwrap(),
            Some(Some("10201".into()))
        );
        assert_eq!(local.division_code(old).unwrap(), Some(None));
        assert_eq!(local.load_division(old).unwrap().1, history);
        assert_eq!(local.load_outbox().unwrap(), outbox);
        assert_eq!(
            store.division_code(old).unwrap(),
            Some(Some("10102".into()))
        );
        assert_eq!(store.load_outbox().unwrap().len(), 1);
    }

    #[test]
    fn connected_mat_refreshes_codes_and_order_without_rewriting_active_bout_or_history() {
        let dir = tempfile::tempdir().unwrap();
        let head = dir.path().join("secretary.champ");
        let mut input: crate::secretary::SecretaryInput = serde_json::from_value(json!({
            "name": "Renumbering rehearsal",
            "signups": "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60\nRed Two\tRed Club\t2010\tЖ\t60\nBlue Two\tBlue Club\t2010\tЖ\t60"
        })).unwrap();
        let preview = crate::secretary::preview(input.clone()).unwrap();
        assert_eq!(preview.divisions.len(), 2);
        for (index, division) in preview.divisions.iter().enumerate() {
            input.mat_by_division.insert(division.id.clone(), 2);
            input
                .category_codes
                .insert(division.id.clone(), format!("1020{}", index + 1));
        }
        crate::secretary::prepare(&head, input).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::serve(head.clone(), listener, "127.0.0.1".parse().unwrap()).unwrap();
        let client = join(
            &host.info.address,
            &host.info.code,
            2,
            dir.path().join("mat.champ"),
        )
        .unwrap();
        let mut local = Store::open(&client.path).unwrap();
        let original = local.assignment_metadata(2).unwrap();
        let [first, second] = original.as_slice() else {
            panic!("two connected categories")
        };
        let (_, bracket, _) = local.load_division(first.id).unwrap();
        let bout = bracket.unwrap().pending_bouts()[0];
        local
            .save_mat_state(Some(&champ_store::MatState {
                division: first.id,
                bout,
                journal_path: "training.jnl".into(),
                on_board: true,
            }))
            .unwrap();
        let category_key = |id| crate::secretary_groups::key(&local.load_division(id).unwrap().0);
        let first_key = category_key(first.id);
        let second_key = category_key(second.id);
        let plan = serde_json::from_value(json!({
            "matByDivision": { (first_key.clone()): 2, (second_key.clone()): 2 },
            "categoryCodes": { (first_key.clone()): second.code, (second_key.clone()): first.code },
            "orderByDivision": { (first_key): 2, (second_key): 1 }
        }))
        .unwrap();
        crate::secretary::save_plan(&head, plan).unwrap();
        let actions = Mutex::new(());
        assert_eq!(
            client
                .synchronize(&actions, || panic!("active bout must not refresh"))
                .unwrap_err(),
            BRACKET_WAITING
        );
        assert_eq!(local.assignment_metadata(2).unwrap(), original);
        assert!(local.load_mat_state().unwrap().unwrap().on_board);
        local.save_mat_state(None).unwrap();
        finish_fixture_bout(&client, first.id, bout);
        let (_, previous_result, _) = local.load_division(first.id).unwrap();

        // A manual view refresh failure must be retried even after the SQL update was saved.
        assert_eq!(
            client
                .synchronize(&actions, || Err("view unavailable".into()))
                .unwrap_err(),
            "view unavailable"
        );
        let updated = local.assignment_metadata(2).unwrap();
        assert_eq!(
            updated,
            Store::open(&head).unwrap().assignment_metadata(2).unwrap()
        );
        assert_eq!(updated[0].id, second.id);
        assert_eq!(updated[0].code, first.code);
        assert_eq!(local.load_division(first.id).unwrap().1, previous_result);
        assert_eq!(Store::open(&head).unwrap().load_outbox().unwrap().len(), 1);
        let refreshed = std::cell::Cell::new(false);
        assert_eq!(
            client
                .synchronize(&actions, || {
                    refreshed.set(true);
                    Ok(())
                })
                .unwrap(),
            0
        );
        assert!(refreshed.get());
        assert_eq!(
            client
                .synchronize(&actions, || panic!("unchanged plan must not refresh"))
                .unwrap(),
            0
        );
        // A peer token may be replaced even while the local outbox is empty.
        let expired_token = client.token.lock().unwrap().clone();
        let replacement = Client::restored(client.path.clone()).unwrap();
        replacement.resume().unwrap();
        assert_ne!(
            *client.token.lock().unwrap(),
            *replacement.token.lock().unwrap()
        );
        assert_eq!(
            client
                .synchronize(&actions, || panic!("unchanged plan must not refresh"))
                .unwrap(),
            0
        );
        assert_ne!(*client.token.lock().unwrap(), expired_token);
    }

    #[test]
    fn assignment_release_waits_for_idle_then_moves_to_another_actual_client() {
        let (dir, head, host, client, id, bout) = swap_fixture();
        let current = Store::open(&client.path)
            .unwrap()
            .load_division(id)
            .unwrap()
            .0;
        for (index, entrant) in current.entrants.iter().take(2).enumerate() {
            let champ_core::Participant::Athlete(participant) = entrant.participant else {
                panic!("expected individual draw")
            };
            let mark = champ_store::attendance::Mark {
                division: id.0,
                entry: entrant.id.0,
                participant: participant.0,
                team: false,
                revision: 10 + index as u64,
                changed_ms: 1000,
                status: Some(champ_store::attendance::AttendanceStatus::Called),
            };
            assert!(
                champ_store::attendance::update(&client.path, Some(2), mark, 0)
                    .unwrap()
                    .is_some()
            );
        }
        // The destination joined a full snapshot earlier, with a different assignment.
        let second_path = dir.path().join("second.champ");
        crate::commands::copy_tournament(&head, &second_path).unwrap();
        write_json(
            &mat_file(&second_path),
            &Pairing {
                address: host.info.address.clone(),
                code: host.info.code.clone(),
                mat: 3,
                token: String::new(),
            },
        )
        .unwrap();
        // Pair an empty destination only after temporarily assigning its category for Join.
        assign_sql(&head, id, Some(3)).unwrap();
        let second = join(
            &host.info.address,
            &host.info.code,
            3,
            dir.path().join("destination.champ"),
        )
        .unwrap();
        assign_sql(&head, id, Some(2)).unwrap();
        assign_sql(&second.path, id, None).unwrap();
        let actions = Mutex::new(());
        let mut local = Store::open(&client.path).unwrap();
        local
            .save_mat_state(Some(&champ_store::MatState {
                division: id,
                bout,
                journal_path: "training.jnl".into(),
                on_board: true,
            }))
            .unwrap();
        assert_eq!(
            change_assignment(&head, id, Some(3), || assign_sql(&head, id, Some(3))).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        assert!(client.synchronize(&actions, || Ok(())).is_err());
        assert!(Store::open(&head)
            .unwrap()
            .list_divisions_on_mat(2)
            .unwrap()
            .contains(&id));
        local.save_mat_state(None).unwrap();
        finish_fixture_bout(&client, id, bout);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 1);
        assert!(!local.list_divisions_on_mat(2).unwrap().contains(&id));
        change_assignment(&head, id, Some(3), || assign_sql(&head, id, Some(3))).unwrap();
        // Older joined copies contain host history but have no persisted receipt table.
        let canonical = Store::open(&head).unwrap();
        let (historical_division, historical_bracket, _) = canonical.load_division(id).unwrap();
        Store::open(&second.path)
            .unwrap()
            .save_bout_result(
                &historical_division,
                &historical_bracket.unwrap(),
                &canonical.load_outbox().unwrap(),
            )
            .unwrap();
        // A subsequent secretary registration/correction did not exist in the initial copy.
        let mut head_store = Store::open(&head).unwrap();
        let mut entries = head_store.load_entries().unwrap();
        let mut added = entries[0].clone();
        added.id = champ_core::EntryId(999);
        added.full_name = "Newly registered athlete".into();
        added.document = Some(champ_core::AthleteDocument::Numbered(
            "private-number".into(),
        ));
        entries.push(added.clone());
        head_store.save_entries(&entries).unwrap();
        let (mut division, bracket, scored) = head_store.load_division(id).unwrap();
        division.entrants[0].participant = champ_core::Participant::Athlete(added.id);
        head_store
            .save_division(&division, bracket.as_ref(), scored.as_ref())
            .unwrap();
        second.synchronize(&actions, || Ok(())).unwrap();
        let destination = Store::open(&second.path).unwrap();
        let incoming = destination
            .load_entries()
            .unwrap()
            .into_iter()
            .find(|entry| entry.id == added.id)
            .unwrap();
        assert_eq!(incoming.full_name, added.full_name);
        assert!(incoming.document.is_none());
        assert!(destination.list_divisions_on_mat(3).unwrap().contains(&id));
        let transferred = champ_store::attendance::load(&second.path, Some(3)).unwrap();
        assert_eq!(
            transferred.len(),
            1,
            "a replacement must not inherit the previous entrant's mark"
        );
        assert_eq!(transferred[0].entry, current.entrants[1].id.0);
        assert_eq!(transferred[0].revision, 11);
        assert!(champ_store::attendance::load(&client.path, Some(2))
            .unwrap()
            .is_empty());
        assert_eq!(
            destination.load_division(id).unwrap().1,
            Store::open(&head).unwrap().load_division(id).unwrap().1
        );
        assert_eq!(local.load_outbox().unwrap().len(), 1);
    }

    #[test]
    fn ordinary_lan_transfer_before_final_preserves_semifinal_time_without_resending() {
        use champ_mat::{DeviceSlot, MatCommand, MatSession};
        let dir = tempfile::tempdir().unwrap();
        // One semifinal and one final per category. Both laptops join before play.
        let head = prepared(
            dir.path(),
            "secretary.champ",
            2,
            json!({"signups": concat!(
                "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60\n",
                "Green One\tGreen Club\t2010\tМ\t60\nRed Two\tRed Club\t2010\tЖ\t60\n",
                "Blue Two\tBlue Club\t2010\tЖ\t60\nGreen Two\tGreen Club\t2010\tЖ\t60"
            )}),
        );
        let host = Host::serve(
            head.clone(),
            TcpListener::bind("127.0.0.1:0").unwrap(),
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap();
        let connect = |mat, file: &str| {
            join(
                &host.info.address,
                &host.info.code,
                mat,
                dir.path().join(file),
            )
            .unwrap()
        };
        let source = connect(2, "sending.champ");
        let target = connect(1, "receiving.champ");
        let canonical = Store::open(&head).unwrap();
        let id = canonical.list_divisions_on_mat(2).unwrap()[0];
        let received = Store::open(&target.path).unwrap();
        assert!(!received.list_divisions().unwrap().contains(&id));
        let open_target = |now| {
            MatSession::open_on_mat(
                Store::open(&target.path).unwrap(),
                dir.path().join("receiving-journals"),
                DeviceSlot::Emulator(
                    champ_bout::Emulator::new(champ_bout::BoutSetup::sparring(
                        champ_bout::ROUND_PRESETS[0],
                    ))
                    .unwrap(),
                ),
                Box::new(|_| panic!("no physical panel in a transfer test")),
                UnixMillis(now),
                Some(1),
            )
            .unwrap()
        };
        let mut session = open_target(0);
        let semifinal = canonical
            .load_division(id)
            .unwrap()
            .1
            .unwrap()
            .pending_bouts()[0];
        assert!(matches!(semifinal, BoutKey::Main { round: 2, .. }));
        finish_fixture_bout(&source, id, semifinal);
        let actions = Mutex::new(());
        assert_eq!(source.synchronize(&actions, || Ok(())).unwrap(), 1);
        assert_eq!(
            target.claim_category(id, 2, true, None).err().unwrap(),
            ASSIGNMENT_WAITING
        );
        source.synchronize(&actions, || Ok(())).unwrap();
        assert_eq!(canonical.division_mat(id).unwrap(), Some(1));
        let db = assignment_connection(&head).unwrap();
        let transfers = crate::category_assignment::transfers(&db, None, 0, -1).unwrap();
        assert_eq!(transfers.len(), 1);
        assert_eq!(transfers[0].requested_by, 1);
        source.synchronize(&actions, || Ok(())).unwrap();
        // The session rebuilds the final's timer from this callback.
        let mut history_at_refresh = None;
        let sent = target
            .synchronize(&actions, || {
                history_at_refresh = Some(received.load_outbox().unwrap());
                session
                    .handle(MatCommand::Refresh, UnixMillis(25_000))
                    .unwrap();
                Ok(())
            })
            .unwrap();
        assert_eq!(sent, 0);

        assert_eq!(received.division_mat(id).unwrap(), Some(1));
        let draw = received.load_division(id).unwrap().1.unwrap();
        assert_eq!(
            draw.pending_bouts(),
            vec![BoutKey::Main { round: 1, pair: 0 }]
        );
        assert_eq!(draw.bout(semifinal).unwrap().winner, Some(Side::Red));
        let history = canonical.load_outbox().unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history_at_refresh.as_ref(), Some(&history));
        let row = &history[0];
        assert_eq!(
            (row.division, row.bout, row.at),
            (id, semifinal, UnixMillis(1))
        );
        assert_eq!(received.load_outbox().unwrap(), history);
        assert!(received.is_foreign_result_receipt(&row.id).unwrap());
        session
            .handle(
                MatCommand::SelectDivision {
                    division: id,
                    confirmed: false,
                },
                UnixMillis(25_000),
            )
            .unwrap();
        let rest = session.operator_view().final_recovery.unwrap();
        assert_eq!((rest.division, rest.until_ms), (id, 120_001));
        drop(session);
        let mut session = open_target(57_000);
        session
            .handle(
                MatCommand::SelectDivision {
                    division: id,
                    confirmed: false,
                },
                UnixMillis(57_000),
            )
            .unwrap();
        assert_eq!(
            session.operator_view().final_recovery.unwrap().until_ms,
            120_001
        );
        session
            .handle(MatCommand::Refresh, UnixMillis(120_001))
            .unwrap();
        assert!(session.operator_view().final_recovery.is_none());
        assert!(target.sent.lock().unwrap().contains(&row.id));
        assert_eq!(
            target
                .synchronize(&actions, || panic!("duplicate transfer"))
                .unwrap(),
            0
        );
        let reopened = Client::restored(target.path.clone()).unwrap();
        assert!(reopened.sent.lock().unwrap().contains(&row.id));
        assert_eq!(
            reopened
                .synchronize(&actions, || panic!("duplicate on restart"))
                .unwrap(),
            0
        );
        assert_eq!(received.load_outbox().unwrap(), history);
        assert_eq!(canonical.load_outbox().unwrap(), history);
    }

    #[test]
    fn changing_destination_while_waiting_does_not_require_a_second_release() {
        let (_dir, head, _host, client, id, _) = swap_fixture();
        for destination in [Some(3), None] {
            assert_eq!(
                change_assignment::<()>(&head, id, destination, || panic!("still in use"))
                    .unwrap_err(),
                ASSIGNMENT_WAITING
            );
        }
        client.synchronize(&Mutex::new(()), || Ok(())).unwrap();
        change_assignment(&head, id, Some(4), || assign_sql(&head, id, Some(4))).unwrap();
        assert!(Store::open(&head)
            .unwrap()
            .list_divisions_on_mat(4)
            .unwrap()
            .contains(&id));
    }

    #[test]
    fn cancelled_release_before_ack_preserves_local_marks_and_clears_after_restart() {
        use champ_store::attendance::{load, update, AttendanceStatus, Mark};
        let (_dir, head, _host, client, id, _) = swap_fixture();
        let division = Store::open(&client.path)
            .unwrap()
            .load_division(id)
            .unwrap()
            .0;
        let mark = |index: usize, revision, status| {
            let entrant = &division.entrants[index];
            let champ_core::Participant::Athlete(participant) = entrant.participant else {
                panic!("expected individual draw")
            };
            Mark {
                division: id.0,
                entry: entrant.id.0,
                participant: participant.0,
                team: false,
                revision,
                changed_ms: 1000,
                status,
            }
        };
        let called = mark(0, 10, Some(AttendanceStatus::Called));
        for path in [&head, &client.path] {
            assert!(update(path, Some(2), called.clone(), 0).unwrap().is_some());
        }
        let cleared = mark(0, 11, None);
        let present = mark(1, 12, Some(AttendanceStatus::Present));
        for (row, expected) in [(&cleared, 10), (&present, 0)] {
            assert!(update(&client.path, Some(2), row.clone(), expected)
                .unwrap()
                .is_some());
        }
        assert!(change_assignment(&head, id, None, || assign_sql(&head, id, None)).is_err());
        assert_eq!(
            client
                .synchronize(&Mutex::new(()), || Err("interrupted".into()))
                .unwrap_err(),
            "interrupted"
        );
        assert!(load(&client.path, Some(2)).unwrap().is_empty());
        cancel_assignment(&head, id).unwrap();
        let restored = Client::restored(client.path.clone()).unwrap();
        restored.synchronize(&Mutex::new(()), || Ok(())).unwrap();
        let rows = load(&client.path, Some(2)).unwrap();
        assert!(rows.contains(&cleared));
        assert!(rows.contains(&present));
    }

    #[test]
    fn cancelled_release_restores_queue_after_restart_and_stale_ack_is_ignored() {
        let (_dir, head, host, client, id, bout) = swap_fixture();
        finish_fixture_bout(&client, id, bout);
        assert!(change_assignment(&head, id, None, || assign_sql(&head, id, None)).is_err());
        assert_eq!(
            client.refresh(&Mutex::new(()), || Ok(())).unwrap_err(),
            BRACKET_CONFLICT
        );
        let old_request: String = assignment_connection(&head)
            .unwrap()
            .query_row("SELECT request_id FROM lan_assignment_release", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            client
                .synchronize(&Mutex::new(()), || Err("view reload failed".into()))
                .unwrap_err(),
            "view reload failed"
        );
        assert_eq!(
            change_assignment(&head, id, None, || assign_sql(&head, id, None)).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        client.synchronize(&Mutex::new(()), || Ok(())).unwrap();
        cancel_assignment(&head, id).unwrap();
        let restored = Client::restored(client.path.clone()).unwrap();
        restored.synchronize(&Mutex::new(()), || Ok(())).unwrap();
        assert!(Store::open(&client.path)
            .unwrap()
            .list_divisions_on_mat(2)
            .unwrap()
            .contains(&id));
        assert!(change_assignment(&head, id, None, || assign_sql(&head, id, None)).is_err());
        let token = restored.token.lock().unwrap().clone();
        request(
            server_addr(&host.info.address).unwrap(),
            &Request::AssignmentReleased {
                token,
                mat: 2,
                divisions: vec![(id.0, old_request)],
                attendance: None,
            },
        )
        .unwrap();
        assert_eq!(
            change_assignment(&head, id, None, || assign_sql(&head, id, None)).unwrap_err(),
            ASSIGNMENT_WAITING
        );
        restored.synchronize(&Mutex::new(()), || Ok(())).unwrap();
        change_assignment(&head, id, None, || assign_sql(&head, id, None)).unwrap();
        assert!(Store::open(&head)
            .unwrap()
            .list_divisions_on_mat(2)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn authenticated_live_monitor_survives_disconnect_and_never_acks_a_result() {
        let (_dir, head, host, client, division, bout) = swap_fixture();
        let actions = Mutex::new(());
        let live: Live = serde_json::from_value(json!({
            "division":division.0, "number":7,"onBoard":true,"phase":"running",
            "device":"Hardware", "link":"Connected", "screen":"tul",
            "red":{"name":"Sample","club":"Club","remarks":0,"warnings":0,"cells":[88,82,74,60,35]},
            "votes":{"red":2,"blue":1,"draw":2},"resultsBehind":0,"syncFailed":false
        }))
        .unwrap();
        // New software never sends an unknown command until the head opts in.
        assert!(!client.monitor_supported());
        client.publish_live(live.clone()).unwrap();
        assert!(host.observed_mats()[&2].live.is_none());
        client.synchronize(&actions, || Ok(())).unwrap();
        assert!(client.monitor_supported());
        let mut wrong = client.clone();
        wrong.token = Arc::new(Mutex::new("not-a-session".into()));
        assert!(wrong.publish_live(live.clone()).is_err());
        assert!(host.observed_mats()[&2].live.is_none());
        client.publish_live(live.clone()).unwrap();
        let snapshot =
            serde_json::to_value(host.observed_mats()[&2].live.as_ref().unwrap()).unwrap();
        assert_eq!(snapshot["red"]["cells"][4], 35);
        assert!(!fs::read_to_string(host_file(&head))
            .unwrap()
            .contains("Sample"));
        let store = Store::open_read_only(&head).unwrap();
        let addr = host.info.address.clone();
        drop(host);
        finish_fixture_bout(&client, division, bout);
        assert!(client.publish_live(live.clone()).is_err());
        assert!(client.send().is_err());
        let restored = Host::serve(
            head.clone(),
            TcpListener::bind(addr).unwrap(),
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap();
        assert!(restored.observed_mats()[&2].live.is_none());
        client.publish_live(live).unwrap();
        assert!(store.load_outbox().unwrap().is_empty());
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 1);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 0);
        assert_eq!(store.load_outbox().unwrap().len(), 1);
        assert_eq!(
            store
                .load_division(division)
                .unwrap()
                .1
                .unwrap()
                .bout(bout)
                .unwrap()
                .winner,
            Some(Side::Red)
        );
    }

    fn finish_fixture_bout(client: &Client, id: DivisionId, bout: BoutKey) {
        let mut store = Store::open(&client.path).unwrap();
        let (division, bracket, _) = store.load_division(id).unwrap();
        let mut bracket = bracket.unwrap();
        let method = WinMethod::OpponentNoShow;
        bracket.decide(bout, Side::Red, method).unwrap();
        store
            .save_bout_result(
                &division,
                &bracket,
                &[OutboxItem {
                    id: "color-test-result".into(),
                    at: UnixMillis(1),
                    division: id,
                    bout,
                    attempt_seq: 1,
                    journal: "training.jnl".into(),
                    payload_json: json!({"kind": "decided", "side": Side::Red, "method": method})
                        .to_string(),
                }],
            )
            .unwrap();
    }

    #[test]
    fn rejecting_a_remote_bout_protest_keeps_the_result_and_receipt() {
        use crate::secretary_protests;
        use champ_core::ProtestDecision;
        use champ_mat::Lang;

        const NOW: i64 = 1_795_447_400_111;
        let (_dir, head, _host, client, division, bout) = swap_fixture();
        let actions = Mutex::new(());
        finish_fixture_bout(&client, division, bout);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 1);
        let shared = has_paired_mats(&head);
        assert!(shared);

        let store = Store::open_read_only(&head).unwrap();
        let before = store.load_division(division).unwrap().1.unwrap();
        assert_eq!(before.bout(bout).unwrap().winner, Some(Side::Red));
        let revision = store.bracket_revision(division).unwrap();
        let results = store.load_outbox().unwrap();
        assert_eq!(results.len(), 1);
        let workspace = secretary_protests::workspace(&head).unwrap();
        secretary_protests::file(
            &head,
            Lang::Ru,
            serde_json::from_value(json!({
                "workspace": workspace,
                "divisionId": division,
                "bout": bout,
                "coach": "Coach",
                "club": "Club",
                "content": "Review the confirmed result"
            }))
            .unwrap(),
            NOW,
        )
        .unwrap();
        let id = store.load_secretary_protests().unwrap()[0].protest.id;
        let decision = |kind: &str| {
            serde_json::from_value(json!({
                "workspace": workspace,
                "id": id,
                "decision": kind,
                "decidedBy": "Chief referee",
                "reason": "The original result stands",
                "confirmed": true
            }))
            .unwrap()
        };
        assert_eq!(
            secretary_protests::decide(&head, decision("repeatBout"), NOW + 1, shared),
            Err("secretary.protestShared".into())
        );
        assert!(store.load_secretary_protests().unwrap()[0]
            .protest
            .ruling
            .is_none());
        assert_eq!(store.load_outbox().unwrap(), results);
        assert_eq!(store.bracket_revision(division).unwrap(), revision);
        assert_eq!(
            store.load_division(division).unwrap().1,
            Some(before.clone())
        );

        secretary_protests::decide(&head, decision("rejected"), NOW + 2, shared).unwrap();
        assert_eq!(
            secretary_protests::decide(&head, decision("rejected"), NOW + 3, shared),
            Err("secretary.protestChanged".into())
        );
        let mat = Client::restored(client.path.clone()).unwrap();
        assert!(mat.sent.lock().unwrap().contains(&results[0].id));
        assert_eq!(mat.synchronize(&actions, || Ok(())).unwrap(), 0);
        assert_eq!(mat.synchronize(&actions, || Ok(())).unwrap(), 0);
        assert_eq!(store.load_outbox().unwrap(), results);
        assert_eq!(store.bracket_revision(division).unwrap(), revision);
        assert_eq!(
            store.load_division(division).unwrap().1,
            Some(before.clone())
        );
        let local = Store::open_read_only(&mat.path).unwrap();
        assert_eq!(local.load_division(division).unwrap().1, Some(before));
        let rulings = store.load_secretary_protests().unwrap();
        assert_eq!(rulings.len(), 1);
        let ruling = rulings[0].protest.ruling.as_ref().unwrap();
        assert_eq!(ruling.decision, ProtestDecision::Rejected);
        assert_eq!(rulings[0].ruled_at_ms, Some(NOW + 2));
    }

    #[test]
    fn corrected_protests_return_complete_history_to_same_and_other_mats() {
        use crate::secretary_protests::{self, ResultChangeScope};
        use champ_mat::Lang;

        const NOW: i64 = 1_795_447_400_111;
        for (destination, restore_stale_copy, decision) in [
            (2, false, "awardWinToLoser"),
            (2, true, "awardWinToLoser"),
            (3, false, "repeatBout"),
        ] {
            let (dir, head, host, client, division, bout) = swap_fixture();
            let actions = Mutex::new(());
            let destination_client = if destination == client.mat {
                client.clone()
            } else {
                assign_sql(&head, division, Some(destination)).unwrap();
                let second = join(
                    &host.info.address,
                    &host.info.code,
                    destination,
                    dir.path().join("second.champ"),
                )
                .unwrap();
                assign_sql(&head, division, Some(client.mat)).unwrap();
                second.synchronize(&actions, || Ok(())).unwrap();
                second
            };
            finish_fixture_bout(&client, division, bout);
            assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 1);
            let stale = dir.path().join("before-release.champ");
            if restore_stale_copy {
                crate::commands::copy_tournament(&client.path, &stale).unwrap();
                fs::copy(mat_file(&client.path), mat_file(&stale)).unwrap();
            }
            let workspace = secretary_protests::workspace(&head).unwrap();
            secretary_protests::file(
                &head,
                Lang::Ru,
                serde_json::from_value(json!({
                    "workspace": workspace, "divisionId": division, "bout": bout,
                    "coach": "Coach", "club": "Club", "content": "Review this result"
                }))
                .unwrap(),
                NOW,
            )
            .unwrap();
            let store = Store::open(&head).unwrap();
            let id = store.load_protests().unwrap()[0].id;
            let preview = || {
                serde_json::from_value(json!({
                    "workspace": workspace, "id": id, "decision": decision
                }))
                .unwrap()
            };
            let scope = ResultChangeScope::UnassignedOnly;
            assert_eq!(
                secretary_protests::preview(&head, preview(), scope).unwrap_err(),
                "secretary.protestShared"
            );
            assert_eq!(
                change_assignment(&head, division, None, || assign_sql(&head, division, None))
                    .unwrap_err(),
                ASSIGNMENT_WAITING
            );
            assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 0);
            change_assignment(&head, division, None, || assign_sql(&head, division, None)).unwrap();
            let award = decision == "awardWinToLoser";
            let impact = secretary_protests::preview(&head, preview(), scope).unwrap();
            secretary_protests::decide_reviewed(
                &head,
                serde_json::from_value(json!({
                    "workspace": workspace, "id": id, "decision": decision, "decidedBy": "Referee",
                    "reason": "The commission decided", "confirmed": true, "expectedImpact": impact
                }))
                .unwrap(),
                NOW + 1,
                scope,
            )
            .unwrap();
            change_assignment(&head, division, Some(destination), || {
                assign_sql(&head, division, Some(destination))
            })
            .unwrap();
            let server = server_addr(&host.info.address).unwrap();
            let token = destination_client.token.lock().unwrap().clone();
            let old_join = Request::Join {
                code: host.info.code.clone(),
                mat: destination,
                stages: StageSupport::default(),
                canonical_history: false,
            };
            assert_eq!(
                request(server, &old_join).unwrap_err(),
                HISTORY_UPGRADE_REQUIRED
            );
            let old_poll = Request::AssignmentRefresh {
                token: token.clone(),
                mat: destination,
                stages: StageSupport::default(),
                known: vec![],
                metadata: true,
                cached_codes: vec![],
                history_proofs: None,
                transfer_after: None,
                banner_revision: None,
            };
            assert_eq!(
                request(server, &old_poll).unwrap_err(),
                HISTORY_UPGRADE_REQUIRED
            );
            let bare_bracket = Request::BracketRefresh {
                token,
                mat: destination,
                stages: StageSupport::default(),
                revisions: vec![(division.0, BracketRevision::default())],
            };
            assert_eq!(
                request(server, &bare_bracket).unwrap_err(),
                HISTORY_UPGRADE_REQUIRED
            );

            let destination_path = if restore_stale_copy {
                stale
            } else {
                destination_client.path.clone()
            };
            let mat = Client::restored(destination_path.clone()).unwrap();
            let history = store.load_outbox().unwrap();
            assert_eq!(history.len(), if award { 3 } else { 2 });
            assert_eq!(mat.synchronize(&actions, || Ok(())).unwrap(), 0);
            let local = Store::open(&destination_path).unwrap();
            let (category, bracket, _) = local.load_division(division).unwrap();
            let mut bracket = bracket.unwrap();
            assert_eq!(
                bracket.bout(bout).unwrap().winner,
                award.then_some(Side::Blue)
            );
            assert_eq!(local.load_outbox().unwrap(), history);
            assert_eq!(
                saved_result_receipts(&destination_path).len(),
                history.len()
            );
            assert!(saved_local_receipts(&destination_path)
                .unwrap()
                .iter()
                .all(|id| !id.starts_with("protest-")));
            assert_eq!(
                local
                    .received_assignment_history(destination)
                    .unwrap()
                    .len(),
                1
            );
            let restarted = Client::restored(destination_path.clone()).unwrap();
            assert_eq!(restarted.synchronize(&actions, || Ok(())).unwrap(), 0);
            if !award {
                let old_result_copy = dir.path().join("before-rematch-result.champ");
                crate::commands::copy_tournament(&destination_path, &old_result_copy).unwrap();
                fs::copy(mat_file(&destination_path), mat_file(&old_result_copy)).unwrap();
                let revision = store.bracket_revision(division).unwrap();
                bracket
                    .decide(bout, Side::Blue, WinMethod::ManualEntry)
                    .unwrap();
                let mut local = local;
                local.save_bout_result(&category, &bracket, &[OutboxItem {
                    id: "new-confirmation-after-protest".into(),
                    at: UnixMillis(NOW + 10),
                    division,
                    bout,
                    attempt_seq: 2,
                    journal: "rematch.jnl".into(),
                    payload_json: json!({"kind":"decided","side": Side::Blue, "method": WinMethod::ManualEntry}).to_string(),
                }]).unwrap();
                assert_eq!(restarted.synchronize(&actions, || Ok(())).unwrap(), 1);
                assert_eq!(restarted.synchronize(&actions, || Ok(())).unwrap(), 0);
                assert_eq!(store.bracket_revision(division).unwrap(), revision);
                assert_eq!(store.load_outbox().unwrap().len(), history.len() + 1);
                assert_eq!(
                    store
                        .load_division(division)
                        .unwrap()
                        .1
                        .unwrap()
                        .bout(bout)
                        .unwrap()
                        .winner,
                    Some(Side::Blue)
                );
                let restored = Client::restored(old_result_copy.clone()).unwrap();
                let old_local = Store::open(&old_result_copy).unwrap();
                assert_eq!(old_local.bracket_revision(division).unwrap(), revision);
                assert_eq!(old_local.load_outbox().unwrap(), history);
                // The draw version and ownership already match. The missing result must
                // still be restored when comparing the acknowledged history.
                assert_eq!(restored.synchronize(&actions, || Ok(())).unwrap(), 0);
                assert_eq!(
                    old_local.load_outbox().unwrap(),
                    store.load_outbox().unwrap()
                );
                assert_eq!(
                    old_local.load_division(division).unwrap().1,
                    store.load_division(division).unwrap().1
                );
                assert_eq!(restored.synchronize(&actions, || Ok(())).unwrap(), 0);
            } else {
                assert_eq!(store.load_outbox().unwrap(), history);
            }
        }
    }

    #[test]
    fn changed_colors_refresh_when_the_mat_is_idle_then_result_reaches_new_pair() {
        let (_dir, head, _host, client, id, bout) = swap_fixture();
        let mut local = Store::open(&client.path).unwrap();
        let (_, bracket, _) = local.load_division(id).unwrap();
        let (old_red, old_blue) = bracket.unwrap().bout_entrants(bout).unwrap();
        local
            .save_mat_state(Some(&champ_store::MatState {
                division: id,
                bout,
                journal_path: "training.jnl".into(),
                on_board: true,
            }))
            .unwrap();
        swap_fixture_colors(&head, id, bout);

        let actions = Mutex::new(());
        assert_eq!(
            client.synchronize(&actions, || Ok(())).unwrap_err(),
            BRACKET_WAITING
        );
        assert_eq!(
            local.bracket_revision(id).unwrap(),
            BracketRevision::default()
        );
        local.save_mat_state(None).unwrap();
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 0);
        let (_, bracket, _) = local.load_division(id).unwrap();
        assert_eq!(
            bracket.unwrap().bout_entrants(bout).unwrap(),
            (old_blue, old_red)
        );

        finish_fixture_bout(&client, id, bout);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 1);
        assert_eq!(client.synchronize(&actions, || Ok(())).unwrap(), 0);
        let stored = Store::open(&head).unwrap();
        let (_, bracket, _) = stored.load_division(id).unwrap();
        let bracket = bracket.unwrap();
        assert_eq!(bracket.bout_entrants(bout).unwrap().0, old_blue);
        assert_eq!(bracket.bouts[&bout].winner, Some(Side::Red));
        assert_eq!(stored.load_outbox().unwrap().len(), 1);
    }

    #[test]
    fn released_category_format_reaches_the_previously_paired_mat() {
        use crate::category_assignment;
        use crate::secretary::SecretaryBoutFormat;

        let (_dir, head, _host, client, id, _) = swap_fixture();
        let store = Store::open(&head).unwrap();
        let original = store.load_division(id).unwrap();
        let format = SecretaryBoutFormat::Sparring {
            later: Some(crate::secretary::LaterStages::One(
                crate::secretary::LaterSparring {
                    from: champ_core::StageFrom::LastRounds,
                    count: 2,
                    rounds: 2,
                    round_seconds: 120,
                },
            )),
            rounds: 1,
            round_seconds: 90,
            fixed_rounds: false,
        };
        assert!(category_assignment::overview(&head).unwrap().divisions[0].format_locked);
        assert_eq!(
            category_assignment::save_format(&head, id, format.clone()).unwrap_err(),
            "operator.assignment.formatShared"
        );
        let group = crate::secretary_groups::key(&original.0);
        let batch = BTreeMap::from([(group, format.clone())]);
        assert_eq!(
            crate::secretary::save_requested_formats(&head, batch).unwrap_err(),
            "secretary.errors.sharedFormat"
        );
        assert_eq!(store.load_division(id).unwrap(), original);
        let unassign = || category_assignment::assign(&head, id, None, false);
        assert_eq!(
            change_assignment(&head, id, None, unassign).err().unwrap(),
            ASSIGNMENT_WAITING
        );
        let actions = Mutex::new(());
        client.synchronize(&actions, || Ok(())).unwrap();
        change_assignment(&head, id, None, unassign).unwrap();
        category_assignment::save_format(&head, id, format.clone()).unwrap();
        change_assignment(&head, id, Some(2), || {
            category_assignment::assign(&head, id, Some(2), false)
        })
        .unwrap();
        client.synchronize(&actions, || Ok(())).unwrap();
        let local = Store::open(&client.path).unwrap();
        let (received_division, received_bracket, _) = local.load_division(id).unwrap();
        assert_eq!(SecretaryBoutFormat::of(&received_division), Some(format));
        assert_eq!(received_bracket, original.1);
        assert!(local.load_outbox().unwrap().is_empty());
    }

    #[test]
    fn incompatible_transfer_keeps_source_and_destination_until_mat_upgrades() {
        let dir = tempfile::tempdir().unwrap();
        let head = prepared(
            dir.path(),
            "secretary.champ",
            2,
            json!({
                "signups": "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60\nRed Two\tRed Club\t2010\tЖ\t60\nBlue Two\tBlue Club\t2010\tЖ\t60"
            }),
        );
        let mut store = Store::open(&head).unwrap();
        let existing = store.list_divisions_on_mat(2).unwrap()[0];
        let incoming = store
            .list_divisions()
            .unwrap()
            .into_iter()
            .find(|&id| id != existing)
            .unwrap();
        assign_sql(&head, incoming, Some(1)).unwrap();
        let (mut division, bracket, _) = store.load_division(incoming).unwrap();
        division.stage_format = Some(
            champ_core::StageSchedule::new(
                [2, 1]
                    .into_iter()
                    .map(|count| champ_core::StageFormat::Sparring {
                        from: champ_core::StageFrom::LastRounds,
                        count,
                        rounds: 2,
                        round_seconds: if count == 2 { 90 } else { 120 },
                    })
                    .collect(),
            )
            .unwrap(),
        );
        store
            .save_division(&division, bracket.as_ref(), None)
            .unwrap();
        let host = Host::serve(
            head.clone(),
            TcpListener::bind("127.0.0.1:0").unwrap(),
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap();
        let source = join(
            &host.info.address,
            &host.info.code,
            1,
            dir.path().join("source.champ"),
        )
        .unwrap();
        let server = server_addr(&host.info.address).unwrap();
        let old_join = serde_json::from_value(json!({
            "kind":"join", "mat":2, "code":host.info.code, "stage_formats":true
        }))
        .unwrap();
        let (mut stream, session) = request(server, &old_join).unwrap();
        read_packet(&mut stream, MAX_PACKET).unwrap();
        let token = String::from_utf8(session).unwrap();
        let transfer = || {
            change_assignment(&head, incoming, Some(2), || {
                assign_sql(&head, incoming, Some(2))
            })
        };
        assert_eq!(transfer().unwrap_err(), ASSIGNMENT_STAGE_UPGRADE);
        // Simulate the saved pairing of a host upgraded before the mat polls.
        {
            let mut pairing = pairing_lock(&host.pairing);
            pairing.stage_support.clear();
            write_json(&host_file(&head), &*pairing).unwrap();
        }
        assert_eq!(
            transfer().unwrap_err(),
            "operator.assignment.stageSyncRequired"
        );
        assert_eq!(store.division_mat(incoming).unwrap(), Some(1));
        assert_eq!(
            assignment_connection(&head)
                .unwrap()
                .query_row("SELECT count(*) FROM lan_assignment_release", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        let poll = |stages| {
            let (_, bytes) = request(
                server,
                &Request::AssignmentRefresh {
                    token: token.clone(),
                    mat: 2,
                    stages,
                    known: vec![],
                    metadata: true,
                    cached_codes: vec![],
                    history_proofs: None,
                    transfer_after: None,
                    banner_revision: None,
                },
            )
            .unwrap();
            serde_json::from_slice::<AssignmentSnapshot>(&bytes).unwrap()
        };
        let old = StageSupport {
            stage_formats: true,
            multiple_stage_formats: false,
        };
        assert_eq!(poll(old).current, vec![existing.0]);
        assert_eq!(transfer().unwrap_err(), ASSIGNMENT_STAGE_UPGRADE);
        assert_eq!(poll(StageSupport::CURRENT).current, vec![existing.0]);
        assert_eq!(transfer().unwrap_err(), ASSIGNMENT_WAITING);
        source.synchronize(&Mutex::new(()), || Ok(())).unwrap();
        transfer().unwrap();
        assert_eq!(store.division_mat(incoming).unwrap(), Some(2));
        assert!(poll(StageSupport::CURRENT)
            .assigned
            .iter()
            .any(|(d, _, _, _)| d == &division));
    }

    #[test]
    fn legacy_stage_formats_are_negotiated_per_mat_without_blocking_results() {
        let dir = tempfile::tempdir().unwrap();
        let head = prepared(
            dir.path(),
            "secretary.champ",
            2,
            json!({
                "signups": "Red One\tRed Club\t2010\tМ\t60\nBlue One\tBlue Club\t2010\tМ\t60\nRed Two\tRed Club\t2010\tЖ\t60\nBlue Two\tBlue Club\t2010\tЖ\t60"
            }),
        );
        let mut store = Store::open(&head).unwrap();
        let id = store.list_divisions_on_mat(2).unwrap()[0];
        let other = store
            .list_divisions()
            .unwrap()
            .into_iter()
            .find(|&d| d != id)
            .unwrap();
        assign_sql(&head, other, Some(1)).unwrap();
        let host = Host::serve(
            head.clone(),
            TcpListener::bind("127.0.0.1:0").unwrap(),
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap();
        let server = server_addr(&host.info.address).unwrap();
        let client = join(
            &host.info.address,
            &host.info.code,
            2,
            dir.path().join("before.champ"),
        )
        .unwrap();
        let token = client.token.lock().unwrap().clone();
        let (mut division, bracket, _) = store.load_division(id).unwrap();
        let final_rule = champ_core::StageFormat::Sparring {
            from: champ_core::StageFrom::LastRounds,
            count: 1,
            rounds: 2,
            round_seconds: 120,
        };
        division.stage_format = Some(champ_core::StageSchedule::new(vec![final_rule]).unwrap());
        store
            .save_division(&division, bracket.as_ref(), None)
            .unwrap();
        // Legacy requests omit the capability entirely, even for an already cached draw.
        for body in [
            json!({"kind":"join", "mat":2, "code":host.info.code}),
            json!({"kind":"assignment_refresh", "mat":2, "token":token, "known":[id.0]}),
            json!({"kind":"bracket_refresh", "mat":2, "token":token, "revisions":[]}),
        ] {
            let legacy: Request = serde_json::from_value(body).unwrap();
            assert_eq!(
                request(server, &legacy).unwrap_err(),
                STAGE_UPGRADE_REQUIRED
            );
        }
        let results = Request::Results {
            token,
            mat: 2,
            rows: vec![],
        };
        assert_eq!(request(server, &results).unwrap().1, 0u32.to_be_bytes());

        let other_join = Request::Join {
            code: host.info.code.clone(),
            mat: 1,
            stages: StageSupport::default(),
            canonical_history: false,
        };
        let (mut stream, _) = request(server, &other_join).unwrap();
        let legacy_path = dir.path().join("other.champ");
        fs::write(&legacy_path, read_packet(&mut stream, MAX_PACKET).unwrap()).unwrap();
        let legacy = Store::open_read_only(&legacy_path).unwrap();
        assert_eq!(legacy.schema_version().unwrap(), 5);
        assert_eq!(legacy.list_divisions().unwrap(), vec![other]);
        assert_eq!(
            legacy.load_division(other).unwrap(),
            store.load_division(other).unwrap()
        );
        assert_eq!(store.schema_version().unwrap(), 6);
        assert_eq!(store.load_division(id).unwrap().0, division);

        // The intermediate client can read v6 with a single stage object.
        let old_join: Request = serde_json::from_value(json!({
            "kind":"join", "mat":2, "code":host.info.code, "stage_formats":true
        }))
        .unwrap();
        let (mut stream, session) = request(server, &old_join).unwrap();
        let token = String::from_utf8(session).unwrap();
        let single_path = dir.path().join("single.champ");
        fs::write(&single_path, read_packet(&mut stream, MAX_PACKET).unwrap()).unwrap();
        let single = Store::open_read_only(&single_path).unwrap();
        assert_eq!(single.schema_version().unwrap(), 6);
        assert_eq!(single.load_division(id).unwrap().0, division);
        let old_poll: Request = serde_json::from_value(json!({
            "kind":"assignment_refresh", "mat":2, "token":token, "known":[id.0], "stage_formats":true
        })).unwrap();
        let old_refresh: Request = serde_json::from_value(json!({
            "kind":"bracket_refresh", "mat":2, "token":token, "revisions":[], "stage_formats":true
        }))
        .unwrap();
        request(server, &old_poll).unwrap();
        request(server, &old_refresh).unwrap();

        division.stage_format = Some(
            champ_core::StageSchedule::new(vec![
                champ_core::StageFormat::Sparring {
                    from: champ_core::StageFrom::LastRounds,
                    count: 2,
                    rounds: 2,
                    round_seconds: 90,
                },
                final_rule,
            ])
            .unwrap(),
        );
        store
            .save_division(&division, bracket.as_ref(), None)
            .unwrap();
        for req in [old_join, old_poll, old_refresh] {
            assert_eq!(
                request(server, &req).unwrap_err(),
                MULTIPLE_STAGES_UPGRADE_REQUIRED
            );
        }
        let results = Request::Results {
            token,
            mat: 2,
            rows: vec![],
        };
        assert_eq!(request(server, &results).unwrap().1, 0u32.to_be_bytes());

        let updated = join(
            &host.info.address,
            &host.info.code,
            2,
            dir.path().join("updated.champ"),
        )
        .unwrap();
        let mat = Store::open_read_only(&updated.path).unwrap();
        assert_eq!(mat.load_division(id).unwrap().0, division);
    }

    #[test]
    fn sparring_format_saved_by_the_secretary_reaches_a_paired_mat_without_redrawing() {
        let (_dir, head, _host, client, id, _) = swap_fixture();
        let local = Store::open(&client.path).unwrap();
        let (division, bracket, _) = local.load_division(id).unwrap();
        let bracket = bracket.unwrap();
        let group = crate::secretary_groups::key(&division);
        assert_ne!(
            division
                .round_rules
                .as_ref()
                .map(|rules| rules.round_seconds),
            Some(90)
        );

        crate::secretary::save_bout_formats(
            &head,
            BTreeMap::from([(
                group,
                crate::secretary::SecretaryBoutFormat::Sparring {
                    later: Some(crate::secretary::LaterStages::Many(vec![
                        crate::secretary::LaterSparring {
                            from: champ_core::StageFrom::LastRounds,
                            count: 2,
                            rounds: 2,
                            round_seconds: 90,
                        },
                        crate::secretary::LaterSparring {
                            from: champ_core::StageFrom::LastRounds,
                            count: 1,
                            rounds: 2,
                            round_seconds: 120,
                        },
                    ])),
                    rounds: 1,
                    round_seconds: 90,
                    fixed_rounds: false,
                },
            )]),
        )
        .unwrap();

        let actions = Mutex::new(());
        let mut refreshed = false;
        assert_eq!(
            client
                .synchronize(&actions, || {
                    refreshed = true;
                    Ok(())
                })
                .unwrap(),
            0
        );
        assert!(refreshed);
        let (updated, received_bracket, _) = local.load_division(id).unwrap();
        assert!(matches!(
            updated.stage_format.as_ref().unwrap().stages(),
            [
                champ_core::StageFormat::Sparring {
                    from: champ_core::StageFrom::LastRounds,
                    count: 2,
                    rounds: 2,
                    round_seconds: 90
                },
                champ_core::StageFormat::Sparring {
                    from: champ_core::StageFrom::LastRounds,
                    count: 1,
                    rounds: 2,
                    round_seconds: 120
                }
            ]
        ));
        let rules = updated.round_rules.unwrap();
        assert_eq!((rules.rounds, rules.round_seconds), (1, 90));
        assert_eq!(received_bracket.unwrap(), bracket);
        assert_eq!(local.bracket_revision(id).unwrap().0, 1);
        assert!(local.load_outbox().unwrap().is_empty());
    }

    #[test]
    fn result_of_an_older_pair_is_kept_locally_after_a_head_edit_and_restart() {
        let (_dir, head, _host, client, id, bout) = swap_fixture();
        swap_fixture_colors(&head, id, bout);
        finish_fixture_bout(&client, id, bout);
        let actions = Mutex::new(());
        assert_eq!(
            client.synchronize(&actions, || Ok(())).unwrap_err(),
            BRACKET_CONFLICT
        );

        let restored = Client::restored(client.path.clone()).unwrap();
        assert_eq!(
            restored.synchronize(&actions, || Ok(())).unwrap_err(),
            BRACKET_CONFLICT
        );
        let local = Store::open(&client.path).unwrap();
        assert_eq!(
            local.bracket_revision(id).unwrap(),
            BracketRevision::default()
        );
        assert_eq!(local.load_outbox().unwrap().len(), 1);
        let stored = Store::open(&head).unwrap();
        assert!(stored.load_outbox().unwrap().is_empty());
        let (_, bracket, _) = stored.load_division(id).unwrap();
        assert!(bracket.unwrap().bouts[&bout].winner.is_none());
    }

    #[test]
    fn a_conflicting_category_does_not_block_an_unrelated_draw_update_on_the_same_mat() {
        let dir = tempfile::tempdir().unwrap();
        let head = dir.path().join("head.champ");
        let mut input: crate::secretary::SecretaryInput = serde_json::from_value(json!({
            "name": "LAN rehearsal",
            "signups": "Red One	Red Club	2010	М	60
Blue One	Blue Club	2010	М	60
Red Two	Red Club	2010	Ж	60
Blue Two	Blue Club	2010	Ж	60",
        }))
        .unwrap();
        let preview = crate::secretary::preview(input.clone()).unwrap();
        assert_eq!(preview.divisions.len(), 2);
        for category in preview.divisions {
            input.mat_by_division.insert(category.id, 2);
        }
        crate::secretary::prepare(&head, input).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::serve(head.clone(), listener, "127.0.0.1".parse().unwrap()).unwrap();
        let client = join(
            &host.info.address,
            &host.info.code,
            2,
            dir.path().join("mat.champ"),
        )
        .unwrap();
        let store = Store::open(&head).unwrap();
        let ids = store.list_divisions_on_mat(2).unwrap();
        for &id in &ids {
            let bracket = store.load_division(id).unwrap().1.unwrap();
            swap_fixture_colors(&head, id, bracket.pending_bouts()[0]);
        }
        let local = Store::open(&client.path).unwrap();
        let old_bracket = local.load_division(ids[0]).unwrap().1.unwrap();
        finish_fixture_bout(&client, ids[0], old_bracket.pending_bouts()[0]);
        let mut refreshed = false;
        let actions = Mutex::new(());
        assert_eq!(
            client
                .synchronize(&actions, || {
                    assert!(actions.try_lock().is_err());
                    assert_eq!(
                        local.bracket_revision(ids[1]).unwrap(),
                        store.bracket_revision(ids[1]).unwrap()
                    );
                    refreshed = true;
                    Ok(())
                })
                .unwrap_err(),
            BRACKET_CONFLICT
        );
        assert!(refreshed);
        assert_eq!(
            local.bracket_revision(ids[0]).unwrap(),
            BracketRevision::default()
        );
        assert_eq!(local.load_outbox().unwrap().len(), 1);
        assert_eq!(
            local.bracket_revision(ids[1]).unwrap(),
            store.bracket_revision(ids[1]).unwrap()
        );
        assert_eq!(
            local.load_division(ids[1]).unwrap().1,
            store.load_division(ids[1]).unwrap().1
        );
        assert!(store.load_outbox().unwrap().is_empty());
    }

    #[test]
    fn active_mat_sends_revisioned_results_only_in_a_distinct_request() {
        let (_dir, head, _host, mut client, id, bout) = swap_fixture();
        swap_fixture_colors(&head, id, bout);
        client.synchronize(&Mutex::new(()), || Ok(())).unwrap();
        finish_fixture_bout(&client, id, bout);
        let old_host = TcpListener::bind("127.0.0.1:0").unwrap();
        client.server = Arc::new(Mutex::new(old_host.local_addr().unwrap()));
        let old_worker = thread::spawn(move || {
            let (mut stream, _) = old_host.accept().unwrap();
            configure(&stream).unwrap();
            let mut magic = [0; 8];
            stream.read_exact(&mut magic).unwrap();
            let packet = read_packet(&mut stream, MAX_REQUEST).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&packet).unwrap();
            assert_eq!(request["kind"], "revisioned_results");
            write_response(&mut stream, false, b"unknown variant 'revisioned_results'").unwrap();
        });
        assert_eq!(client.send().unwrap_err(), BRACKET_CONFLICT);
        old_worker.join().unwrap();
        assert_eq!(
            Store::open(&client.path)
                .unwrap()
                .load_outbox()
                .unwrap()
                .len(),
            1
        );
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
            stages: StageSupport::default(),
            canonical_history: false,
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
        offline.server = Arc::new(Mutex::new(unavailable.local_addr().unwrap()));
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
            request(client.server(), &retry).unwrap().1,
            0u32.to_be_bytes()
        );
    }
}
