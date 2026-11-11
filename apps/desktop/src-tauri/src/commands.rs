//! Tauri commands. Logic lives in plain functions and methods so it can be
//! tested without a running app. Every command runs off the main thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use champ_bout::{DeviceKind, JudgeId, SoundCue};
use champ_core::{BoutKey, DivisionId};
use champ_mat::views::{CallSheetView, ProtocolView};
use champ_mat::{Clock, Lang, LinkLine, MatCommand, MatHandle, OperatorView, SystemClock};
use champ_rachok::serial::{port_names, SelectedPorts};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::board_window::{self, BoardControl, MonitorInfo, BOARD_LABEL, MAIN_LABEL};
use crate::equipment::{self, EquipmentStatus, PortInventory, PresentedBoard, SharedEquipment};
use crate::mat::{self, CommandError, MatPlace, OpenMat, StartupNotice};
use crate::paths;
use crate::settings::{self, BoardSettings, Language, Settings};
use crate::sound::{SoundPlayer, SoundSlot};

/// Longest UI-supplied log message, in characters.
pub const UI_LOG_MAX_CHARS: usize = 2000;
/// The longest the start screen waits for the last tournament to open.
const STARTUP_WAIT_MS: u64 = 10_000;
/// The startup's work is done: `tournament_open` has its final answer.
pub const STATUS_EVENT: &str = "tournament-status";
/// The language or the animations changed: the hall's board takes them at once.
pub const BOARD_SETTINGS_EVENT: &str = "board-settings";

/// Every command the shell answers, as `build.rs` declares them to the app manifest. A test holds
/// this, `build.rs`, `main.rs` and the capabilities to one another.
pub const COMMANDS: &[&str] = &[
    "get_settings",
    "get_board_settings",
    "set_language",
    "log_ui_error",
    "app_version",
    "tournament_open",
    "start_training_tournament",
    "mat_command",
    "get_operator_view",
    "get_call_sheet",
    "get_bout_protocol",
    "get_board_view",
    "list_monitors",
    "choose_board_monitor",
    "show_board_preview",
    "equipment_status",
    "set_equipment_picture",
    "simulate_handset",
    "set_port_override",
    "finish_equipment_check",
    "test_sound",
];

/// Commands for the hall's board only: the operator's window has their wider forms.
pub const BOARD_ONLY: &[&str] = &["get_board_settings"];

/// Shared application state: the settings, the open mat, the sound player and the board.
pub struct AppState {
    dir: PathBuf,
    data_dir: PathBuf,
    settings: Mutex<Settings>,
    mat: Mutex<Option<OpenMat>>,
    /// Why the last tournament was not opened at startup.
    notice: Mutex<Option<StartupNotice>>,
    /// Started after the last tournament is opened: the mat never waits on the audio output.
    sound: SoundSlot,
    board: Arc<BoardControl>,
    equipment: SharedEquipment,
    /// The port or test picture cannot be changed in the middle of a mat command.
    mat_actions: Mutex<()>,
    ports: SelectedPorts,
    port_inventory: Mutex<PortInventory>,
    /// The startup's own work is done: the last tournament is open, or it is not and `notice`
    /// says why.
    started: (Mutex<bool>, Condvar),
    /// The question before closing is on screen.
    asking_to_close: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock still holds a valid value; keep serving it.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the start screen asks of the shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TournamentStatus {
    pub open: bool,
    pub notice: Option<StartupNotice>,
    /// A training tournament is on file: «Начать заново» makes a new one in its place.
    pub training_exists: bool,
}

impl AppState {
    /// `dir` holds the settings and the sound overrides; `data_dir` the training tournament.
    pub fn new(dir: PathBuf, data_dir: PathBuf, settings: Settings) -> Self {
        AppState {
            dir,
            data_dir,
            board: Arc::new(BoardControl::new(settings.board_monitor.clone())),
            ports: SelectedPorts::new(settings.port_override.clone()),
            equipment: SharedEquipment::default(),
            mat_actions: Mutex::default(),
            port_inventory: Mutex::default(),
            settings: Mutex::new(settings),
            mat: Mutex::new(None),
            notice: Mutex::new(None),
            sound: SoundSlot::default(),
            started: (Mutex::new(false), Condvar::new()),
            asking_to_close: AtomicBool::new(false),
        }
    }

