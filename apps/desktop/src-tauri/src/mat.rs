//! The mat in the desktop shell: the box behind `HardwareDevice`, the session's factory, the
//! worker's output to the windows and to the sound player, and the watch on the tournament file.
//!
//! Stage 5 reads the outbox from here to send the results to the centre. Its rows apply in `pos`
//! order, and the rows of a cancelled journal are never generated again: a cancellation is a row
//! of its own that takes them back.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use champ_bout::{
    BoutSetup, Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, DeviceKind,
    Emulator, Journal, JudgingDevice, ManualDevice, SoundCue, Ticks, ROUND_PRESETS,
};
use champ_mat::{
    BoardView, Clock, DeviceChoice, DeviceSlot, HardwareDevice, HardwareFactory, LinkLine,
    MatCommand, MatError, MatHandle, MatSession, OperatorView, SessionFactory, SetupMapError,
    SystemClock, ViewSink,
};
use champ_rachok::serial::SelectedPorts;
use champ_rachok::{LinkStatus, Ports, RachokDevice};
use champ_store::Store;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::board_window::{BOARD_LABEL, MAIN_LABEL};
use crate::commands::sanitize_ui_message;
use crate::equipment::{self, SharedEquipment};
use crate::phone_remotes::PhoneRemotes;
use crate::sound::SoundSlot;

pub const OPERATOR_EVENT: &str = "mat-operator";
pub const BOARD_EVENT: &str = "mat-board";
/// The session stopped on a fault and is opened again from its journal.
pub const PANIC_EVENT: &str = "mat-panic";
/// The mat cannot be opened; the worker tries again by itself.
pub const UNAVAILABLE_EVENT: &str = "mat-unavailable";
/// How often the tournament file is looked at for a change from outside.
pub const FILE_CHECK_MS: u64 = 3_000;

/// The «Рачок» box as the mat sees it.
struct Rachok {
    device: RachokDevice,
    equipment: SharedEquipment,
}

impl JudgingDevice for Rachok {
    fn info(&self) -> DeviceInfo {
        self.device.info()
    }
    fn capabilities(&self) -> Capabilities {
        self.device.capabilities()
    }
    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
        self.device.command(cmd)
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        let event = self.device.poll();
        // An open but silent port updates the adapter's link status without producing a frame.
        equipment::lock(&self.equipment).observe_hardware(self.link_line(), event.as_ref());
        event
    }
}

impl HardwareDevice for Rachok {
    fn link_line(&self) -> LinkLine {
        link_line(self.device.link_status())
    }

    fn setup_status(&self) -> champ_mat::SetupStatus {
        use champ_mat::SetupStatus as Status;
        use champ_rachok::SetupStatus::*;
        match self.device.setup_status() {
            Idle => Status::Idle,
            Queued => Status::Queued,
            WaitingForPort => Status::WaitingForPort,
            WaitingForIdle => Status::WaitingForIdle,
            Written => Status::Written,
            WriteFailed => Status::WriteFailed,
            Refused => Status::Refused,
            Uncertain => Status::Uncertain,
        }
    }

    fn setup_category(&self) -> Option<champ_mat::PanelCategory> {
        self.device
            .setup_category()
            .map(|code| champ_mat::PanelCategory {
                full: code.full,
                local: code.local,
            })
    }

    fn cancel_setup(&self) {
        self.device.cancel_setup();
    }
}

/// `DriverMissing` needs the system's device list, which the box's reader does not see.
pub fn link_line(status: LinkStatus) -> LinkLine {
    match status {
        LinkStatus::Searching => LinkLine::Searching,
        LinkStatus::PortOpenSilent { port } => LinkLine::PortOpenSilent { port },
        LinkStatus::Connected { port } => LinkLine::Connected { port },
    }
}

