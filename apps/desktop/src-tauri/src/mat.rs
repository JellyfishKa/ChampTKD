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
use std::time::{Duration, SystemTime};

use champ_bout::{
    BoutSetup, Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, DeviceKind,
    Emulator, Journal, JudgingDevice, ManualDevice, SoundCue, Ticks, ROUND_PRESETS,
};
use champ_mat::{
    BoardView, Clock, DeviceChoice, DeviceSlot, HardwareDevice, HardwareFactory, LinkLine,
    MatCommand, MatError, MatHandle, MatSession, OperatorView, SessionFactory, SetupMapError,
    SystemClock, ViewSink,
};
use champ_rachok::{LinkStatus, Ports, RachokDevice, SerialPorts};
use champ_store::Store;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::board_window::{MonitorInfo, BOARD_LABEL};
use crate::commands::sanitize_ui_message;
use crate::sound::SoundPlayer;

pub const MAIN_LABEL: &str = "main";
pub const OPERATOR_EVENT: &str = "mat-operator";
pub const BOARD_EVENT: &str = "mat-board";
/// The session stopped on a fault and is opened again from its journal.
pub const PANIC_EVENT: &str = "mat-panic";
/// The mat cannot be opened; the worker tries again by itself.
pub const UNAVAILABLE_EVENT: &str = "mat-unavailable";
/// How often the tournament file is looked at for a change from outside.
pub const FILE_CHECK_MS: u64 = 3_000;

/// The «Рачок» box as the mat sees it.
pub struct Rachok(pub RachokDevice);

impl JudgingDevice for Rachok {
    fn info(&self) -> DeviceInfo {
        self.0.info()
    }
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }
    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
        self.0.command(cmd)
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        self.0.poll()
    }
}