    /// The startup's work: the last tournament when it can be opened, then the sound player,
    /// which may wait on the audio output (`sound::OPEN_WAIT`). Not on the main thread.
    pub fn start(&self, app: AppHandle) {
        if let Some(db) = self.current().last_tournament {
            match mat::probe(&db) {
                Ok(()) => self.open_in(&mut lock(&self.mat), app.clone(), db),
                Err(notice) => *lock(&self.notice) = Some(notice),
            }
        }
        *lock(&self.started.0) = true;
        self.started.1.notify_all();
        // A window that asked before the wait ran out asks again.
        if let Err(e) = app.emit_to(MAIN_LABEL, STATUS_EVENT, ()) {
            tracing::warn!("the start screen was not told the startup is done: {e}");
        }
        self.start_sound();
    }

    /// Waits a while for `start`, so a window that has just loaded does not take a tournament
    /// that is still opening for none.
    fn wait_started(&self) {
        let guard = lock(&self.started.0);
        let _ = self.started.1.wait_timeout_while(
            guard,
            Duration::from_millis(STARTUP_WAIT_MS),
            |started| !*started,
        );
    }

    pub fn status(&self) -> TournamentStatus {
        TournamentStatus {
            open: self.mat_is_open(),
            notice: lock(&self.notice).clone(),
            training_exists: paths::training_file(&self.data_dir).exists(),
        }
    }

    /// True when the question before closing may be asked; false while it is on screen already.
    pub fn begin_close(&self) -> bool {
        !self.asking_to_close.swap(true, Ordering::SeqCst)
    }

    /// The operator chose to stay.
    pub fn close_cancelled(&self) {
        self.asking_to_close.store(false, Ordering::SeqCst);
    }

    /// Current settings.
    pub fn current(&self) -> Settings {
        lock(&self.settings).clone()
    }

    /// Changes the settings and persists them. The in-memory settings are
    /// updated and saved under one lock, never reloaded from disk, so a
    /// transient read failure cannot reset the other settings. Memory changes
    /// only when saving succeeded.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
        let mut guard = lock(&self.settings);
        let mut next = guard.clone();
        change(&mut next);
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        settings::save(&self.dir, &next).map_err(|e| e.to_string())?;
        *guard = next.clone();
        Ok(next)
    }

    pub fn set_language(&self, language: Language) -> Result<Settings, String> {
        self.update(|s| s.language = language)
    }

    pub fn board(&self) -> Arc<BoardControl> {
        self.board.clone()
    }

    /// The player, once it has started.
    pub fn sound(&self) -> Option<Arc<SoundPlayer>> {
        self.sound.get().cloned()
    }

    /// The player, started on first use. Opening the audio device may take up to
    /// `sound::OPEN_WAIT`: never call this on the main thread nor under the mat's lock.
    pub fn start_sound(&self) -> Arc<SoundPlayer> {
        self.sound
            .get_or_init(|| Arc::new(SoundPlayer::start(paths::sounds_dir(&self.dir))))
            .clone()
    }

    fn mat_handle(&self) -> Result<Arc<MatHandle>, String> {
        lock(&self.mat)
            .as_ref()
            .and_then(OpenMat::handle)
            .ok_or_else(|| "no tournament is open".to_string())
    }

    pub fn mat_is_open(&self) -> bool {
        lock(&self.mat).is_some()
    }

    /// The mat on the tournament at `db`, in place of the one in `slot`, under the caller's lock.
    fn open_in(&self, slot: &mut Option<OpenMat>, app: AppHandle, db: PathBuf) {
        let place = MatPlace {
            training: paths::is_training(&self.data_dir, &db),
            device: self.current().device,
            db,
        };
        // The old mat goes first: it holds the box's port.
        drop(slot.take());
        {
            let mut equipment = equipment::lock(&self.equipment);
            if equipment.opening_mat() {
                mat::emit_board(&app, equipment.presentation());
            }
        }
        *slot = Some(OpenMat::open(
            app,
            self.sound.clone(),
            place,
            self.ports.clone(),
            self.equipment.clone(),
        ));
    }

    /// The open mat, taken out to be dropped: at exit, before anything else, so the port is
    /// released.
    pub fn take_mat(&self) -> Option<OpenMat> {
        lock(&self.mat).take()
    }