/// Opens the mat's box, resuming the journal when a bout is on the board. The session releases
/// its previous box and diagnostics release their reader before the mat claims the port.
fn rachok_factory(ports: SelectedPorts, equipment: SharedEquipment) -> HardwareFactory {
    Box::new(
        move |journal: Option<&Journal>| -> Box<dyn HardwareDevice> {
            equipment::lock(&equipment).claim_hardware();
            let ports = Box::new(ports.clone());
            let device = match journal {
                Some(journal) => RachokDevice::resume_from(ports, journal),
                None => RachokDevice::start_with(ports, None),
            };
            Box::new(Rachok {
                device,
                equipment: equipment.clone(),
            })
        },
    )
}

/// The device the mat starts with (spec 6.1). `Auto` is the box when its port is there, and in a
/// real tournament always: the emulator only ever stands in for it in a training tournament.
pub fn starting_device(choice: DeviceChoice, training: bool, port_present: bool) -> DeviceKind {
    match choice {
        DeviceChoice::Hardware => DeviceKind::Hardware,
        DeviceChoice::Emulator => DeviceKind::Emulator,
        DeviceChoice::Manual => DeviceKind::Manual,
        DeviceChoice::Auto if training && !port_present => DeviceKind::Emulator,
        DeviceChoice::Auto => DeviceKind::Hardware,
    }
}

/// A refused command as the UI gets it: `kind` is the `MatError` variant's name, so the screen
/// tells `NeedsConfirmation`, `JournalBehind` (a warning: the result is saved) and `BoutRunning`
/// apart without reading words. Two kinds are the shell's own: `BadCommand`, a command that is
/// not understood, and `NotOpen`, no tournament open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub kind: String,
    pub message: String,
}

impl CommandError {
    pub fn new(kind: &str, message: &str) -> CommandError {
        CommandError {
            kind: kind.to_string(),
            message: sanitize_ui_message(message),
        }
    }
}

/// The variant sent to the UI. Manual edits keep their specific refusal so the UI can translate it.
pub fn error_kind(e: &MatError) -> String {
    let debug = match e {
        MatError::Edit(edit) => format!("{edit:?}"),
        _ => format!("{e:?}"),
    };
    debug
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default()
        .to_string()
}

impl From<MatError> for CommandError {
    fn from(e: MatError) -> CommandError {
        CommandError::new(&error_kind(&e), &e.to_string())
    }
}

/// What the UI sent, read here so that a bad command is a clean error and not the bridge's.
pub fn parse_command(json: serde_json::Value) -> Result<MatCommand, CommandError> {
    let cmd = serde_json::from_value(json).map_err(|e| {
        CommandError::new("BadCommand", &format!("the command is not understood: {e}"))
    })?;
    // Only synchronous local callers can omit the target. An IPC request can arrive late.
    match cmd {
        MatCommand::AwardVictory { target: None, .. }
        | MatCommand::ConfirmResult { target: None, .. }
        | MatCommand::UndoResult { target: None, .. }
        | MatCommand::UndoResult { scope: None, .. } => Err(MatError::StaleTarget.into()),
        _ => Ok(cmd),
    }
}

/// The bouts' journals sit beside the tournament file, in a folder named after it.
pub fn journals_dir(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push(".journals");
    PathBuf::from(name)
}