impl HardwareDevice for Rachok {
    fn link_line(&self) -> LinkLine {
        link_line(self.0.link_status())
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

/// Opens the box: from the journal of the bout on the board when there is one, else afresh. Only
/// this opens the port. The session drops the box it holds before it calls (`open_hardware`), and
/// the worker drops a session before it opens the next, so the port is never open twice at once.
pub fn rachok_factory() -> HardwareFactory {
    Box::new(|journal: Option<&Journal>| -> Box<dyn HardwareDevice> {
        let device = match journal {
            Some(journal) => RachokDevice::resume_from(Box::new(SerialPorts), journal),
            None => RachokDevice::start(),
        };
        Box::new(Rachok(device))
    })
}

/// A FTDI port is there: the box's USB cable is plugged in.
pub fn box_port_present() -> bool {
    !SerialPorts.candidates().is_empty()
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

impl From<MatError> for CommandError {
    fn from(e: MatError) -> CommandError {
        // The variant's name is where its derived `Debug` text ends its first word.
        let debug = format!("{e:?}");
        let kind = debug
            .split(|c: char| !c.is_alphanumeric())
            .next()
            .unwrap_or_default();
        CommandError::new(kind, &e.to_string())
    }
}

/// What the UI sent, read here so that a bad command is a clean error and not the bridge's.
pub fn parse_command(json: serde_json::Value) -> Result<MatCommand, CommandError> {
    serde_json::from_value(json).map_err(|e| {
        CommandError::new("BadCommand", &format!("the command is not understood: {e}"))
    })
}

/// The bouts' journals sit beside the tournament file, in a folder named after it.
pub fn journals_dir(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push(".journals");
    PathBuf::from(name)
}

/// Where a mat's tournament is and how it starts.
#[derive(Debug, Clone)]
pub struct MatPlace {
    pub db: PathBuf,
    pub training: bool,
    pub device: DeviceChoice,
}

fn setup_error(e: champ_bout::SetupError) -> MatError {
    MatError::Setup(SetupMapError::Setup(e))
}

/// Opens the store, the device and the session; called again by the worker after a fault.
pub fn session_factory(place: MatPlace) -> SessionFactory {
    let journals = journals_dir(&place.db);
    Box::new(move || {
        let store = Store::open(&place.db)?;
        let mut hardware = rachok_factory();
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]);
        let slot = match starting_device(place.device, place.training, box_port_present()) {
            DeviceKind::Hardware => DeviceSlot::Hardware(hardware(None)),
            DeviceKind::Emulator => {
                let mut emulator = Emulator::new(setup).map_err(setup_error)?;
                emulator.power_on(Ticks(0));
                DeviceSlot::Emulator(emulator)
            }
            DeviceKind::Manual => {
                DeviceSlot::Manual(ManualDevice::new(setup).map_err(setup_error)?)
            }
        };
        MatSession::open(store, journals.clone(), slot, hardware, SystemClock.now())
    })
}

/// The worker's output: views to their windows, cues to the player, faults to the log and to the
/// operator. Nothing here waits.
pub struct ShellSink {
    app: AppHandle,
    sound: Arc<SoundPlayer>,
    /// The last reason the mat could not be opened, so the log gets it once and not every try.
    last_unavailable: Mutex<Option<String>>,
}

impl ShellSink {
    pub fn new(app: AppHandle, sound: Arc<SoundPlayer>) -> ShellSink {
        ShellSink {
            app,
            sound,
            last_unavailable: Mutex::new(None),
        }
    }
}

impl ViewSink for ShellSink {
    fn operator(&self, v: &OperatorView) {
        *self
            .last_unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        if let Err(e) = self.app.emit_to(MAIN_LABEL, OPERATOR_EVENT, v) {
            tracing::warn!("the operator's view was not sent: {e}");
        }
    }
    fn board(&self, v: &BoardView) {
        if let Err(e) = self.app.emit_to(BOARD_LABEL, BOARD_EVENT, v) {
            tracing::warn!("the board's view was not sent: {e}");
        }
    }
    fn sound(&self, c: SoundCue) {
        self.sound.play(c);
    }
    fn panicked(&self, text: &str) {
        let text = sanitize_ui_message(text);
        tracing::error!("the mat stopped on a fault and is opened again from its journal: {text}");
        let _ = self.app.emit_to(MAIN_LABEL, PANIC_EVENT, text);
    }
    fn unavailable(&self, text: &str) {
        let text = sanitize_ui_message(text);
        let mut last = self
            .last_unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.as_deref() != Some(text.as_str()) {
            tracing::warn!("the mat cannot be opened, it is tried again: {text}");
            *last = Some(text.clone());
        }
        drop(last);
        let _ = self.app.emit_to(MAIN_LABEL, UNAVAILABLE_EVENT, text);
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

/// The mat that is open: its worker and the watch on its file. Dropped, the watch stops first and
/// then the worker, which releases the box's port.
pub struct OpenMat {
    stop_watch: Option<Sender<()>>,
    watch: Option<JoinHandle<()>>,
    handle: Arc<MatHandle>,
    pub place: MatPlace,
}

impl OpenMat {
    pub fn open(app: AppHandle, sound: Arc<SoundPlayer>, place: MatPlace) -> OpenMat {
        tracing::info!("opening the mat on {}", place.db.display());
        let handle = Arc::new(MatHandle::spawn(
            session_factory(place.clone()),
            Box::new(ShellSink::new(app, sound)),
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
            handle,
            place,
        }
    }

    pub fn handle(&self) -> Arc<MatHandle> {
        self.handle.clone()
    }
}

impl Drop for OpenMat {
    fn drop(&mut self) {
        drop(self.stop_watch.take());
        if let Some(watch) = self.watch.take() {
            let _ = watch.join();
        }
        tracing::info!("closing the mat");
    }
}

/// The equipment check's picture of the box, the sound and the board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EquipmentStatus {
    pub device: Option<DeviceKind>,
    /// `None` for the emulator and manual entry, and while no mat is open.
    pub link: Option<LinkLine>,
    pub sound: bool,
    pub monitors: Vec<MonitorInfo>,
    pub board_on: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            parse_command(serde_json::json!({"UndoResult": {"confirmed": true}})),
            Ok(MatCommand::UndoResult { confirmed: true })
        );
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