    /// A bout is on the board: closing now leaves it unfinished.
    pub fn bout_on_board(&self) -> bool {
        self.mat_handle()
            .ok()
            .and_then(|h| h.operator_view())
            .and_then(|v| v.bout)
            .is_some_and(|b| b.on_board)
    }

    /// The training tournament, opened on the mat and remembered for the next start. There is
    /// one: it is made when there is none, and `fresh` makes a new one in place of the old.
    pub fn start_training(&self, app: AppHandle, fresh: bool) -> Result<(), CommandError> {
        let mut mat = lock(&self.mat);
        if mat.is_some() {
            return Err(CommandError::new(
                "AlreadyOpen",
                "a tournament is already open",
            ));
        }
        let db = paths::training_file(&self.data_dir);
        let failed = |e: String| CommandError::new("TrainingFailed", &e);
        if fresh {
            mat::remove_tournament(&db).map_err(|e| failed(e.to_string()))?;
        }
        if db.exists() {
            mat::probe(&db).map_err(|n| failed(format!("{n:?}")))?;
        } else {
            let seed = SystemClock.now().0;
            create_training(&db, self.current().language, seed).map_err(failed)?;
        }
        self.update(|s| s.last_tournament = Some(db.clone()))
            .map_err(|e| CommandError::new("SettingsNotSaved", &e))?;
        *lock(&self.notice) = None;
        self.open_in(&mut mat, app, db);
        Ok(())
    }
}

fn create_training(db: &Path, language: Language, seed: i64) -> Result<(), String> {
    if let Some(dir) = db.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let lang = match language {
        Language::Ru => Lang::Ru,
        Language::En => Lang::En,
    };
    let store = champ_mat::create_training_tournament(db, lang, seed.unsigned_abs())
        .map_err(|e| e.to_string())?;
    drop(store);
    tracing::info!("training tournament made at {}", db.display());
    Ok(())
}

/// One-line, bounded form of a UI-supplied message: control characters
/// (newlines included) become spaces and the text is cut to `UI_LOG_MAX_CHARS`.
pub fn sanitize_ui_message(message: &str) -> String {
    message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(UI_LOG_MAX_CHARS)
        .collect()
}

fn clean<T, E: std::fmt::Display>(r: Result<T, E>) -> Result<T, String> {
    r.map_err(|e| sanitize_ui_message(&e.to_string()))
}

#[tauri::command(async)]
pub fn get_settings(state: tauri::State<AppState>) -> Settings {
    state.current()
}

/// The hall's board reads its language and animations, and nothing else of the settings.
#[tauri::command(async)]
pub fn get_board_settings(state: tauri::State<AppState>) -> BoardSettings {
    BoardSettings::of(&state.current())
}

#[tauri::command(async)]
pub fn set_language(
    app: AppHandle,
    state: tauri::State<AppState>,
    language: Language,
) -> Result<Settings, String> {
    let saved = clean(state.set_language(language).inspect_err(|e| {
        tracing::warn!("cannot save language: {e}");
    }))?;
    if let Err(e) = app.emit_to(BOARD_LABEL, BOARD_SETTINGS_EVENT, BoardSettings::of(&saved)) {
        tracing::warn!("the board was not told the new language: {e}");
    }
    Ok(saved)
}

/// Lets the UI put its errors into the log file.
#[tauri::command(async)]
pub fn log_ui_error(message: String) {
    tracing::warn!(target: "ui", "{}", sanitize_ui_message(&message));
}

#[tauri::command(async)]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Not open: the start screen, with the reason when the last tournament could not be opened.
#[tauri::command(async)]
pub fn tournament_open(state: tauri::State<AppState>) -> TournamentStatus {
    state.wait_started();
    state.status()
}

/// The start screen's actions in stage 3: «Начать учебный турнир», and «Начать заново» with
/// `fresh`.
#[tauri::command(async)]
pub fn start_training_tournament(
    app: AppHandle,
    state: tauri::State<AppState>,
    fresh: bool,
) -> Result<(), CommandError> {
    state.start_training(app, fresh).inspect_err(|e| {
        tracing::warn!("cannot start the training tournament: {e:?}");
    })
}