/// A tournament's file, SQLite's `-wal` and `-shm` beside it, and its journals: for a training
/// tournament started again. A file that is not there is no failure.
pub fn remove_tournament(db: &Path) -> std::io::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        match std::fs::remove_file(PathBuf::from(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    match std::fs::remove_dir_all(journals_dir(db)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Why the last tournament was not opened at startup, for the start screen. The reason's own
/// text goes to the log only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum StartupNotice {
    LastTournamentMissing {
        path: PathBuf,
    },
    /// Another program holds the file.
    LastTournamentLocked {
        path: PathBuf,
    },
    LastTournamentUnreadable {
        path: PathBuf,
    },
}

fn is_locked(e: &champ_store::StoreError) -> bool {
    use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked};
    matches!(
        e,
        champ_store::StoreError::Sqlite(rusqlite::Error::SqliteFailure(f, _))
            if matches!(f.code, DatabaseBusy | DatabaseLocked)
    )
}

/// Tries the tournament file once before the mat is opened on it: a file that is gone, held by
/// another program or unreadable leaves no mat open.
pub fn probe(db: &Path) -> Result<(), StartupNotice> {
    let path = db.to_path_buf();
    if !db.exists() {
        tracing::warn!("the last tournament is gone: {}", db.display());
        return Err(StartupNotice::LastTournamentMissing { path });
    }
    match Store::open(db) {
        Ok(store) => {
            drop(store);
            Ok(())
        }
        Err(e) => {
            tracing::warn!(
                "the last tournament cannot be opened ({}): {e}",
                db.display()
            );
            Err(if is_locked(&e) {
                StartupNotice::LastTournamentLocked { path }
            } else {
                StartupNotice::LastTournamentUnreadable { path }
            })
        }
    }
}

/// Where a mat's tournament is and how it starts.
#[derive(Debug, Clone)]
pub struct MatPlace {
    pub db: PathBuf,
    pub queue_mat: Option<u16>,
    pub training: bool,
    pub device: DeviceChoice,
}

fn setup_error(e: champ_bout::SetupError) -> MatError {
    MatError::Setup(SetupMapError::Setup(e))
}

/// The kind of the factory's last failure, for the sink's `unavailable`, which gets only text.
type LastFault = Arc<Mutex<Option<String>>>;

fn open_session(
    place: &MatPlace,
    journals: &Path,
    ports: &SelectedPorts,
    equipment: &SharedEquipment,
) -> Result<MatSession, MatError> {
    let store = Store::open(&place.db)?;
    let mut hardware = rachok_factory(ports.clone(), equipment.clone());
    let setup = BoutSetup::sparring(ROUND_PRESETS[0]);
    let slot = match starting_device(place.device, place.training, !ports.candidates().is_empty()) {
        DeviceKind::Hardware => DeviceSlot::Hardware(hardware(None)),
        DeviceKind::Emulator => {
            let mut emulator = Emulator::new(setup).map_err(setup_error)?;
            emulator.power_on(Ticks(0));
            DeviceSlot::Emulator(emulator)
        }
        DeviceKind::Manual => DeviceSlot::Manual(ManualDevice::new(setup).map_err(setup_error)?),
    };
    MatSession::open_on_mat(
        store,
        journals.to_path_buf(),
        slot,
        hardware,
        SystemClock.now(),
        place.queue_mat,
    )
    .and_then(|session| {
        let session = session.with_explicit_hardware_tul();
        if place.training || place.db.with_extension("mat").is_file() {
            return Ok(session);
        }
        let path = place.db.clone();
        let mut session = session.with_remote_owner(move |mat| crate::lan::was_shared(&path, mat));
        session.handle(MatCommand::Refresh, SystemClock.now())?;
        Ok(session)
    })
}

/// Opens the store, the device and the session; called again by the worker after a fault.
fn session_factory(
    place: MatPlace,
    fault: LastFault,
    ports: SelectedPorts,
    equipment: SharedEquipment,
) -> SessionFactory {
    let journals = journals_dir(&place.db);
    Box::new(move || {
        open_session(&place, &journals, &ports, &equipment).inspect_err(|e| {
            *fault.lock().unwrap_or_else(PoisonError::into_inner) = Some(error_kind(e));
        })
    })
}

/// What the operator's screen is told when the mat cannot be opened: the kind of the reason, for
/// its words. The reason's text goes to the log only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatUnavailable {
    pub kind: String,
}

