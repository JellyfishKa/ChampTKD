//! Tauri commands. Logic lives in plain functions and methods so it can be
//! tested without a running app. Every command runs off the main thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use champ_bout::SoundCue;
use champ_mat::{BoardView, Clock, Lang, MatHandle, OperatorView, SystemClock};
use tauri::AppHandle;

use crate::board_window::{self, BoardControl, MonitorInfo};
use crate::mat::{self, CommandError, EquipmentStatus, MatPlace, OpenMat};
use crate::paths;
use crate::settings::{self, Language, Settings};
use crate::sound::SoundPlayer;

/// Longest UI-supplied log message, in characters.
pub const UI_LOG_MAX_CHARS: usize = 2000;
/// The longest the start screen waits for the last tournament to open.
const STARTUP_WAIT_MS: u64 = 10_000;

/// Shared application state: the settings, the open mat, the sound player and the board.
pub struct AppState {
    dir: PathBuf,
    data_dir: PathBuf,
    settings: Mutex<Settings>,
    mat: Mutex<Option<OpenMat>>,
    sound: OnceLock<Arc<SoundPlayer>>,
    board: Arc<BoardControl>,
    /// The startup's own work is done: the last tournament is open, or there was none.
    started: (Mutex<bool>, Condvar),
    /// The question before closing is on screen.
    asking_to_close: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock still holds a valid value; keep serving it.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AppState {
    /// `dir` holds the settings and the sound overrides; `data_dir` the training tournaments.
    pub fn new(dir: PathBuf, data_dir: PathBuf, settings: Settings) -> Self {
        AppState {
            dir,
            data_dir,
            board: Arc::new(BoardControl::new(settings.board_monitor.clone())),
            settings: Mutex::new(settings),
            mat: Mutex::new(None),
            sound: OnceLock::new(),
            started: (Mutex::new(false), Condvar::new()),
            asking_to_close: AtomicBool::new(false),
        }
    }

    /// The startup's work: the sound player, then the last tournament when its file is there.
    /// Not on the main thread.
    pub fn start(&self, app: AppHandle) {
        self.start_sound();
        match self.current().last_tournament {
            Some(db) if db.exists() => self.open_mat(app, db),
            Some(db) => tracing::warn!("the last tournament is gone: {}", db.display()),
            None => {}
        }
        *lock(&self.started.0) = true;
        self.started.1.notify_all();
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

    /// The player, started on first use. Opening the audio device may take a while: never call
    /// this on the main thread.
    pub fn start_sound(&self) -> Arc<SoundPlayer> {
        self.sound
            .get_or_init(|| Arc::new(SoundPlayer::start(paths::sounds_dir(&self.dir))))
            .clone()
    }

    fn mat_handle(&self) -> Result<Arc<MatHandle>, String> {
        lock(&self.mat)
            .as_ref()
            .map(OpenMat::handle)
            .ok_or_else(|| "no tournament is open".to_string())
    }

    pub fn mat_is_open(&self) -> bool {
        lock(&self.mat).is_some()
    }

    /// The mat on the tournament at `db`, in place of the one open. Not on the main thread.
    pub fn open_mat(&self, app: AppHandle, db: PathBuf) {
        let place = MatPlace {
            training: paths::is_training(&self.data_dir, &db),
            device: self.current().device,
            db,
        };
        let sound = self.start_sound();
        let mut mat = lock(&self.mat);
        // The old mat goes first: it holds the box's port.
        drop(mat.take());
        *mat = Some(OpenMat::open(app, sound, place));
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

    /// A new training tournament, opened on the mat and remembered for the next start.
    pub fn start_training(&self, app: AppHandle) -> Result<(), String> {
        if self.mat_is_open() {
            return Err("a tournament is already open".into());
        }
        let now = SystemClock.now().0;
        let db = paths::training_file(&self.data_dir, now);
        create_training(&db, self.current().language, now)?;
        self.update(|s| s.last_tournament = Some(db.clone()))?;
        self.open_mat(app, db);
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

#[tauri::command(async)]
pub fn set_language(state: tauri::State<AppState>, language: Language) -> Result<Settings, String> {
    clean(state.set_language(language).inspect_err(|e| {
        tracing::warn!("cannot save language: {e}");
    }))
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

/// False shows the start screen.
#[tauri::command(async)]
pub fn tournament_open(state: tauri::State<AppState>) -> bool {
    state.wait_started();
    state.mat_is_open()
}

/// The start screen's one action in stage 3.
#[tauri::command(async)]
pub fn start_training_tournament(
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    clean(state.start_training(app).inspect_err(|e| {
        tracing::warn!("cannot start a training tournament: {e}");
    }))
}

/// `cmd` is read here, so that a bad command is a clean error (`mat::parse_command`). A refusal
/// comes back with its kind (`mat::CommandError`).
#[tauri::command(async)]
pub fn mat_command(
    state: tauri::State<AppState>,
    cmd: serde_json::Value,
) -> Result<(), CommandError> {
    let cmd = mat::parse_command(cmd)?;
    let handle = state
        .mat_handle()
        .map_err(|e| CommandError::new("NotOpen", &e))?;
    Ok(handle.command(cmd)?)
}

#[tauri::command(async)]
pub fn get_operator_view(state: tauri::State<AppState>) -> Result<OperatorView, String> {
    state
        .mat_handle()?
        .operator_view()
        .ok_or_else(|| "the mat is not open yet".to_string())
}

#[tauri::command(async)]
pub fn get_board_view(state: tauri::State<AppState>) -> Result<BoardView, String> {
    state
        .mat_handle()?
        .board_view()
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
) -> Result<(), String> {
    state.board().choose(name.clone());
    clean(state.update(|s| s.board_monitor = name).map(|_| ()))
}

/// The board in a window on the main screen, for one screen only.
#[tauri::command(async)]
pub fn show_board_preview(state: tauri::State<AppState>, on: bool) {
    state.board().preview(on);
}

#[tauri::command(async)]
pub fn equipment_status(app: AppHandle, state: tauri::State<AppState>) -> EquipmentStatus {
    let device = state
        .mat_handle()
        .ok()
        .and_then(|h| h.operator_view())
        .map(|v| v.device);
    EquipmentStatus {
        device: device.as_ref().map(|d| d.kind),
        link: device.and_then(|d| d.link),
        sound: state.sound().is_some_and(|s| s.available()),
        monitors: board_window::monitors(&app),
        board_on: state.board().shown_on(),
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
}