/// `cmd` is read here, so that a bad command is a clean error (`mat::parse_command`). A refusal
/// comes back with its kind (`mat::CommandError`).
#[tauri::command(async)]
pub fn mat_command(
    app: AppHandle,
    state: tauri::State<AppState>,
    cmd: serde_json::Value,
) -> Result<(), CommandError> {
    let cmd = mat::parse_command(cmd)?;
    let _action = lock(&state.mat_actions);
    let handle = state
        .mat_handle()
        .map_err(|e| CommandError::new("NotOpen", &e))?;
    let placing_bout = matches!(cmd, MatCommand::ShowOnBoard);
    if placing_bout
        || matches!(
            cmd,
            MatCommand::SwitchDevice(
                settings::DeviceChoice::Auto | settings::DeviceChoice::Hardware
            )
        )
    {
        equipment::lock(&state.equipment).stop_probe();
    }
    handle.command(cmd)?;
    if placing_bout {
        // The command may return before the coalesced operator event is sent.
        let mut equipment = equipment::lock(&state.equipment);
        if equipment.set_bout_on_board(true) {
            mat::emit_board(&app, equipment.presentation());
        }
    }
    Ok(())
}

#[tauri::command(async)]
pub fn get_operator_view(state: tauri::State<AppState>) -> Result<OperatorView, String> {
    state
        .mat_handle()?
        .operator_view()
        .ok_or_else(|| "the mat is not open yet".to_string())
}