/// The worker's output: views to their windows, cues to the player, faults to the log and to the
/// operator. Nothing here waits.
pub struct ShellSink {
    app: AppHandle,
    /// Empty until the player has started: the mat does not wait for it.
    sound: SoundSlot,
    fault: LastFault,
    equipment: SharedEquipment,
    phone_remotes: Arc<PhoneRemotes>,
    /// The last reason the mat could not be opened, so the log gets it once and not every try.
    last_unavailable: Mutex<Option<String>>,
}

impl ViewSink for ShellSink {
    fn paired_views(&self, operator: &OperatorView, board: &BoardView) {
        self.phone_remotes.observe_views(operator, board);
    }
    fn operator(&self, v: &OperatorView) {
        *self
            .last_unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        {
            let mut equipment = equipment::lock(&self.equipment);
            if v.device.kind != DeviceKind::Hardware {
                equipment.release_hardware();
            }
            if equipment.set_bout_on_board(v.bout.as_ref().is_some_and(|b| b.on_board)) {
                emit_board(&self.app, equipment.presentation());
            }
        }
        if let Err(e) = self.app.emit_to(MAIN_LABEL, OPERATOR_EVENT, v) {
            tracing::warn!("the operator's view was not sent: {e}");
        }
    }
    fn board(&self, v: &BoardView) {
        let mut equipment = equipment::lock(&self.equipment);
        equipment.set_live_board(v);
        if !equipment.has_picture() {
            emit_board(&self.app, v);
        }
    }
    fn sound(&self, c: SoundCue) {
        if let Some(player) = self.sound.get() {
            player.play(c);
        }
    }
    fn panicked(&self, text: &str) {
        let text = sanitize_ui_message(text);
        tracing::error!("the mat stopped on a fault and is opened again from its journal: {text}");
        {
            let mut equipment = equipment::lock(&self.equipment);
            equipment.release_hardware();
            if equipment.set_bout_on_board(true) {
                emit_board(&self.app, equipment.presentation());
            }
        }
        let _ = self.app.emit_to(MAIN_LABEL, PANIC_EVENT, ());
    }
    fn unavailable(&self, text: &str) {
        let text = sanitize_ui_message(text);
        let kind = self
            .fault
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_else(|| "Unknown".into());
        let mut last = self
            .last_unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.as_deref() != Some(text.as_str()) {
            tracing::warn!("the mat cannot be opened ({kind}), it is tried again: {text}");
            *last = Some(text);
        }
        drop(last);
        let _ = self
            .app
            .emit_to(MAIN_LABEL, UNAVAILABLE_EVENT, MatUnavailable { kind });
    }
}

pub(crate) fn emit_board(app: &AppHandle, view: impl Serialize + Clone) {
    if let Err(e) = app.emit_to(BOARD_LABEL, BOARD_EVENT, view) {
        tracing::warn!("the board's view was not sent: {e}");
    }
}

/// The tournament file and its write-ahead log as last seen: a write from outside changes it.
pub fn file_stamp(db: &Path) -> Vec<Option<(SystemTime, u64)>> {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    [db.to_path_buf(), PathBuf::from(wal)]
        .iter()
        .map(|p| {
            let meta = std::fs::metadata(p).ok()?;
            Some((meta.modified().ok()?, meta.len()))
        })
        .collect()
}

/// The longest a dropped mat waits for a command that holds its worker.
const DROP_WAIT_MS: u64 = 2 * champ_mat::COMMAND_TIMEOUT_MS;

/// The longest the program waits at exit for the mat to close: a dropped mat waits up to
/// `DROP_WAIT_MS` for a running command, then joins its worker.
pub const EXIT_WAIT: Duration = Duration::from_millis(DROP_WAIT_MS + 1_000);

/// Drops `value` on a thread of its own and waits for it at most `wait`; true when it is gone in
/// time. At exit the main thread, which runs the windows, must not hang on a mat that does not
/// close.
pub fn drop_within<T: Send + 'static>(value: T, wait: Duration) -> bool {
    let (done, closed) = mpsc::channel::<()>();
    let spawned = std::thread::Builder::new()
        .name("close-mat".into())
        .spawn(move || {
            drop(value);
            let _ = done.send(());
        });
    match spawned {
        Ok(_) => closed.recv_timeout(wait).is_ok(),
        Err(e) => {
            tracing::warn!("cannot close the mat on a thread of its own: {e}");
            false
        }
    }
}