#[tauri::command(async)]
pub fn get_call_sheet(
    state: tauri::State<AppState>,
    limit: Option<usize>,
) -> Result<CallSheetView, String> {
    state
        .mat_handle()?
        .call_sheet(limit)
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn get_bout_protocol(
    state: tauri::State<AppState>,
    division: DivisionId,
    key: BoutKey,
) -> Result<ProtocolView, String> {
    state
        .mat_handle()?
        .bout_protocol(division, key)
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn get_board_view(state: tauri::State<AppState>) -> Result<PresentedBoard, String> {
    equipment::lock(&state.equipment)
        .presentation()
        .ok_or_else(|| "the mat is not open yet".to_string())
}

#[tauri::command(async)]
pub fn list_monitors(app: AppHandle) -> Vec<MonitorInfo> {
    board_window::monitors(&app)
}

/// `None`: the first monitor that is not the main one.
#[tauri::command(async)]
pub fn choose_board_monitor(
    state: tauri::State<AppState>,
    name: Option<String>,
) -> Result<(), CommandError> {
    state
        .update(|s| s.board_monitor = name.clone())
        .map_err(|e| {
            tracing::warn!("cannot save the board's monitor: {e}");
            CommandError::new("SettingsNotSaved", &e)
        })?;
    state.board().choose(name);
    Ok(())
}

/// The board in a window on the main screen, for one screen only.
#[tauri::command(async)]
pub fn show_board_preview(app: AppHandle, state: tauri::State<AppState>, on: bool) {
    let board = state.board();
    if !on
        && board.shown_on().is_some_and(|name| {
            board_window::monitors(&app)
                .iter()
                .any(|monitor| monitor.primary && monitor.name == name)
        })
        && app
            .get_webview_window(BOARD_LABEL)
            .is_some_and(|window| window.hide().is_ok())
    {
        board.closed();
        return;
    }
    board.preview(on);
}

#[tauri::command(async)]
pub fn equipment_status(app: AppHandle, state: tauri::State<AppState>) -> EquipmentStatus {
    let (ports, no_driver) = lock(&state.port_inventory).read();
    let settings = state.current();
    let (link, active_judges, test_picture, simulation_allowed) = {
        // Serialize probe admission with ShowOnBoard, SwitchDevice, and opening a tournament.
        // The worker query sees commands that completed without a new operator view yet.
        let _action = lock(&state.mat_actions);
        // The worker is asked without the mat's lock, which every command wants meanwhile. A mat
        // opened after this look stops the reader itself: `input_link` asks `may_probe` again.
        let mat = lock(&state.mat).as_ref().map(OpenMat::handle);
        let may_probe = equipment::lock(&state.equipment).may_probe();
        let idle = may_probe
            && mat.is_none_or(|handle| {
                handle
                    .and_then(|handle| handle.idle_without_hardware().ok())
                    .unwrap_or(false)
            });
        let mut equipment = equipment::lock(&state.equipment);
        let link = equipment.input_link(&state.ports, idle);
        (
            link,
            equipment.active_judges(),
            equipment.has_picture(),
            equipment.allowed(),
        )
    };
    let driver_missing = no_driver && link == LinkLine::Searching;
    EquipmentStatus {
        link,
        driver_missing,
        sound: state.sound().is_some_and(|s| s.available()),
        monitors: board_window::monitors(&app),
        board_on: state.board().shown_on(),
        board_monitor: settings.board_monitor,
        preview_on: state.board().preview_on(),
        port_override: settings.port_override,
        ports,
        active_judges,
        test_picture,
        simulation_allowed,
    }
}

#[tauri::command(async)]
pub fn set_equipment_picture(
    app: AppHandle,
    state: tauri::State<AppState>,
    on: bool,
) -> Result<(), CommandError> {
    let _action = lock(&state.mat_actions);
    let mut equipment = equipment::lock(&state.equipment);
    equipment.set_picture(on)?;
    mat::emit_board(&app, equipment.presentation());
    Ok(())
}

/// This changes only the diagnostic picture. It has no route to the worker or a judging device.
#[tauri::command(async)]
pub fn simulate_handset(
    app: AppHandle,
    state: tauri::State<AppState>,
    judge: JudgeId,
) -> Result<(), CommandError> {
    let _action = lock(&state.mat_actions);
    let mut equipment = equipment::lock(&state.equipment);
    equipment.simulate(judge)?;
    mat::emit_board(&app, equipment.presentation());
    Ok(())
}

#[tauri::command(async)]
pub fn set_port_override(
    state: tauri::State<AppState>,
    port: Option<String>,
) -> Result<(), CommandError> {
    let available = port.as_ref().is_none_or(|name| port_names().contains(name));
    let _action = lock(&state.mat_actions);
    equipment::lock(&state.equipment).require_idle()?;
    if state.current().port_override != port {
        if !available {
            return Err(CommandError::new(
                "PortUnavailable",
                "the serial port is unavailable",
            ));
        }
        state
            .update(|s| s.port_override = port.clone())
            .map_err(|e| CommandError::new("SettingsNotSaved", &e))?;
        state.ports.select(port);
    }
    // Retrying the saved selection still reopens the reader.
    equipment::lock(&state.equipment).stop_probe();
    let hardware = state.mat_handle().ok().filter(|handle| {
        handle
            .operator_view()
            .is_some_and(|v| v.device.kind == DeviceKind::Hardware)
    });
    if let Some(handle) = hardware {
        handle
            .command(MatCommand::SwitchDevice(settings::DeviceChoice::Hardware))
            .map_err(|e| CommandError::new("PortReconnectFailed", &e.to_string()))?;
    }
    Ok(())
}

#[tauri::command(async)]
pub fn finish_equipment_check(app: AppHandle, state: tauri::State<AppState>) {
    let _action = lock(&state.mat_actions);
    let mut equipment = equipment::lock(&state.equipment);
    equipment.stop_probe();
    if equipment.has_picture() {
        // Turning off a picture is also safe after a bout starts.
        let _ = equipment.set_picture(false);
        mat::emit_board(&app, equipment.presentation());
    }
}

#[tauri::command(async)]
pub fn test_sound(state: tauri::State<AppState>, cue: SoundCue) {
    if let Some(sound) = state.sound() {
        sound.play(cue);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(dir: &std::path::Path, language: Language) -> AppState {
        AppState::new(
            dir.to_path_buf(),
            dir.to_path_buf(),
            Settings {
                language,
                ..Settings::default()
            },
        )
    }

    #[test]
    fn set_language_persists() {
        let d = tempfile::tempdir().unwrap();
        let st = state(d.path(), Language::Ru);
        let s = st.set_language(Language::En).unwrap();
        assert_eq!(s.language, Language::En);
        assert_eq!(settings::load(d.path()).language, Language::En);
        assert_eq!(st.current().language, Language::En);
    }
    #[test]
    fn set_language_uses_memory_not_a_reload_from_disk() {
        let d = tempfile::tempdir().unwrap();
        // The file on disk is unreadable as settings; a reload would reset
        // everything to defaults and rename it to .bad.
        std::fs::write(d.path().join("settings.json"), b"{broken").unwrap();
        let st = state(d.path(), Language::En);
        let s = st.set_language(Language::Ru).unwrap();
        assert_eq!(s.language, Language::Ru);
        assert!(!d.path().join("settings.json.bad").exists());
        assert_eq!(settings::load(d.path()).language, Language::Ru);
    }
    #[test]
    fn failed_save_leaves_memory_unchanged() {
        let d = tempfile::tempdir().unwrap();
        // The settings directory path is occupied by a file, so saving fails.
        let blocked = d.path().join("blocked");
        std::fs::write(&blocked, b"x").unwrap();
        let st = state(&blocked, Language::Ru);
        assert!(st.set_language(Language::En).is_err());
        assert_eq!(st.current().language, Language::Ru);
    }
    #[test]
    fn ui_message_is_one_line_and_bounded() {
        let long = format!("a\r\nb\nc{}", "x".repeat(5000));
        let out = sanitize_ui_message(&long);
        assert_eq!(out.chars().count(), UI_LOG_MAX_CHARS);
        assert!(!out.contains('\n') && !out.contains('\r'));
        assert!(out.starts_with("a  b c"));
    }
    #[test]
    fn ui_message_bound_counts_characters_not_bytes() {
        let out = sanitize_ui_message(&"ы".repeat(UI_LOG_MAX_CHARS + 10));
        assert_eq!(out.chars().count(), UI_LOG_MAX_CHARS);
    }

    /// The names inside `generate_handler![...]` in `main.rs`, and the quoted names in
    /// `build.rs`'s list.
    fn handler_names() -> Vec<String> {
        let main = include_str!("main.rs");
        let start = main.find("generate_handler![").unwrap();
        let end = start + main[start..].find(']').unwrap();
        main[start..end]
            .split("commands::")
            .skip(1)
            .map(|s| s.trim_end_matches([',', ' ', '\n', '\r']).to_string())
            .collect()
    }
    fn build_names() -> Vec<String> {
        let build = include_str!("../build.rs");
        let start = build.find("const COMMANDS").unwrap();
        let end = start + build[start..].find("];").unwrap();
        build[start..end]
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    }
    fn capability(json: &str) -> (Vec<String>, Vec<String>) {
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        let strings = |key: &str| -> Vec<String> {
            v[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p.as_str().unwrap().to_string())
                .collect()
        };
        (strings("windows"), strings("permissions"))
    }
    fn allow(command: &str) -> String {
        format!("allow-{}", command.replace('_', "-"))
    }

    #[test]
    fn every_command_is_declared_and_handled() {
        let declared: Vec<String> = COMMANDS.iter().map(|s| s.to_string()).collect();
        assert_eq!(handler_names(), declared);
        assert_eq!(build_names(), declared);
    }
    #[test]
    fn the_board_may_only_listen_and_read_its_view() {
        let (windows, permissions) = capability(include_str!("../capabilities/board.json"));
        assert_eq!(windows, ["board"]);
        let mut expected = vec![
            "core:event:allow-listen".to_string(),
            "core:event:allow-unlisten".to_string(),
            allow("get_board_view"),
            allow("get_board_settings"),
            allow("log_ui_error"),
        ];
        let mut got = permissions.clone();
        expected.sort();
        got.sort();
        assert_eq!(got, expected);
        assert!(!permissions.contains(&allow("mat_command")));
        assert!(!permissions.contains(&allow("get_settings")));
    }
    #[test]
    fn the_board_listens_for_its_settings_by_name() {
        let api = include_str!("../../ui/src/api.ts");
        assert!(api.contains(&format!("listen<BoardSettings>(\"{BOARD_SETTINGS_EVENT}\"")));
    }
    #[test]
    fn the_board_reads_only_its_language_and_animations() {
        let settings = Settings {
            language: Language::En,
            animations: false,
            board_monitor: Some("DISPLAY2".into()),
            port_override: Some("COM3".into()),
            last_tournament: Some(PathBuf::from("C:/t.champ")),
            ..Settings::default()
        };
        assert_eq!(
            serde_json::to_value(BoardSettings::of(&settings)).unwrap(),
            serde_json::json!({"language": "en", "animations": false})
        );
    }
    #[test]
    fn the_main_window_has_every_command() {
        let (windows, permissions) = capability(include_str!("../capabilities/main.json"));
        assert_eq!(windows, ["main"]);
        for command in COMMANDS.iter().filter(|c| !BOARD_ONLY.contains(c)) {
            assert!(permissions.contains(&allow(command)), "{command}");
        }
        for command in BOARD_ONLY {
            assert!(!permissions.contains(&allow(command)), "{command}");
        }
    }
}