/// The mat that is open: its worker and the watch on its file. Dropped, the watch stops first,
/// then the worker is stopped and joined, which releases the box's port.
pub struct OpenMat {
    stop_watch: Option<Sender<()>>,
    watch: Option<JoinHandle<()>>,
    handle: Option<Arc<MatHandle>>,
    pub place: MatPlace,
}

impl OpenMat {
    pub(crate) fn open(
        app: AppHandle,
        sound: SoundSlot,
        place: MatPlace,
        ports: SelectedPorts,
        equipment: SharedEquipment,
        phone_remotes: Arc<PhoneRemotes>,
    ) -> OpenMat {
        tracing::info!("opening the mat on {}", place.db.display());
        let fault = LastFault::default();
        let sink = ShellSink {
            app,
            sound,
            fault: fault.clone(),
            equipment: equipment.clone(),
            phone_remotes,
            last_unavailable: Mutex::new(None),
        };
        let handle = Arc::new(MatHandle::spawn(
            session_factory(place.clone(), fault, ports, equipment),
            Box::new(sink),
            Box::new(SystemClock),
        ));
        let (stop_watch, stopped) = mpsc::channel::<()>();
        let weak: Weak<MatHandle> = Arc::downgrade(&handle);
        let db = place.db.clone();
        let watch = std::thread::Builder::new()
            .name("tournament-file-watch".into())
            .spawn(move || {
                let mut seen = file_stamp(&db);
                loop {
                    match stopped.recv_timeout(Duration::from_millis(FILE_CHECK_MS)) {
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
                    }
                    let now = file_stamp(&db);
                    if now == seen {
                        continue;
                    }
                    seen = now;
                    let Some(handle) = weak.upgrade() else {
                        return;
                    };
                    if let Err(e) = handle.command(MatCommand::Refresh) {
                        tracing::warn!("the screens were not read again: {e}");
                    }
                }
            })
            .inspect_err(|e| tracing::error!("cannot watch the tournament file: {e}"))
            .ok();
        OpenMat {
            stop_watch: Some(stop_watch),
            watch,
            handle: Some(handle),
            place,
        }
    }

    /// For one command; a clone lives only while it runs.
    pub fn handle(&self) -> Option<Arc<MatHandle>> {
        self.handle.clone()
    }
}

impl Drop for OpenMat {
    fn drop(&mut self) {
        drop(self.stop_watch.take());
        if let Some(watch) = self.watch.take() {
            let _ = watch.join();
        }
        let Some(mut handle) = self.handle.take() else {
            return;
        };
        // A command running holds a clone for at most `COMMAND_TIMEOUT_MS`: wait for it, so the
        // worker is stopped and joined here and not later on that command's thread.
        let began = Instant::now();
        loop {
            match Arc::try_unwrap(handle) {
                Ok(mat) => {
                    drop(mat);
                    tracing::info!("the mat is closed");
                    return;
                }
                Err(shared) if began.elapsed() < Duration::from_millis(DROP_WAIT_MS) => {
                    handle = shared;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => {
                    tracing::warn!("a command still holds the mat: it closes when that ends");
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_dropped_off_the_thread_is_waited_for_a_bounded_time() {
        struct Slow(Duration);
        impl Drop for Slow {
            fn drop(&mut self) {
                std::thread::sleep(self.0);
            }
        }
        assert!(drop_within(Slow(Duration::ZERO), Duration::from_secs(2)));
        let began = Instant::now();
        assert!(!drop_within(
            Slow(Duration::from_secs(5)),
            Duration::from_millis(100)
        ));
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn manual_edit_refusal_has_specific_kind() {
        let error = CommandError::from(MatError::Edit(champ_bout::EditError::TimerIsTheStage));
        assert_eq!(error.kind, "TimerIsTheStage");
    }

    #[test]
    fn simulated_press_never_reaches_the_journal() {
        use crate::equipment::{EquipmentState, PresentedBoard};
        use champ_bout::{JudgeId, UnixMillis};
        use champ_mat::{create_training_tournament, Lang};

        let dir = tempfile::tempdir().unwrap();
        let store =
            create_training_tournament(&dir.path().join("training.db"), Lang::Ru, 2026).unwrap();
        let mut emulator = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        emulator.power_on(Ticks(0));
        let mut session = MatSession::open(
            store,
            dir.path().join("journals"),
            DeviceSlot::Emulator(emulator),
            Box::new(|_| unreachable!("this test uses the emulator")),
            UnixMillis(1),
        )
        .unwrap();
        let mut equipment = EquipmentState::default();
        let judge = JudgeId::ALL[2];

        equipment.simulate(judge).unwrap();
        assert!(matches!(
            equipment.presentation(),
            Some(PresentedBoard::Equipment(ref picture)) if picture.judge == Some(judge)
        ));
        assert!(session.journal().is_none());

        session
            .handle(MatCommand::ShowOnBoard, UnixMillis(2))
            .unwrap();
        let on_board = session
            .operator_view()
            .bout
            .is_some_and(|bout| bout.on_board);
        assert!(on_board);
        let path = session.journal_path().unwrap();
        let before = std::fs::read(path).unwrap();
        assert!(!before.is_empty());
        assert!(equipment.set_bout_on_board(on_board));
        assert!(equipment.simulate(judge).is_err());
        assert!(!matches!(
            equipment.presentation(),
            Some(PresentedBoard::Equipment(_))
        ));
        assert_eq!(std::fs::read(path).unwrap(), before);
    }

    #[test]
    fn bad_command_json_is_a_clean_error() {
        for bad in [
            serde_json::json!({"NoSuchCommand": {}}),
            serde_json::json!({"SelectBout": {"division": "x"}}),
            serde_json::json!(42),
            serde_json::json!(null),
        ] {
            let e = parse_command(bad).unwrap_err();
            assert_eq!(e.kind, "BadCommand");
            assert!(
                e.message.starts_with("the command is not understood"),
                "{e:?}"
            );
            assert!(!e.message.contains('\n'));
        }
        assert_eq!(
            parse_command(serde_json::json!("Refresh")),
            Ok(MatCommand::Refresh)
        );
        for unbound in [
            serde_json::json!({"UndoResult": {"confirmed": true}}),
            serde_json::json!({"UndoResult": {"confirmed": true, "scope":"LastConfirmed"}}),
            serde_json::json!({"AwardVictory": {"winner":"Red", "by":"NoShow"}}),
            serde_json::json!({"ConfirmResult": {"winner":"Red", "by":"Votes"}}),
        ] {
            assert_eq!(parse_command(unbound), Err(MatError::StaleTarget.into()));
        }
    }
    #[test]
    fn mat_errors_reach_the_ui_by_kind() {
        let cases = [
            (MatError::NeedsConfirmation, "NeedsConfirmation"),
            (MatError::JournalBehind, "JournalBehind"),
            (MatError::BoutRunning, "BoutRunning"),
            (
                MatError::UnknownFighter("Выдумкин\nИлья".into()),
                "UnknownFighter",
            ),
            (MatError::Device(DeviceError::Unsupported), "Device"),
            (MatError::Journal(std::io::Error::other("disk")), "Journal"),
        ];
        for (e, kind) in cases {
            let text = e.to_string();
            let out = CommandError::from(e);
            assert_eq!(out.kind, kind);
            assert_eq!(out.message, sanitize_ui_message(&text));
            assert!(!out.message.contains('\n'));
        }
        let json = serde_json::to_value(CommandError::from(MatError::JournalBehind)).unwrap();
        assert_eq!(json["kind"], "JournalBehind");
        assert!(json["message"].as_str().unwrap().contains("saved"));
    }
    #[test]
    fn a_missing_last_tournament_is_a_notice() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("gone.champ");
        assert_eq!(
            probe(&db),
            Err(StartupNotice::LastTournamentMissing { path: db.clone() })
        );
    }
    #[test]
    fn a_locked_last_tournament_is_a_notice() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("held.champ");
        drop(Store::open(&db).unwrap());
        assert_eq!(probe(&db), Ok(()));
        // Another program holds the file with an exclusive lock and a write under way.
        let other = rusqlite::Connection::open(&db).unwrap();
        other
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
            .unwrap();
        assert_eq!(
            probe(&db),
            Err(StartupNotice::LastTournamentLocked { path: db.clone() })
        );
        drop(other);
        assert_eq!(probe(&db), Ok(()));
    }
    #[test]
    fn an_unreadable_last_tournament_is_a_notice() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("junk.champ");
        std::fs::write(&db, vec![0x5a; 4096]).unwrap();
        assert_eq!(
            probe(&db),
            Err(StartupNotice::LastTournamentUnreadable { path: db.clone() })
        );
    }
    #[test]
    fn notices_reach_the_ui_by_kind() {
        let json = serde_json::to_value(StartupNotice::LastTournamentLocked {
            path: PathBuf::from("C:/t.champ"),
        })
        .unwrap();
        assert_eq!(json["kind"], "LastTournamentLocked");
        assert_eq!(json["path"], "C:/t.champ");
        let json = serde_json::to_value(MatUnavailable {
            kind: error_kind(&MatError::Store(champ_store::StoreError::NotFound(
                "x".into(),
            ))),
        })
        .unwrap();
        assert_eq!(json, serde_json::json!({"kind": "Store"}));
    }
    #[test]
    fn a_training_started_again_leaves_nothing_of_the_old_one() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("training.champ");
        drop(Store::open(&db).unwrap());
        std::fs::create_dir_all(journals_dir(&db)).unwrap();
        std::fs::write(journals_dir(&db).join("1.journal"), b"x").unwrap();
        remove_tournament(&db).unwrap();
        assert!(!db.exists());
        assert!(!journals_dir(&db).exists());
        // Nothing there is no failure.
        remove_tournament(&db).unwrap();
    }
    #[test]
    fn auto_never_takes_the_emulator_in_a_real_tournament() {
        use DeviceChoice::*;
        assert_eq!(starting_device(Auto, false, false), DeviceKind::Hardware);
        assert_eq!(starting_device(Auto, false, true), DeviceKind::Hardware);
        assert_eq!(starting_device(Auto, true, true), DeviceKind::Hardware);
        assert_eq!(starting_device(Auto, true, false), DeviceKind::Emulator);
        assert_eq!(starting_device(Emulator, false, true), DeviceKind::Emulator);
        assert_eq!(starting_device(Hardware, true, false), DeviceKind::Hardware);
        assert_eq!(starting_device(Manual, true, true), DeviceKind::Manual);
    }
    #[test]
    fn journals_sit_beside_the_tournament() {
        let db = Path::new("C:/Турниры/кубок.champ");
        assert_eq!(
            journals_dir(db),
            PathBuf::from("C:/Турниры/кубок.champ.journals")
        );
    }
    #[test]
    fn a_write_changes_the_file_stamp() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("t.champ");
        let before = file_stamp(&db);
        assert_eq!(before, vec![None, None]);
        std::fs::write(&db, b"x").unwrap();
        let after = file_stamp(&db);
        assert_ne!(before, after);
        std::fs::write(&db, b"xy").unwrap();
        assert_ne!(after, file_stamp(&db));
    }
}
