//! Tauri commands. Logic lives in plain functions and methods so it can be
//! tested without a running app. Every command runs off the main thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use champ_bout::{DeviceKind, JudgeId, SoundCue};
use champ_core::{BoutKey, DivisionId};
use champ_mat::views::{CallSheetView, ProtocolView};
use champ_mat::{Clock, Lang, LinkLine, MatCommand, MatHandle, OperatorView, SystemClock};
use champ_rachok::serial::{port_names, SelectedPorts};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::board_window::{self, BoardControl, MonitorInfo, BOARD_LABEL, MAIN_LABEL};
use crate::competition_logs::{self, Collection};
use crate::equipment::{self, EquipmentStatus, PortInventory, PresentedBoard, SharedEquipment};
use crate::lan;
use crate::mat::{self, CommandError, MatPlace, OpenMat, StartupNotice};
use crate::paths;
use crate::secretary::{self, SecretaryDocument, SecretaryInput, SecretaryPlan, SecretaryPreview};
use crate::secretary_excel::{self, WorkbookImport, WorkbookKind};
use crate::secretary_protests::ResultChangeScope;
use crate::settings::{self, BoardSettings, Language, Settings};
use crate::sound::{SoundPlayer, SoundSlot};

mod mat_backup;
mod mat_session;
mod secretary_draft;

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
    "export_diagnostics_logs",
    "set_secretary_unsaved",
    "app_version",
    "tournament_open",
    "start_training_tournament",
    "secretary_preview",
    "secretary_prepare",
    "secretary_has_prepared",
    "secretary_open_mat",
    "start_lan_host",
    "join_lan_mat",
    "finish_mat_session",
    "rebind_lan_mat",
    "lan_rebind_available",
    "sync_lan_results",
    "host_category_overview",
    "category_preview",
    "host_mat_monitor",
    "export_mat_monitor",
    "export_competition_logs",
    "host_assign_category",
    "host_cancel_category_assignment",
    "host_save_category_format",
    "secretary_load",
    "secretary_open_tournament",
    "save_secretary_draft_file",
    "secretary_save_plan",
    "secretary_edit_bracket",
    "mat_bracket_editor",
    "mat_edit_bracket",
    "secretary_register_late_entry",
    "secretary_mandate",
    "secretary_correct_entry",
    "secretary_edit_group",
    "secretary_update_roster",
    "secretary_import_xlsx",
    "preview_secretary_workbook",
    "import_mapped_secretary_workbook",
    "secretary_export_xlsx",
    "secretary_export_bracket_png",
    "secretary_export_result_brackets",
    "secretary_save_report_officials",
    "mat_report_officials",
    "secretary_print_brackets",
    "secretary_export_vk_coach",
    "secretary_push_eta_webhook",
    "secretary_export_protocol",
    "secretary_registered_workbooks",
    "secretary_call_sheet",
    "secretary_results",
    "secretary_protests",
    "secretary_file_protest",
    "secretary_decide_protest",
    "secretary_preview_protest",
    "secretary_export_protests",
    "secretary_statistics",
    "secretary_export_tournament",
    "secretary_import_journals",
    "mat_command",
    "get_operator_view",
    "secretary_live_mat_context",
    "get_call_sheet",
    "get_bout_protocol",
    "get_board_view",
    "get_tournament_banner",
    "set_tournament_banner",
    "list_monitors",
    "choose_board_monitor",
    "set_winner_display",
    "set_animations",
    "set_device_mode",
    "show_board_preview",
    "equipment_status",
    "set_equipment_picture",
    "simulate_handset",
    "check_handsets",
    "set_port_override",
    "finish_equipment_check",
    "test_sound",
    "phone_server_status",
    "phone_wifi_qr",
    "phone_current_wifi_ssid",
    "start_phone_server",
    "stop_phone_server",
    "set_phone_server_options",
    "kick_phone_role",
    "clear_phone_attendance",
    "get_phone_attendance",
    "set_phone_attendance",
    "regenerate_phone_pin",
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
    mat_actions: Arc<Mutex<()>>,
    ports: SelectedPorts,
    port_inventory: Mutex<PortInventory>,
    /// The startup's own work is done: the last tournament is open, or it is not and `notice`
    /// says why.
    started: (Mutex<bool>, Condvar),
    /// The question before closing is on screen.
    asking_to_close: AtomicBool,
    secretary_unsaved: AtomicBool,
    lan_host: Mutex<Option<lan::Host>>,
    monitor: Mutex<crate::mat_monitor::Monitor>,
    lan_client: Mutex<Option<lan::Client>>,
    /// Which mat connection the sending thread belongs to; a new one stops the older thread.
    lan_epoch: Arc<AtomicU64>,
    vk_power_epoch: Arc<AtomicU64>,
    shutting_down: Arc<AtomicBool>,
    phone_remotes: Arc<crate::phone_remotes::PhoneRemotes>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock still holds a valid value; keep serving it.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn try_lock<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match m.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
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
            mat_actions: Arc::default(),
            port_inventory: Mutex::default(),
            settings: Mutex::new(settings),
            mat: Mutex::new(None),
            notice: Mutex::new(None),
            sound: SoundSlot::default(),
            started: (Mutex::new(false), Condvar::new()),
            asking_to_close: AtomicBool::new(false),
            secretary_unsaved: AtomicBool::new(false),
            lan_host: Mutex::new(None),
            monitor: Mutex::default(),
            lan_client: Mutex::new(None),
            lan_epoch: Arc::new(AtomicU64::new(0)),
            vk_power_epoch: Arc::new(AtomicU64::new(0)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            phone_remotes: Arc::default(),
        }
    }

    /// Stops background network servers and loops before the application exits.
    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        self.lan_epoch.fetch_add(1, Ordering::AcqRel);
        self.vk_power_epoch.fetch_add(1, Ordering::AcqRel);
        self.phone_remotes.stop();
        let _ = lock(&self.lan_host).take();
        let _ = lock(&self.lan_client).take();
    }

    /// The startup's work: the last tournament when it can be opened, then the sound player,
    /// which may wait on the audio output (`sound::OPEN_WAIT`). Not on the main thread.
    pub fn start(&self, app: AppHandle) {
        let settings = self.current();
        if settings
            .last_tournament
            .as_ref()
            .is_none_or(|p| !p.is_file())
        {
            crate::logging::set_secretary_log(
                settings
                    .secretary_tournament
                    .as_deref()
                    .filter(|p| p.is_file()),
            );
        }
        if let Some(db) = settings.last_tournament {
            match mat::probe(&db) {
                Ok(()) => {
                    self.open_in(&mut lock(&self.mat), app.clone(), db.clone());
                    self.restore_lan_client(&db, app.clone());
                }
                Err(notice) => *lock(&self.notice) = Some(notice),
            }
        }
        *lock(&self.started.0) = true;
        self.started.1.notify_all();
        // A window that asked before the wait ran out asks again.
        if let Err(e) = app.emit_to(MAIN_LABEL, STATUS_EVENT, ()) {
            tracing::warn!("the start screen was not told the startup is done: {e}");
        }
        self.restore_lan_host(app.clone());
        let stopping = self.shutting_down.clone();
        std::thread::spawn(move || {
            while !stopping.load(Ordering::Acquire) {
                let state = app.state::<AppState>();
                // Skip a sample instead of competing with a result or tournament change.
                if let Some(guard) = try_lock(&state.mat_actions) {
                    let sample = state.monitor_sample();
                    drop(guard);
                    if let Ok((path, remote, local)) = sample {
                        let mut monitor = lock(&state.monitor);
                        if state.monitor_path().as_ref() == Ok(&path) {
                            monitor.select(&path);
                            monitor.sample(remote, local);
                            monitor.flush();
                        }
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        self.start_sound();
    }

    fn saved_lan_host_path(&self) -> Option<PathBuf> {
        let settings = self.current();
        let path = settings.secretary_tournament?;
        let remote_mat_open = settings
            .last_tournament
            .is_some_and(|last| last != path && last.with_extension("mat").is_file());
        if lock(&self.notice).is_some() || remote_mat_open || !lan::has_saved_host(&path) {
            return None;
        }
        Some(path)
    }

    fn restore_lan_host(&self, app: AppHandle) {
        let Some(path) = self.saved_lan_host_path() else {
            return;
        };
        let shutting_down = self.shutting_down.clone();
        std::thread::spawn(move || {
            let mut last_error = None;
            while !shutting_down.load(Ordering::Acquire) {
                let address = lan::available_host_address();
                let state = app.state::<AppState>();
                {
                    let _actions = lock(&state.mat_actions);
                    if shutting_down.load(Ordering::Acquire) {
                        return;
                    }
                    let mut active = lock(&state.lan_host);
                    if active.is_some() || state.saved_lan_host_path().as_ref() != Some(&path) {
                        return;
                    }
                    if let Some(address) = address {
                        match lan::Host::restore(path.clone(), address, state.mat_actions.clone()) {
                            Ok(Some(host)) => {
                                crate::logging::set_secretary_log(Some(&path));
                                tracing::info!(target: "champtkd_secretary", %address, "Secretary LAN restored at startup");
                                *active = Some(host);
                                return;
                            }
                            Ok(None) => return,
                            Err(error) => {
                                if last_error.as_ref() != Some(&error) {
                                    tracing::warn!(target: "champtkd_secretary", %error, "Secretary LAN will retry startup");
                                    last_error = Some(error);
                                }
                            }
                        }
                    }
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        });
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
    pub fn secretary_unsaved(&self) -> bool {
        self.secretary_unsaved.load(Ordering::Acquire)
    }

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
        if guard.last_tournament != next.last_tournament {
            self.lan_epoch.fetch_add(1, Ordering::AcqRel);
        }
        // The mat's worker may still be closing its old tournament. Its log switches in
        // open_in only after that worker and the previous phone server have been released.
        if guard.secretary_tournament != next.secretary_tournament {
            crate::logging::set_secretary_log(next.secretary_tournament.as_deref());
        }
        *guard = next.clone();
        Ok(next)
    }

    pub fn set_language(&self, language: Language) -> Result<Settings, String> {
        self.update(|s| s.language = language)
    }

    pub fn board(&self) -> Arc<BoardControl> {
        self.board.clone()
    }

    /// Sends the mat's results every few seconds for as long as this connection is the current
    /// one: results confirmed while the link was down go out by themselves, and a restarted
    /// secretary needs no one at the mat. Refusals are kept for the next try.
    fn start_lan_sending(&self, client: lan::Client, app: AppHandle) {
        let epoch = self.lan_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let shared = self.lan_epoch.clone();
        let shutting_down = self.shutting_down.clone();
        let actions = self.mat_actions.clone();
        // Separate TCP exchanges: a slow drive, a large log or a lost response must
        // never stall scoring, result delivery or the live scoreboard.
        {
            let client = client.clone();
            let shared = shared.clone();
            let stopping = shutting_down.clone();
            std::thread::spawn(move || {
                let active =
                    || !stopping.load(Ordering::Acquire) && shared.load(Ordering::Acquire) == epoch;
                let mut upload = competition_logs::Upload::default();
                let mut previous = None;
                while active() {
                    match client.sync_logs(&mut upload, active) {
                        Ok(()) => previous = None,
                        Err(error) if previous.as_ref() != Some(&error) => {
                            tracing::warn!(%error, "LAN tournament logs will retry");
                            previous = Some(error);
                        }
                        Err(_) => {}
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            });
        }
        let sync_failed = Arc::new(AtomicBool::new(false));
        {
            // A slow / unreachable head can delay the next observation, never a result.
            let app = app.clone();
            let observer = client.clone();
            let sync_failed = sync_failed.clone();
            std::thread::spawn(move || {
                let mut last_error = None;
                loop {
                    let state = app.state::<AppState>();
                    let active = || {
                        !state.shutting_down.load(Ordering::Acquire)
                            && state.lan_epoch.load(Ordering::Acquire) == epoch
                    };
                    if !active() {
                        return;
                    }
                    if observer.monitor_supported() {
                        if let Some(view) = state.mat_handle().ok().and_then(|h| h.operator_view())
                        {
                            if !active() {
                                return;
                            }
                            let snapshot = crate::mat_monitor::Live::capture(
                                &view,
                                sync_failed.load(Ordering::Acquire),
                            )
                            .with_board_state(state.board().health());
                            match observer.publish_live(snapshot) {
                                Ok(()) => last_error = None,
                                Err(error) => {
                                    if last_error.as_ref() != Some(&error) {
                                        tracing::warn!(%error, "LAN live mat update failed");
                                        last_error = Some(error);
                                    }
                                }
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
        }
        let _ = app.emit_to(MAIN_LABEL, lan::BRACKET_STATUS_EVENT, None::<&str>);
        std::thread::spawn(move || {
            let mut status = None;
            let mut failures = 0u8;
            loop {
                if shutting_down.load(Ordering::Acquire) || shared.load(Ordering::Acquire) != epoch
                {
                    return;
                }
                let result = client.synchronize(&actions, || {
                    app.state::<AppState>()
                        .refresh_received_bracket_checked(&client.path)
                });
                let next = lan_sync_status(status, &mut failures, &result);
                sync_failed.store(next.is_some(), Ordering::Release);
                if next == Some(LAN_SYNC_RETRYING) && next != status {
                    tracing::warn!(error = ?result.err(), "LAN synchronization will retry");
                }
                if (next.is_some() || next != status) && shared.load(Ordering::Acquire) == epoch {
                    let _ = app.emit_to(MAIN_LABEL, lan::BRACKET_STATUS_EVENT, next);
                    status = next;
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        });
    }

    /// The LAN worker calls this after committing the received bracket, under mat_actions.
    fn refresh_received_bracket(&self, path: &Path) {
        if let Err(error) = self.refresh_received_bracket_checked(path) {
            tracing::warn!("the operator view will retry a received bracket refresh: {error}");
        }
    }

    fn refresh_received_bracket_checked(&self, path: &Path) -> Result<(), String> {
        if self.current().last_tournament.as_deref() != Some(path) {
            return Ok(());
        }
        if let Ok(handle) = self.mat_handle() {
            handle
                .command(MatCommand::Refresh)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// The mat this app was last working as, if the tournament beside it still knows its
    /// secretary: the results go on being sent after a restart of the app.
    fn restore_lan_client(&self, db: &Path, app: AppHandle) {
        let Some(client) = lan::Client::restored(db.to_path_buf()) else {
            return;
        };
        *lock(&self.lan_client) = Some(client.clone());
        self.start_lan_sending(client, app);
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
        let settings = self.current();
        if !lock(&self.lan_client)
            .as_ref()
            .is_some_and(|client| client.path == db)
        {
            let _ = app.emit_to(MAIN_LABEL, lan::BRACKET_STATUS_EVENT, None::<&str>);
        }
        let demo = settings
            .last_mat_practice
            .unwrap_or_else(|| db.parent() == Some(paths::secretary_dir(&self.data_dir).as_path()));
        let place = MatPlace {
            queue_mat: settings.last_mat,
            training: demo || paths::is_training(&self.data_dir, &db),
            device: if demo {
                settings::DeviceChoice::Emulator
            } else {
                settings.device
            },
            db,
        };
        let epoch = self.vk_power_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let live_power = place
            .queue_mat
            .filter(|_| !place.training)
            .map(|mat| (place.db.clone(), mat));
        // The old mat goes first: it holds the box's port.
        drop(slot.take());
        self.phone_remotes
            .set_tournament(&place.db, place.queue_mat);
        crate::logging::set_mat_log(&place.db);
        tracing::info!(target: "champtkd_mat", version=env!("CARGO_PKG_VERSION"),mat=?settings.last_mat, "Mat opened");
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
            self.phone_remotes.clone(),
        ));
        if let Some((path, mat)) = live_power {
            crate::vk_power::start(&self.dir, path, mat, self.vk_power_epoch.clone(), epoch);
        }
    }

    /// The open mat, taken out to be dropped: at exit, before anything else, so the port is
    /// released.
    pub fn take_mat(&self) -> Option<OpenMat> {
        self.vk_power_epoch.fetch_add(1, Ordering::AcqRel);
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
        let _actions = lock(&self.mat_actions);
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
        self.update(|s| {
            s.last_tournament = Some(db.clone());
            s.last_mat = None;
            s.last_mat_practice = None;
            s.practice_source = None;
        })
        .map_err(|e| CommandError::new("SettingsNotSaved", &e))?;
        *lock(&self.notice) = None;
        self.open_in(&mut mat, app, db);
        Ok(())
    }

    fn prepare_secretary(&self, input: SecretaryInput) -> Result<SecretaryPreview, String> {
        let _actions = lock(&self.mat_actions);
        let db = self.new_secretary_path()?;
        let preview = secretary::prepare(&db, input)?;
        self.publish_secretary(db)?;
        Ok(preview)
    }

    fn new_secretary_path(&self) -> Result<PathBuf, String> {
        let dir = paths::secretary_dir(&self.data_dir);
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let stamp = SystemClock.now().0;
        (0..)
            .map(|index| dir.join(format!("tournament-{stamp}-{index}.champ")))
            .find(|path| {
                !path.exists()
                    && !mat::journals_dir(path).exists()
                    && !crate::logging::tournament_log_dir(path).exists()
            })
            .ok_or_else(|| "secretary.errors.failed".into())
    }

    fn publish_secretary(&self, db: PathBuf) -> Result<(), String> {
        if let Err(error) = self.update(|s| s.secretary_tournament = Some(db.clone())) {
            tracing::warn!("cannot remember demo tournament: {error}");
            if let Err(error) = mat::remove_tournament(&db) {
                tracing::warn!("cannot remove unreferenced demo tournament: {error}");
            }
            return Err("secretary.errors.failed".into());
        }
        Ok(())
    }

    fn monitor_path(&self) -> Result<PathBuf, String> {
        let path = self.secretary_path()?;
        // The last mat can still be connected to an older event when a different
        // tournament is opened as secretary on this laptop.
        if current_lan_client(self).is_some_and(|client| {
            crate::mat_monitor::canonical_path(&client.path)
                == crate::mat_monitor::canonical_path(&path)
        }) || path.with_extension("mat").is_file()
            || !path.is_file()
        {
            return Err("operator.assignment.hostOnly".into());
        }
        Ok(path)
    }

    fn monitor_sample(&self) -> Result<MonitorSample, String> {
        let path = self.monitor_path()?;
        let settings = self.current();
        let canonical = crate::mat_monitor::canonical_path(&path);
        let same_tournament =
            |p: &Path| p == path || crate::mat_monitor::canonical_path(p) == canonical;
        let remote = lock(&self.lan_host)
            .as_ref()
            .filter(|host| same_tournament(&host.path))
            .map(lan::Host::observed_mats)
            .unwrap_or_default();
        let local = if settings.last_mat_practice == Some(false)
            && settings
                .last_tournament
                .as_deref()
                .is_some_and(same_tournament)
        {
            // Zero represents the unnumbered local "all categories" view only.
            self.mat_handle()
                .ok()
                .and_then(|h| h.operator_view())
                .map(|view| {
                    (
                        settings.last_mat.unwrap_or(0),
                        crate::mat_monitor::Live::capture(&view, false)
                            .with_board_state(self.board().health()),
                    )
                })
        } else {
            None
        };
        Ok((path, remote, local))
    }

    fn secretary_path(&self) -> Result<PathBuf, String> {
        self.current()
            .secretary_tournament
            .ok_or_else(|| "secretary.errors.notPrepared".into())
    }

    fn local_bracket_path(&self) -> Result<PathBuf, String> {
        let local_only = || "operator.bracketEditor.localOnly".to_owned();
        let settings = self.current();
        let path = settings.secretary_tournament.ok_or_else(local_only)?;
        let current = settings.last_tournament.ok_or_else(local_only)?;
        let resolved = path.canonicalize().unwrap_or_else(|_| path.clone());
        if settings.last_mat_practice == Some(true)
            || current.canonicalize().unwrap_or(current) != resolved
        {
            return Err(local_only());
        }
        Ok(path)
    }

    fn check_bracket_shared(&self, path: &Path, mat: u8) -> Result<(), String> {
        let resolved = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        if lock(&self.lan_host).as_ref().is_some_and(|host| {
            host.path
                .canonicalize()
                .unwrap_or_else(|_| host.path.clone())
                == resolved
        }) || lan::was_shared(path, u16::from(mat))
        {
            return Err("secretary.errors.sharedBracket".into());
        }
        Ok(())
    }

    /// Pause the local reader while editing its database, then reload even on refusal.
    /// A bout on the board must be resolved or taken off before structural changes.
    fn mutate_secretary<T>(
        &self,
        app: AppHandle,
        replaces_tournament: bool,
        action: impl FnOnce(&Path) -> Result<T, String>,
    ) -> Result<T, String> {
        let _actions = lock(&self.mat_actions);
        let path = self.secretary_path()?;
        if replaces_tournament {
            let host = lock(&self.lan_host);
            check_secretary_replacement(&path, host.as_ref().map(|host| host.path.as_path()))?;
        }
        let same_file = self.current().last_tournament.is_some_and(|open| {
            open.canonicalize().unwrap_or(open) == path.canonicalize().unwrap_or(path.clone())
        });
        let mut slot = lock(&self.mat);
        if same_file {
            if let Some(open) = slot.as_ref() {
                let view = open
                    .handle()
                    .and_then(|handle| handle.operator_view())
                    .ok_or_else(|| "secretary.errors.failed".to_owned())?;
                if view.bout.is_some_and(|bout| bout.on_board) {
                    return Err("secretary.errors.boutOnBoard".into());
                }
            }
        }
        let reopen = same_file && slot.is_some();
        if reopen {
            drop(slot.take());
        }
        let result = action(&path);
        if reopen {
            let next = if result.is_ok() {
                self.secretary_path().unwrap_or(path.clone())
            } else {
                path.clone()
            };
            if next != path {
                if let Err(error) =
                    self.update(|settings| settings.last_tournament = Some(next.clone()))
                {
                    self.open_in(&mut slot, app, path);
                    return Err(error);
                }
            }
            self.open_in(&mut slot, app, next);
        }
        result
    }

    fn open_secretary_mat(
        &self,
        app: AppHandle,
        queue: Option<u16>,
        practice: Option<bool>,
    ) -> Result<(), CommandError> {
        let _actions = lock(&self.mat_actions);
        let settings = self.current();
        let db = settings.secretary_tournament.ok_or_else(|| {
            CommandError::new("SecretaryNotPrepared", "Prepare a tournament first")
        })?;
        let same_source = settings.last_tournament.as_ref() == Some(&db)
            || settings.practice_source.as_ref() == Some(&db);
        let queue_mat = queue.or(settings.last_mat.filter(|_| same_source));
        let practice = practice
            .or(settings.last_mat_practice.filter(|_| same_source))
            .unwrap_or(true);
        if same_source
            && settings.last_mat == queue_mat
            && settings.last_mat_practice == Some(practice)
            && self.mat_is_open()
        {
            return Ok(());
        }
        if self.bout_on_board() {
            return Err(CommandError::new(
                "SecretaryBoutOnBoard",
                "A bout is still on the board",
            ));
        }
        mat::probe(&db)
            .map_err(|notice| CommandError::new("SecretaryOpenFailed", &format!("{notice:?}")))?;
        {
            let store = champ_store::Store::open(&db)
                .map_err(|_| CommandError::new("SecretaryOpenFailed", "Cannot open tournament"))?;
            let active = store.load_mat_state().map_err(|_| {
                CommandError::new("SecretaryOpenFailed", "Cannot read the active bout")
            })?;
            let divisions = match queue_mat {
                Some(queue) => store.list_divisions_on_mat(queue),
                None => store.list_divisions(),
            }
            .map_err(|_| CommandError::new("SecretaryOpenFailed", "Cannot read mat assignments"))?;
            if divisions.is_empty() {
                return Err(CommandError::new(
                    "SecretaryEmptyMat",
                    "This mat has no groups",
                ));
            }
            if !practice
                && active
                    .is_some_and(|state| state.on_board && !divisions.contains(&state.division))
            {
                return Err(CommandError::new(
                    "SecretaryBoutOnBoard",
                    "A bout is still on the board",
                ));
            }
        }
        let path = if practice {
            let target = self
                .new_secretary_path()
                .map_err(|error| CommandError::new("SecretaryOpenFailed", &error))?;
            let copy = || -> Result<(), String> {
                copy_tournament(&db, &target)?;
                copy_journals(&db, &target)?;
                champ_store::Store::open(&target)
                    .and_then(|mut store| store.save_mat_state(None))
                    .map_err(|error| error.to_string())
            };
            if let Err(error) = copy() {
                let _ = mat::remove_tournament(&target);
                return Err(CommandError::new("SecretaryOpenFailed", &error));
            }
            target
        } else {
            db.clone()
        };
        if let Err(error) = self.update(|s| {
            s.last_tournament = Some(path.clone());
            s.last_mat = queue_mat;
            s.last_mat_practice = Some(practice);
            s.practice_source = practice.then_some(db);
        }) {
            if practice {
                let _ = mat::remove_tournament(&path);
            }
            return Err(CommandError::new("SettingsNotSaved", &error));
        }
        *lock(&self.notice) = None;
        self.open_in(&mut lock(&self.mat), app, path);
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
pub fn set_winner_display(
    app: AppHandle,
    state: tauri::State<AppState>,
    display: settings::WinnerDisplay,
) -> Result<(), String> {
    if display
        .seconds
        .is_some_and(|seconds| !(1..=60).contains(&seconds))
    {
        return Err("winner display duration must be between 1 and 60 seconds".into());
    }
    let saved = clean(state.update(|settings| settings.winner_display = display))?;
    if let Err(error) = app.emit_to(BOARD_LABEL, BOARD_SETTINGS_EVENT, BoardSettings::of(&saved)) {
        tracing::warn!("the board was not told the winner display settings: {error}");
    }
    Ok(())
}

#[tauri::command(async)]
pub fn set_animations(
    app: AppHandle,
    state: tauri::State<AppState>,
    animations: bool,
) -> Result<(), String> {
    let saved = clean(state.update(|settings| settings.animations = animations))?;
    if let Err(error) = app.emit_to(BOARD_LABEL, BOARD_SETTINGS_EVENT, BoardSettings::of(&saved)) {
        tracing::warn!("the board was not told the animation settings: {error}");
    }
    Ok(())
}

/// Switches the active mat's judging device (when idle) and persists the preference so real
/// tournaments can run without a physical Rachok box across restarts.
#[tauri::command(async)]
pub fn set_device_mode(
    state: tauri::State<AppState>,
    device: settings::DeviceChoice,
) -> Result<(), CommandError> {
    let _action = lock(&state.mat_actions);
    if matches!(
        device,
        settings::DeviceChoice::Auto | settings::DeviceChoice::Hardware
    ) {
        equipment::lock(&state.equipment).stop_probe();
    }
    if let Ok(handle) = state.mat_handle() {
        handle.command(MatCommand::SwitchDevice(device))?;
    }
    state
        .update(|settings| settings.device = device)
        .map_err(|e| {
            tracing::warn!("cannot save the judging device mode: {e}");
            CommandError::new("SettingsNotSaved", &e)
        })?;
    Ok(())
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

#[tauri::command]
pub fn set_secretary_unsaved(state: tauri::State<'_, AppState>, dirty: bool) {
    state.secretary_unsaved.store(dirty, Ordering::Release);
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

/// End only this laptop's mat. The secretary, including any running host, stays open.
#[tauri::command(async)]
pub fn finish_mat_session(
    app: AppHandle,
    state: tauri::State<AppState>,
    backup: bool,
) -> Result<Option<PathBuf>, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.finish_mat(backup)?;
    state.board.preview(false);
    mat::emit_board(&app, None::<PresentedBoard>);
    let _ = app.emit_to(MAIN_LABEL, lan::BRACKET_STATUS_EVENT, None::<&str>);
    let _ = app.emit_to(MAIN_LABEL, STATUS_EVENT, ());
    Ok(path)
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

#[tauri::command(async)]
pub fn secretary_preview(input: SecretaryInput) -> Result<SecretaryPreview, String> {
    secretary::preview(input)
}

#[tauri::command(async)]
pub fn set_tournament_banner(
    state: tauri::State<AppState>,
    data_url: Option<String>,
    date: Option<String>,
) -> Result<(), String> {
    let _actions = lock(&state.mat_actions);
    crate::tournament_banner::save(
        &state.secretary_path()?,
        data_url.as_deref(),
        date.as_deref(),
    )
}

#[tauri::command(async)]
pub fn get_tournament_banner(
    state: tauri::State<AppState>,
    secretary: bool,
    revision: Option<String>,
) -> Result<Option<crate::tournament_banner::Banner>, String> {
    let settings = state.current();
    let path = if secretary {
        settings.secretary_tournament
    } else {
        settings.last_tournament
    };
    let Some(path) = path else { return Ok(None) };
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| error.to_string())?;
    let _ = db.busy_timeout(Duration::from_secs(5));
    crate::tournament_banner::changed(&db, revision.as_deref())
}

#[tauri::command(async)]
pub fn secretary_prepare(
    state: tauri::State<AppState>,
    input: SecretaryInput,
) -> Result<SecretaryPreview, String> {
    // Rebuild from the submitted form, never trust the webview's cached preview.
    validate_draw(&secretary::preview(input.clone())?)?;
    state.prepare_secretary(input)
}

pub(crate) fn validate_draw(preview: &SecretaryPreview) -> Result<(), String> {
    if !preview.unassigned.is_empty() || preview.divisions.is_empty() {
        return Err("secretary.errors.unassigned".into());
    }
    if preview.divisions.iter().any(|division| division.mat == 0) {
        return Err("secretary.errors.invalidMat".into());
    }
    // One team counts as one entrant, regardless of its roster size.
    if preview
        .divisions
        .iter()
        .any(|division| division.athlete_count < 2)
    {
        return Err("secretary.errors.soloDivision".into());
    }
    Ok(())
}

#[tauri::command(async)]
pub fn secretary_has_prepared(state: tauri::State<AppState>) -> bool {
    state
        .current()
        .secretary_tournament
        .is_some_and(|db| db.is_file())
}

#[tauri::command(async)]
pub fn secretary_open_mat(
    app: AppHandle,
    state: tauri::State<AppState>,
    mat: Option<u16>,
    practice: Option<bool>,
) -> Result<(), CommandError> {
    state.wait_started();
    state.open_secretary_mat(app, mat, practice)
}

#[tauri::command(async)]
pub fn start_lan_host(state: tauri::State<AppState>) -> Result<lan::HostInfo, String> {
    let _actions = lock(&state.mat_actions);
    let path = state
        .current()
        .secretary_tournament
        .ok_or("Prepare a tournament first")?;
    let mut active = lock(&state.lan_host);
    if let Some(host) = active.as_ref().filter(|host| host.path == path) {
        let fresh_ip = lan::available_host_address();
        if host.info.address.starts_with("127.") && fresh_ip.is_some() {
            // Was bound to loopback before Wi-Fi connected; restart to bind 0.0.0.0.
        } else {
            let mut info = host.info.clone();
            if let Some(ip) = fresh_ip {
                if let Some((_, port)) = info.address.rsplit_once(':') {
                    info.address = format!("{ip}:{port}");
                }
            }
            return Ok(info);
        }
    }
    drop(active.take());
    let host = lan::Host::start(path.clone(), state.mat_actions.clone())?;
    crate::logging::set_secretary_log(Some(&path));
    tracing::info!(target: "champtkd_secretary", version = env!("CARGO_PKG_VERSION"), "Secretary LAN started");
    let info = host.info.clone();
    *active = Some(host);
    Ok(info)
}

#[tauri::command(async)]
pub fn join_lan_mat(
    app: AppHandle,
    state: tauri::State<AppState>,
    address: String,
    code: String,
    mat: u16,
) -> Result<(), String> {
    state.wait_started();
    let _action = lock(&state.mat_actions);
    if !(1..=50).contains(&mat) {
        return Err("Invalid mat number".into());
    }
    let client = current_lan_client(&state);
    if let Some(current) = state.current().last_tournament.as_deref() {
        state.check_mat_idle(current)?;
        lan::ensure_join_preserves_results(current, client.as_ref())?;
    }
    let path = state.new_secretary_path()?;
    let join = || {
        let joined = lan::join(&address, &code, mat, path.clone())?;
        state.update(|s| {
            s.last_tournament = Some(path.clone());
            s.last_mat = Some(mat);
            s.last_mat_practice = Some(false);
            s.practice_source = None;
        })?;
        Ok::<_, String>(joined)
    };
    let joined = match client {
        Some(previous) => previous.with_stopped_sender(join),
        None => join(),
    };
    let joined = match joined {
        Ok(joined) => joined,
        Err(error) => {
            let _ = crate::mat::remove_tournament(&path);
            return Err(error);
        }
    };
    *lock(&state.lan_client) = Some(joined.clone());
    state.start_lan_sending(joined, app.clone());
    *lock(&state.notice) = None;
    state.open_in(&mut lock(&state.mat), app, path);
    Ok(())
}

#[tauri::command(async)]
pub fn lan_rebind_available(state: tauri::State<AppState>) -> bool {
    state.wait_started();
    current_lan_client(&state).is_some()
}

#[tauri::command(async)]
pub fn rebind_lan_mat(state: tauri::State<AppState>, address: String) -> Result<(), String> {
    state.wait_started();
    let client = current_lan_client(&state).ok_or("lan.rebindNotReady")?;
    client.rebind(&address, || {
        let guard = lock(&state.mat_actions);
        if !current_lan_client(&state).is_some_and(|current| client.same_connection(&current)) {
            return Err("lan.rebindNotReady".into());
        }
        Ok(guard)
    })
}

fn check_secretary_replacement(path: &Path, hosting: Option<&Path>) -> Result<(), String> {
    let canonical = path.canonicalize();
    let running_here = hosting.is_some_and(|host| {
        host == path
            || canonical
                .as_ref()
                .is_ok_and(|path| host.canonicalize().as_ref().is_ok_and(|host| host == path))
    });
    if running_here || lan::has_paired_mats(path) {
        return Err("secretary.errors.sharedRoster".into());
    }
    Ok(())
}

const LAN_SYNC_RETRYING: &str = "lan.syncRetrying";

fn lan_sync_status<T>(
    previous: Option<&'static str>,
    failures: &mut u8,
    result: &Result<T, String>,
) -> Option<&'static str> {
    match result {
        Ok(_) => {
            *failures = 0;
            None
        }
        Err(error) if error == lan::BRACKET_CONFLICT => {
            *failures = 0;
            Some(lan::BRACKET_CONFLICT)
        }
        Err(error) if error == lan::BACKUP_RECOVERY_CONFLICT => {
            *failures = 0;
            Some(lan::BACKUP_RECOVERY_CONFLICT)
        }
        Err(error) if error == lan::PAIRING_EXPIRED => {
            *failures = 0;
            Some(lan::PAIRING_EXPIRED)
        }
        Err(error) if error == lan::BRACKET_WAITING => {
            *failures = 0;
            Some(lan::BRACKET_WAITING)
        }
        Err(_) => {
            *failures = failures.saturating_add(1);
            previous.or_else(|| (*failures >= 2).then_some(LAN_SYNC_RETRYING))
        }
    }
}

fn current_lan_client(state: &AppState) -> Option<lan::Client> {
    let path = state.current().last_tournament?;
    lock(&state.lan_client)
        .as_ref()
        .filter(|client| client.path == path)
        .cloned()
}

fn owns_category_assignments(state: &AppState) -> bool {
    let settings = state.current();
    crate::category_assignment::owns_open_tournament(
        settings.secretary_tournament.as_deref(),
        settings.last_tournament.as_deref(),
        settings.last_mat_practice.unwrap_or(true),
        current_lan_client(state).is_some()
            || settings
                .last_tournament
                .as_ref()
                .is_some_and(|path| path.with_extension("mat").is_file()),
    )
}

type MonitorSample = (
    PathBuf,
    std::collections::BTreeMap<u16, crate::mat_monitor::Seen>,
    Option<(u16, crate::mat_monitor::Live)>,
);

#[derive(Serialize)]
pub struct HostMonitor {
    #[serde(flatten)]
    overview: crate::mat_monitor::Overview,
    collection: Collection,
}

fn log_collection(state: &AppState, path: &Path) -> Collection {
    let mut status = lock(&state.lan_host)
        .as_ref()
        .filter(|h| h.path == path)
        .map(lan::Host::collection)
        .unwrap_or_else(|| lan::offline_collection(path));
    status.local_error = crate::logging::tournament_log_failed(path);
    status
}

#[tauri::command(async)]
pub fn export_competition_logs(
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<Option<Collection>, String> {
    let db = state.monitor_path()?;
    let name = format!(
        "ChampTKD-logs-{}.zip",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    );
    let Some(mut out) = file_dialog(&app)
        .add_filter("ZIP", &["zip"])
        .set_file_name(&name)
        .save_file()
    else {
        return Ok(None);
    };
    if out.extension().is_none() {
        out.set_extension("zip");
    }
    if state.monitor_path()? != db {
        return Err("operator.assignment.hostOnly".into());
    }
    let temp = tempfile::tempdir_in(&state.data_dir).map_err(|e| e.to_string())?;
    let events = temp.path().join("events.json");
    {
        let mut monitor = lock(&state.monitor);
        monitor.select(&db);
        monitor.export_full(&events)?;
    }
    // Take receipts and their readiness together before copying possibly large
    // journals to a USB drive. No result or live score waits for ZIP compression.
    let (status, rows) = {
        let _actions = lock(&state.mat_actions);
        if state.monitor_path()? != db {
            return Err("operator.assignment.hostOnly".into());
        }
        let rows = champ_store::Store::open_read_only(&db)
            .and_then(|store| store.load_outbox())
            .map_err(|e| e.to_string())?;
        (log_collection(&state, &db), rows)
    };
    competition_logs::export_snapshot(&db, &out, &events, status, &rows).map(Some)
}

#[tauri::command(async)]
pub fn host_mat_monitor(state: tauri::State<AppState>) -> Result<HostMonitor, String> {
    state.wait_started();
    let path = state.monitor_path()?;
    let mut monitor = lock(&state.monitor);
    monitor.select(&path);
    let overview = monitor.overview();
    drop(monitor);
    Ok(HostMonitor {
        overview,
        collection: log_collection(&state, &path),
    })
}

#[tauri::command(async)]
pub fn export_mat_monitor(app: AppHandle, state: tauri::State<AppState>) -> Result<bool, String> {
    let tournament = state.monitor_path()?;
    let Some(path) = file_dialog(&app)
        .add_filter("JSON", &["json"])
        .set_file_name("champtkd-mat-events.json")
        .save_file()
    else {
        return Ok(false);
    };
    let path = if path.extension().is_none() {
        path.with_extension("json")
    } else {
        path
    };
    if state.monitor_path()? != tournament {
        return Err("operator.assignment.hostOnly".into());
    }
    let mut monitor = lock(&state.monitor);
    monitor.select(&tournament);
    monitor.export(&path)?;
    Ok(true)
}

/// The workspace may be open without a local mat, or while another file is on
/// the board. Never use a path supplied by the UI or promote a paired operator.
fn secretary_transfer_path(state: &AppState) -> Result<PathBuf, String> {
    if current_lan_client(state).is_some()
        || state
            .current()
            .last_tournament
            .is_some_and(|path| path.with_extension("mat").is_file())
    {
        return Err("operator.assignment.hostOnly".into());
    }
    state.monitor_path()
}

#[tauri::command(async)]
pub fn host_category_overview(
    state: tauri::State<AppState>,
    secretary: Option<bool>,
) -> Result<Option<crate::category_assignment::Overview>, String> {
    if secretary == Some(true) {
        let _actions = lock(&state.mat_actions);
        let path = secretary_transfer_path(&state)?;
        let mut result = crate::category_assignment::secretary_overview(&path)?;
        let (_, seen, _) = state.monitor_sample()?;
        for row in &mut result.divisions {
            row.on_board |= row
                .mat
                .and_then(|m| seen.get(&m))
                .and_then(crate::mat_monitor::Seen::on_board)
                == Some(row.id);
        }
        return Ok(Some(result));
    }
    if let Some(client) = current_lan_client(&state) {
        return client.categories(lan::CategoryRequest::Overview).map(Some);
    }
    let _actions = lock(&state.mat_actions);
    if !owns_category_assignments(&state) {
        return Ok(None);
    }
    let mut result = crate::category_assignment::overview(&state.secretary_path()?)?;
    result.current_mat = state.current().last_mat;
    Ok(Some(result))
}

#[tauri::command(async)]
pub fn category_preview(
    state: tauri::State<AppState>,
    division: i64,
) -> Result<serde_json::Value, String> {
    let division = DivisionId(division);
    if let Some(client) = current_lan_client(&state) {
        return client.categories(lan::CategoryRequest::Preview { division });
    }
    let _actions = lock(&state.mat_actions);
    if !owns_category_assignments(&state) {
        return Err("operator.assignment.hostOnly".into());
    }
    crate::category_assignment::preview(&state.secretary_path()?, division)
}

#[tauri::command(async)]
pub fn host_cancel_category_assignment(
    state: tauri::State<AppState>,
    division: i64,
    secretary_version: Option<String>,
) -> Result<(), String> {
    if let Some(version) = secretary_version {
        let _actions = lock(&state.mat_actions);
        let path = secretary_transfer_path(&state)?;
        crate::category_assignment::check_secretary_version(&path, DivisionId(division), &version)?;
        return lan::cancel_assignment(&path, DivisionId(division));
    }
    if let Some(client) = current_lan_client(&state) {
        return client.categories(lan::CategoryRequest::Cancel {
            division: DivisionId(division),
        });
    }
    let _actions = lock(&state.mat_actions);
    if !owns_category_assignments(&state) {
        return Err("operator.assignment.hostOnly".into());
    }
    lan::cancel_assignment(&state.secretary_path()?, DivisionId(division))
}

#[tauri::command(async)]
pub fn host_assign_category(
    state: tauri::State<AppState>,
    division: i64,
    mat: Option<u16>,
    confirmed: bool,
    expected_mat: u16,
    expected_revision: Option<String>,
    secretary_version: Option<String>,
) -> Result<crate::category_assignment::Overview, String> {
    state.wait_started();
    let client_for_claim = {
        let _actions = lock(&state.mat_actions);
        if let Some(client) = current_lan_client(&state) {
            if secretary_version.is_some() || mat != Some(client.mat) {
                return Err("operator.assignment.hostOnly".into());
            }
            if state.bout_on_board() {
                return Err("operator.assignment.onBoard".into());
            }
            Some(client)
        } else {
            None
        }
    };
    if let Some(client) = client_for_claim {
        let moved = client.claim_category(
            DivisionId(division),
            expected_mat,
            confirmed,
            expected_revision,
        )?;
        // A successful host response does not itself install a local draw.
        // Use the ordinary roster/history sync. The UI enables conducting only
        // when the category actually appears in the operator's local queue.
        if let Err(error) = client.synchronize(&state.mat_actions, || {
            state.refresh_received_bracket_checked(&client.path)
        }) {
            tracing::warn!(%error, "The claimed category will retry its ordinary synchronization");
        }
        return Ok(moved);
    }
    let _actions = lock(&state.mat_actions);
    let path = if let Some(version) = secretary_version {
        let path = secretary_transfer_path(&state)?;
        crate::category_assignment::check_secretary_version(&path, DivisionId(division), &version)?;
        path
    } else {
        if !owns_category_assignments(&state) {
            return Err("operator.assignment.hostOnly".into());
        }
        state.secretary_path()?
    };
    if expected_mat != 0
        && state.monitor_sample().is_ok_and(|(active, seen, _)| {
            active == path
                && seen
                    .get(&expected_mat)
                    .and_then(crate::mat_monitor::Seen::on_board)
                    == Some(division)
        })
    {
        return Err("operator.assignment.onBoard".into());
    }
    let mut result = crate::category_assignment::move_from(
        &path,
        DivisionId(division),
        mat,
        confirmed,
        (expected_mat != 0).then_some(expected_mat),
        expected_revision.as_deref(),
    )?;
    result.current_mat = state.current().last_mat;
    state.refresh_received_bracket(&path);
    Ok(result)
}

#[tauri::command(async)]
pub fn host_save_category_format(
    state: tauri::State<AppState>,
    division: i64,
    format: secretary::SecretaryBoutFormat,
) -> Result<crate::category_assignment::Overview, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    if !owns_category_assignments(&state) {
        return Err("operator.assignment.hostOnly".into());
    }
    let path = state.secretary_path()?;
    crate::category_assignment::save_format(&path, DivisionId(division), format)?;
    state.refresh_received_bracket(&path);
    let mut result = crate::category_assignment::overview(&path)?;
    result.current_mat = state.current().last_mat;
    Ok(result)
}

#[tauri::command(async)]
pub fn sync_lan_results(state: tauri::State<AppState>) -> Result<u32, String> {
    let client = current_lan_client(&state).ok_or("This mat is not connected over the LAN")?;
    client.synchronize(&state.mat_actions, || {
        state.refresh_received_bracket_checked(&client.path)
    })
}

#[tauri::command(async)]
pub fn secretary_load(state: tauri::State<AppState>) -> Result<Option<SecretaryDocument>, String> {
    let _actions = lock(&state.mat_actions);
    state
        .current()
        .secretary_tournament
        .filter(|path| path.is_file())
        .map(|path| {
            let document = secretary::load_live_brackets(&path)?;
            crate::logging::set_secretary_log(Some(&path));
            Ok(document)
        })
        .transpose()
}

fn file_dialog(app: &AppHandle) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new();
    match app.get_webview_window(MAIN_LABEL) {
        Some(window) => dialog.set_parent(&window),
        None => dialog,
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum OpenedTournament {
    Workspace(Box<SecretaryDocument>),
    #[serde(rename_all = "camelCase")]
    Draft {
        draft_payload: String,
        draft_path: String,
    },
}

#[tauri::command(async)]
pub fn save_secretary_draft_file(
    app: AppHandle,
    payload: String,
) -> Result<Option<String>, String> {
    let suggested_name = format!(
        "ChampTKD-draft-{}.champ",
        chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")
    );
    let Some(mut path) = file_dialog(&app)
        .add_filter("ChampTKD", &["champ"])
        .set_file_name(suggested_name)
        .save_file()
    else {
        return Ok(None);
    };
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("champ"))
    {
        let mut os = path.into_os_string();
        os.push(".champ");
        path = PathBuf::from(os);
    }
    secretary_draft::save(&path, &payload)?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[tauri::command(async)]
pub fn secretary_open_tournament(
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<Option<OpenedTournament>, String> {
    let Some(picked) = file_dialog(&app)
        .add_filter("ChampTKD", &["champ", "zip"])
        .pick_file()
    else {
        return Ok(None);
    };
    let _actions = lock(&state.mat_actions);
    let path = if picked
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        let parent = picked.parent().unwrap_or_else(|| Path::new("."));
        let stem = picked
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("restored-tournament");
        let mut candidate = parent.join(format!("{stem}.champ"));
        let mut suffix = 1u32;
        while candidate.exists() || mat::journals_dir(&candidate).exists() {
            candidate = parent.join(format!("{stem}-restored-{suffix}.champ"));
            suffix += 1;
        }
        let journals = mat::journals_dir(&candidate);
        champ_store::backup::unpack_archive(&picked, &candidate, &journals)
            .map_err(|e| e.to_string())?;
        candidate
    } else {
        picked
    };
    if let Some(draft_payload) = secretary_draft::read(&path)? {
        return Ok(Some(OpenedTournament::Draft {
            draft_payload,
            draft_path: path.to_string_lossy().into_owned(),
        }));
    }
    let document = secretary::load_live_brackets(&path)?;
    state.update(|s| s.secretary_tournament = Some(path.clone()))?;
    crate::logging::set_secretary_log(Some(&path));
    tracing::info!(
        target: "champtkd_secretary",
        version = env!("CARGO_PKG_VERSION"),
        "Secretary tournament opened"
    );
    Ok(Some(OpenedTournament::Workspace(Box::new(document))))
}

#[tauri::command(async)]
pub fn secretary_save_plan(
    state: tauri::State<AppState>,
    mut plan: SecretaryPlan,
) -> Result<SecretaryDocument, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.secretary_path()?;
    if let Some(formats) = plan.take_bout_formats()? {
        let document = secretary::save_requested_formats(&path, formats)?;
        state.refresh_received_bracket(&path);
        return Ok(document);
    }
    if plan.changes_shared_assignment(&secretary::load(&path)?, |mat| lan::was_shared(&path, mat)) {
        return Err(
            "Для переноса с участием сетевого ковра откройте меню категории на головном ноутбуке."
                .into(),
        );
    }
    let document = secretary::save_plan(&path, plan)?;
    state.refresh_received_bracket(&path);
    Ok(document)
}

fn is_bracket_swap(edit: &secretary::BracketEdit) -> bool {
    matches!(
        edit,
        secretary::BracketEdit::Swap { .. }
            | secretary::BracketEdit::SwapPairs { .. }
            | secretary::BracketEdit::SwapColors { .. }
            | secretary::BracketEdit::UndoSwap { .. }
    )
}

#[tauri::command(async)]
pub fn secretary_edit_bracket(
    state: tauri::State<AppState>,
    edit: secretary::BracketEdit,
    confirmed: bool,
) -> Result<SecretaryDocument, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.secretary_path()?;
    if !is_bracket_swap(&edit) {
        let document = secretary::load(&path)?;
        let category = document
            .preview
            .divisions
            .iter()
            .find(|item| item.id == edit.group())
            .ok_or("secretary.errors.groupEdit")?;
        state.check_bracket_shared(&path, category.mat)?;
    }
    let document = secretary::edit_bracket(&path, edit, confirmed)?;
    state.refresh_received_bracket(&path);
    Ok(document)
}

#[tauri::command(async)]
pub fn mat_bracket_editor(
    state: tauri::State<AppState>,
    division: DivisionId,
) -> Result<secretary::SecretaryDivision, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.local_bracket_path()?;
    secretary::bracket_editor(&path, division)
}

#[tauri::command(async)]
pub fn mat_edit_bracket(
    state: tauri::State<AppState>,
    division: DivisionId,
    edit: secretary::BracketEdit,
) -> Result<secretary::SecretaryDivision, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.local_bracket_path()?;
    let handle = state
        .mat_handle()
        .map_err(|_| "secretary.errors.groupEdit")?;
    let view = handle.operator_view().ok_or("secretary.errors.groupEdit")?;
    if view.bout.is_some_and(|bout| bout.on_board) {
        return Err("secretary.errors.boutOnBoard".into());
    }
    if view
        .selected_division
        .is_none_or(|selected| selected.id != division)
        || !is_bracket_swap(&edit)
    {
        return Err("secretary.errors.groupEdit".into());
    }
    let category = secretary::bracket_editor(&path, division)?;
    if category.id != edit.group() {
        return Err("secretary.errors.groupEdit".into());
    }
    let document = secretary::edit_bracket(&path, edit, true)?;
    // A swap keeps the selected division and its bouts. Refresh the live view without restarting
    // the mat or clearing its selection.
    if let Err(error) = handle.command(MatCommand::Refresh) {
        tracing::warn!("saved bracket swap could not be refreshed: {error}");
    }
    document
        .preview
        .divisions
        .into_iter()
        .find(|item| item.id == category.id)
        .ok_or_else(|| "secretary.errors.groupEdit".into())
}

#[tauri::command(async)]
pub fn secretary_register_late_entry(
    state: tauri::State<AppState>,
    group: String,
    row: secretary_excel::SignupRow,
    confirmed: bool,
) -> Result<SecretaryDocument, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.secretary_path()?;
    let document = secretary::load(&path)?;
    let category = document
        .preview
        .divisions
        .iter()
        .find(|item| item.id == group)
        .ok_or("secretary.errors.groupEdit")?;
    state.check_bracket_shared(&path, category.mat)?;
    let document = secretary::register_late_entry(&path, group, row, confirmed)?;
    state.refresh_received_bracket(&path);
    Ok(document)
}

#[tauri::command(async)]
pub fn secretary_mandate(
    app: AppHandle,
    state: tauri::State<AppState>,
    rows: String,
) -> Result<SecretaryDocument, String> {
    state.wait_started();
    state.mutate_secretary(app, true, |source| {
        let target = state.new_secretary_path()?;
        let document = secretary::mandate(source, &target, &rows)?;
        if let Err(error) = copy_journals(source, &target) {
            let _ = mat::remove_tournament(&target);
            return Err(error);
        }
        state.publish_secretary(target)?;
        Ok(document)
    })
}

fn replace_tournament_in_place(source: &Path, temp_target: &Path) -> Result<(), String> {
    {
        let db = rusqlite::Connection::open(source).map_err(|error| error.to_string())?;
        let _ = db.busy_timeout(std::time::Duration::from_secs(5));
        let has_receipts: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='lan_result_receipt')",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        if has_receipts {
            let count: i64 = db
                .query_row("SELECT COUNT(*) FROM lan_result_receipt", [], |row| {
                    row.get(0)
                })
                .map_err(|error| error.to_string())?;
            if count > 0 {
                return Err("secretary.errors.alreadyStarted".into());
            }
        }
        let has_releases: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='lan_assignment_release')",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        if has_releases {
            let count: i64 = db
                .query_row("SELECT COUNT(*) FROM lan_assignment_release", [], |row| {
                    row.get(0)
                })
                .map_err(|error| error.to_string())?;
            if count > 0 {
                return Err("secretary.errors.sharedRoster".into());
            }
        }
        let _ = db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;");
    }
    {
        let db = rusqlite::Connection::open(temp_target).map_err(|error| error.to_string())?;
        let _ = db.busy_timeout(std::time::Duration::from_secs(5));
        let _ = db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;");
    }
    for suffix in ["-wal", "-shm"] {
        let mut side = source.as_os_str().to_os_string();
        side.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(side));
    }
    let mut last_error = None;
    for attempt in 0..4 {
        match std::fs::copy(temp_target, source) {
            Ok(_) => {
                last_error = None;
                break;
            }
            Err(error) => {
                last_error = Some(error);
                if attempt < 3 {
                    std::thread::sleep(std::time::Duration::from_millis(60));
                }
            }
        }
    }
    let _ = mat::remove_tournament(temp_target);
    if let Some(error) = last_error {
        return Err(error.to_string());
    }
    if let Ok(db) = rusqlite::Connection::open(source) {
        let _ = db.busy_timeout(std::time::Duration::from_secs(5));
        let _ = db.execute_batch("PRAGMA journal_mode=WAL;");
    }
    Ok(())
}

#[tauri::command(async)]
pub fn secretary_correct_entry(
    app: AppHandle,
    state: tauri::State<AppState>,
    payload: secretary::EntryCorrectionInput,
) -> Result<SecretaryDocument, String> {
    state.wait_started();
    let shared = {
        let path = state.secretary_path()?;
        let host = lock(&state.lan_host);
        check_secretary_replacement(&path, host.as_ref().map(|h| h.path.as_path())).is_err()
    };
    state.mutate_secretary(app, false, |source| {
        let target = state.new_secretary_path()?;
        let document = secretary::correct_entry(source, &target, payload)?;
        if shared {
            if let Err(error) = replace_tournament_in_place(source, &target) {
                let _ = mat::remove_tournament(&target);
                return Err(error);
            }
            return Ok(document);
        }
        if let Err(error) = copy_journals(source, &target) {
            let _ = mat::remove_tournament(&target);
            return Err(error);
        }
        state.publish_secretary(target)?;
        Ok(document)
    })
}

#[tauri::command(async)]
pub fn secretary_edit_group(
    app: AppHandle,
    state: tauri::State<AppState>,
    edit: crate::secretary_groups::GroupEdit,
) -> Result<SecretaryDocument, String> {
    state.wait_started();
    if let crate::secretary_groups::GroupEdit::Rename { source, name } = edit {
        return state.mutate_secretary(app, false, |path| {
            secretary::rename_group_in_place(path, &source, &name)
        });
    }
    let shared = {
        let path = state.secretary_path()?;
        let host = lock(&state.lan_host);
        check_secretary_replacement(&path, host.as_ref().map(|h| h.path.as_path())).is_err()
    };
    state.mutate_secretary(app, false, |source| {
        let target = state.new_secretary_path()?;
        let document = secretary::edit_group_saved(source, &target, edit)?;
        if shared {
            if let Err(error) = replace_tournament_in_place(source, &target) {
                let _ = mat::remove_tournament(&target);
                return Err(error);
            }
            return Ok(document);
        }
        if let Err(error) = copy_journals(source, &target) {
            let _ = mat::remove_tournament(&target);
            return Err(error);
        }
        state.publish_secretary(target)?;
        Ok(document)
    })
}

#[tauri::command(async)]
pub fn secretary_update_roster(
    app: AppHandle,
    state: tauri::State<AppState>,
    signup_rows: Vec<crate::secretary_excel::SignupRow>,
    ldj_files: Vec<champ_core::LdjFile>,
) -> Result<SecretaryDocument, String> {
    state.wait_started();
    let shared = {
        let path = state.secretary_path()?;
        let host = lock(&state.lan_host);
        check_secretary_replacement(&path, host.as_ref().map(|h| h.path.as_path())).is_err()
    };
    state.mutate_secretary(app, false, |source| {
        let target = state.new_secretary_path()?;
        let document = secretary::update_roster_saved(source, &target, signup_rows, ldj_files)?;
        if shared {
            if let Err(error) = replace_tournament_in_place(source, &target) {
                let _ = mat::remove_tournament(&target);
                return Err(error);
            }
            return Ok(document);
        }
        if let Err(error) = copy_journals(source, &target) {
            let _ = mat::remove_tournament(&target);
            return Err(error);
        }
        state.publish_secretary(target)?;
        Ok(document)
    })
}

#[tauri::command(async)]
pub fn secretary_import_xlsx(
    app: AppHandle,
    kind: WorkbookKind,
) -> Result<Option<WorkbookImport>, String> {
    let Some(path) = file_dialog(&app).add_filter("Excel", &["xlsx"]).pick_file() else {
        return Ok(None);
    };
    secretary_excel::import(&path, kind, SystemClock.now().0).map(Some)
}

#[tauri::command(async)]
pub fn preview_secretary_workbook(
    app: AppHandle,
) -> Result<Option<secretary_excel::WorkbookPreview>, String> {
    let Some(path) = file_dialog(&app)
        .add_filter("Excel / CSV", &["xlsx", "csv"])
        .pick_file()
    else {
        return Ok(None);
    };
    secretary_excel::preview(&path).map(Some)
}

#[tauri::command(async)]
pub fn import_mapped_secretary_workbook(
    preview: secretary_excel::WorkbookPreview,
    sheet: usize,
    header_row: u32,
    mapping: std::collections::BTreeMap<String, u32>,
    region: String,
    kind: WorkbookKind,
) -> Result<WorkbookImport, String> {
    secretary_excel::import_mapped(
        preview,
        sheet,
        header_row,
        mapping,
        region,
        kind,
        SystemClock.now().0,
    )
}

#[tauri::command(async)]
pub fn secretary_export_xlsx(
    app: AppHandle,
    workbook: WorkbookImport,
    confirmed: Option<bool>,
) -> Result<bool, String> {
    if matches!(&workbook, WorkbookImport::Ldj(file) if !file.rows.is_empty())
        && confirmed != Some(true)
    {
        return Err("secretary.errors.confirmDocuments".into());
    }
    let Some(path) = file_dialog(&app)
        .add_filter("Excel", &["xlsx"])
        .set_file_name("ChampTKD.xlsx")
        .save_file()
    else {
        return Ok(false);
    };
    if !path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("xlsx"))
    {
        return Err("secretary.errors.workbookExtension".into());
    }
    secretary_excel::export(&path, &workbook)?;
    Ok(true)
}

#[tauri::command(async)]
pub fn secretary_export_bracket_png(
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<Option<usize>, String> {
    let source = state.secretary_path()?;
    require_report_officials(&source)?;
    let Some(folder) = file_dialog(&app).pick_folder() else {
        return Ok(None);
    };
    crate::secretary_bracket_png::export(&source, &folder).map(Some)
}

fn report_officials(source: &Path) -> Result<champ_store::ReportOfficials, String> {
    champ_store::Store::open_read_only(source)
        .and_then(|store| store.load_report_officials())
        .map_err(|error| error.to_string())
}

fn require_report_officials(source: &Path) -> Result<champ_store::ReportOfficials, String> {
    let officials = report_officials(source)?;
    if !officials.is_complete() {
        return Err("secretary.errors.reportOfficialsRequired".into());
    }
    Ok(officials)
}

fn mat_report_source(state: &AppState) -> Result<PathBuf, String> {
    let current = state.current();
    current
        .practice_source
        .filter(|path| path.is_file())
        .or(current.last_tournament)
        .ok_or_else(|| "the mat is not open yet".to_owned())
}

#[tauri::command(async)]
pub fn mat_report_officials(
    state: tauri::State<AppState>,
) -> Result<champ_store::ReportOfficials, String> {
    let _actions = lock(&state.mat_actions);
    require_report_officials(&mat_report_source(&state)?)
}

#[tauri::command(async)]
pub fn secretary_save_report_officials(
    state: tauri::State<AppState>,
    mut officials: champ_store::ReportOfficials,
) -> Result<champ_store::ReportOfficials, String> {
    officials.chief_judge = officials.chief_judge.trim().to_owned();
    officials.chief_secretary = officials.chief_secretary.trim().to_owned();
    if !officials.is_complete() {
        return Err("secretary.errors.reportOfficialsRequired".into());
    }
    if [&officials.chief_judge, &officials.chief_secretary]
        .into_iter()
        .any(|name| name.chars().count() > 120 || name.chars().any(char::is_control))
    {
        return Err("secretary.errors.reportOfficialsInvalid".into());
    }
    let _actions = lock(&state.mat_actions);
    let source = state.secretary_path()?;
    champ_store::Store::open(&source)
        .and_then(|mut store| store.save_report_officials(&officials))
        .map_err(|error| error.to_string())?;
    Ok(officials)
}

#[tauri::command(async)]
pub fn secretary_export_result_brackets(
    app: AppHandle,
    state: tauri::State<AppState>,
    division: Option<String>,
) -> Result<Option<usize>, String> {
    let source = state.secretary_path()?;
    let division = division
        .map(|id| {
            id.parse::<i64>()
                .ok()
                .filter(|value| *value > 0)
                .map(DivisionId)
                .ok_or_else(|| "print.bracket.selectionChanged".to_owned())
        })
        .transpose()?;
    require_report_officials(&source)?;
    let Some(folder) = file_dialog(&app).pick_folder() else {
        return Ok(None);
    };
    crate::secretary_bracket_png::export_results(&source, &folder, division).map(Some)
}

#[tauri::command(async)]
pub fn secretary_print_brackets(
    state: tauri::State<AppState>,
    division_ids: Vec<String>,
) -> Result<Vec<secretary::PrintableBracket>, String> {
    let lang = match state.current().language {
        Language::Ru => Lang::Ru,
        Language::En => Lang::En,
    };
    let source = state.secretary_path()?;
    require_report_officials(&source)?;
    secretary::print_brackets(&source, division_ids, lang)
}

#[tauri::command(async)]
pub fn secretary_export_vk_coach(
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<Option<PathBuf>, String> {
    let source = state.secretary_path()?;
    let Some(folder) = file_dialog(&app).pick_folder() else {
        return Ok(None);
    };
    crate::vk_coach_export::export(&source, &folder).map(Some)
}

#[tauri::command(async)]
pub fn secretary_push_eta_webhook(url: String, payload: String) -> Result<(), String> {
    let parsed =
        reqwest::Url::parse(url.trim()).map_err(|e| format!("Invalid webhook URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Webhook URL must use http:// or https://".into());
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .post(parsed)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(payload)
        .send()
        .map_err(|e| format!("Webhook request failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Webhook returned HTTP {}",
            response.status().as_u16()
        ));
    }
    Ok(())
}

#[tauri::command(async)]
pub fn export_diagnostics_logs(
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<Option<PathBuf>, String> {
    let Some(path) = file_dialog(&app)
        .add_filter("Log", &["log", "txt"])
        .set_file_name("champtkd-diagnostics.log")
        .save_file()
    else {
        return Ok(None);
    };
    let ips: Vec<String> = lan::all_local_ips()
        .into_iter()
        .map(|ip| ip.to_string())
        .collect();
    let phone = state.phone_remotes.status();
    let log_dir = state.data_dir.join("logs");
    let logs = crate::logging::read_diagnostics_snapshot(&log_dir);
    let mut report = String::new();
    report.push_str(&format!(
        "ChampTKD v{} diagnostics ({} {})\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    report.push_str(&format!("Logs folder: {}\n", log_dir.display()));
    report.push_str(&format!("Detected LAN IPs: {}\n", ips.join(", ")));
    if let Some(p) = phone {
        report.push_str(&format!(
            "Phone server: running={} port={} addresses={:?} viewers={}\n",
            p.running, p.port, p.addresses, p.call_sheet_viewers
        ));
    } else {
        report.push_str("Phone server: stopped\n");
    }
    report.push('\n');
    report.push_str(&logs);
    std::fs::write(&path, report).map_err(|e| e.to_string())?;
    Ok(Some(path))
}

#[tauri::command(async)]
pub fn secretary_export_protocol(
    app: AppHandle,
    state: tauri::State<AppState>,
    final_results: bool,
    confirmed: bool,
) -> Result<bool, String> {
    if !confirmed {
        return Err("secretary.errors.confirmDocuments".into());
    }
    let source = state.secretary_path()?;
    require_report_officials(&source)?;
    let name = if final_results {
        "Итоговый протокол.xlsx"
    } else {
        "Общий протокол.xlsx"
    };
    let Some(path) = file_dialog(&app)
        .add_filter("Excel", &["xlsx"])
        .set_file_name(name)
        .save_file()
    else {
        return Ok(false);
    };
    let path = if path.extension().is_none() {
        path.with_extension("xlsx")
    } else {
        path
    };
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx"))
    {
        return Err("secretary.errors.workbookExtension".into());
    }
    crate::secretary_protocol::export(&source, &path, final_results)?;
    Ok(true)
}

#[tauri::command(async)]
pub fn secretary_registered_workbooks(
    state: tauri::State<AppState>,
    kind: WorkbookKind,
) -> Result<Vec<WorkbookImport>, String> {
    let _actions = lock(&state.mat_actions);
    secretary::registered_workbooks(&state.secretary_path()?, kind)
}

fn protest_language(state: &AppState) -> Lang {
    match state.current().language {
        Language::Ru => Lang::Ru,
        Language::En => Lang::En,
    }
}

fn protest_result_scope(state: &AppState, path: &Path) -> ResultChangeScope {
    let canonical = path.canonicalize().ok();
    let mut files = std::iter::once(path).chain(canonical.as_deref());
    if files
        .clone()
        .any(|file| file.with_extension("mat").exists())
        || lock(&state.lan_client).as_ref().is_some_and(|client| {
            client.path == path
                || same_tournament_file(Some(&client.path), Some(path)) == Some(true)
        })
    {
        ResultChangeScope::MatCopy
    } else if state.check_bracket_shared(path, 0).is_err() || files.any(lan::has_paired_mats) {
        ResultChangeScope::UnassignedOnly
    } else {
        ResultChangeScope::Local
    }
}

#[tauri::command(async)]
pub fn secretary_protests(
    state: tauri::State<'_, AppState>,
) -> Result<crate::secretary_protests::ProtestView, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.secretary_path()?;
    crate::secretary_protests::view(
        &path,
        protest_language(&state),
        protest_result_scope(&state, &path),
    )
}

#[tauri::command(async)]
pub fn secretary_file_protest(
    state: tauri::State<'_, AppState>,
    input: crate::secretary_protests::FileProtest,
) -> Result<crate::secretary_protests::ProtestView, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.secretary_path()?;
    let lang = protest_language(&state);
    crate::secretary_protests::file(&path, lang, input, SystemClock.now().0)?;
    crate::secretary_protests::view(&path, lang, protest_result_scope(&state, &path))
}

#[tauri::command(async)]
pub fn secretary_decide_protest(
    state: tauri::State<'_, AppState>,
    input: crate::secretary_protests::DecideProtest,
) -> Result<crate::secretary_protests::ProtestView, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.secretary_path()?;
    let scope = protest_result_scope(&state, &path);
    let changed = input.changes_result();
    crate::secretary_protests::decide_reviewed(&path, input, SystemClock.now().0, scope)?;
    if changed {
        if let Some(open) = state.current().last_tournament.filter(|open| {
            open == &path
                || path
                    .canonicalize()
                    .ok()
                    .is_some_and(|file| open.canonicalize().ok().as_ref() == Some(&file))
        }) {
            state.refresh_received_bracket(&open);
        }
    }
    crate::secretary_protests::view(&path, protest_language(&state), scope)
}

#[tauri::command(async)]
pub fn secretary_preview_protest(
    state: tauri::State<'_, AppState>,
    input: crate::secretary_protests::PreviewProtest,
) -> Result<champ_store::SecretaryProtestImpact, String> {
    state.wait_started();
    let _actions = lock(&state.mat_actions);
    let path = state.secretary_path()?;
    crate::secretary_protests::preview(&path, input, protest_result_scope(&state, &path))
}

#[tauri::command(async)]
pub fn secretary_export_protests(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    workspace: String,
) -> Result<bool, String> {
    state.wait_started();
    let source = state.secretary_path()?;
    crate::secretary_protests::check_workspace(&source, &workspace)?;
    require_report_officials(&source)?;
    let name = match protest_language(&state) {
        Lang::Ru => "Журнал протестов.xlsx",
        Lang::En => "Protest log.xlsx",
    };
    let Some(target) = file_dialog(&app)
        .add_filter("Excel", &["xlsx"])
        .set_file_name(name)
        .save_file()
    else {
        return Ok(false);
    };
    let target = if target.extension().is_none() {
        target.with_extension("xlsx")
    } else {
        target
    };
    if !target
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx"))
    {
        return Err("secretary.errors.workbookExtension".into());
    }
    let _actions = lock(&state.mat_actions);
    let source = state.secretary_path()?;
    crate::secretary_protests::check_workspace(&source, &workspace)?;
    crate::secretary_protest_export::export(&source, &target)?;
    Ok(true)
}

#[tauri::command(async)]
pub fn secretary_results(
    state: tauri::State<AppState>,
) -> Result<crate::secretary_reports::ResultsReport, String> {
    let _actions = lock(&state.mat_actions);
    let lang = match state.current().language {
        Language::Ru => Lang::Ru,
        Language::En => Lang::En,
    };
    crate::secretary_reports::load(&state.secretary_path()?, lang)
}

#[tauri::command(async)]
pub fn secretary_statistics(
    state: tauri::State<AppState>,
) -> Result<crate::secretary_statistics::Statistics, String> {
    let _actions = lock(&state.mat_actions);
    let lang = match state.current().language {
        Language::Ru => Lang::Ru,
        Language::En => Lang::En,
    };
    crate::secretary_statistics::load(&state.secretary_path()?, lang)
}

#[tauri::command(async)]
pub fn secretary_call_sheet(
    state: tauri::State<AppState>,
    mat: Option<u16>,
    limit: Option<usize>,
) -> Result<SignedReport<CallSheetView>, String> {
    let path = state.secretary_path()?;
    let store = champ_store::Store::open(&path).map_err(|error| error.to_string())?;
    let lang = match state.current().language {
        Language::Ru => Lang::Ru,
        Language::En => Lang::En,
    };
    let report = champ_mat::MatSession::tournament_call_sheet(&store, lang, mat, limit)
        .map_err(|error| error.to_string())?;
    let officials = store
        .load_report_officials()
        .map_err(|error| error.to_string())?;
    Ok(SignedReport { report, officials })
}

#[derive(Serialize)]
pub struct SignedReport<T> {
    #[serde(flatten)]
    report: T,
    officials: champ_store::ReportOfficials,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryBackupReport {
    missing_journals: usize,
}

#[tauri::command(async)]
pub fn secretary_export_tournament(
    app: AppHandle,
    state: tauri::State<AppState>,
    confirmed: bool,
) -> Result<Option<SecretaryBackupReport>, String> {
    if !confirmed {
        return Err("secretary.errors.confirmDocuments".into());
    }
    let Some(target) = file_dialog(&app)
        .add_filter("ChampTKD Backup Archive", &["zip"])
        .add_filter("ChampTKD Database", &["champ"])
        .set_file_name("tournament-backup.zip")
        .save_file()
    else {
        return Ok(None);
    };
    let target = if target.extension().is_none() {
        target.with_extension("zip")
    } else {
        target
    };
    state.wait_started();
    state.mutate_secretary(app, false, |source| {
        let store = champ_store::Store::open(source).map_err(|error| error.to_string())?;
        if store
            .load_mat_state()
            .map_err(|error| error.to_string())?
            .is_some_and(|state| state.on_board)
        {
            return Err("secretary.errors.activeBoutExport".into());
        }
        if target
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            let journals = mat::journals_dir(source);
            if journals.is_dir() {
                if let (Ok(source_dir), Ok(target_dir)) = (
                    journals.canonicalize(),
                    target
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .canonicalize(),
                ) {
                    if target_dir.starts_with(source_dir) {
                        return Err("secretary.errors.backupInsideJournals".into());
                    }
                }
            }
            let missing_journals = missing_backup_journals(source, &journals)?;
            champ_store::backup::pack_archive(
                source,
                journals.is_dir().then_some(journals.as_path()),
                &target,
            )
            .map_err(|e| e.to_string())?;
            Ok(Some(SecretaryBackupReport { missing_journals }))
        } else {
            copy_tournament_with_journals(source, &target).map(Some)
        }
    })
}

#[tauri::command(async)]
pub fn secretary_import_journals(
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<Option<crate::secretary_journals::ImportReport>, String> {
    state.wait_started();
    let db = state.secretary_path()?;
    let Some(folder) = file_dialog(&app).pick_folder() else {
        return Ok(None);
    };
    if state.secretary_path()? != db {
        return Err("secretary.errors.failed".into());
    }
    crate::secretary_journals::import(&db, &folder).map(Some)
}

/// Publish the database only after its available journals have been copied. Existing targets are
/// never overwritten; cleanup is limited to the journal directory this call created exclusively.
fn copy_tournament_with_journals(
    source: &Path,
    target: &Path,
) -> Result<SecretaryBackupReport, String> {
    let journals = mat::journals_dir(source);
    let destination = mat::journals_dir(target);
    if target.try_exists().map_err(|e| e.to_string())?
        || destination.try_exists().map_err(|e| e.to_string())?
    {
        return Err("secretary.errors.exists".into());
    }
    let has_journals = match std::fs::symlink_metadata(&journals) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => true,
        Ok(_) => return Err("Unsupported journal entry".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.to_string()),
    };
    if has_journals {
        let source_dir = journals.canonicalize().map_err(|error| error.to_string())?;
        let target_dir = target
            .parent()
            .ok_or("secretary.errors.failed")?
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if target_dir.starts_with(source_dir) {
            return Err("secretary.errors.backupInsideJournals".into());
        }
    }
    let snapshot = tournament_snapshot(source, target)?;
    if has_journals {
        std::fs::create_dir(&destination).map_err(|e| e.to_string())?;
    }
    let result = (|| {
        if has_journals {
            copy_journal_contents(&journals, &destination).map_err(|e| e.to_string())?;
        }
        let missing_journals = missing_backup_journals(snapshot.path(), &destination)?;
        snapshot
            .persist_noclobber(target)
            .map_err(|error| error.to_string())?;
        Ok(SecretaryBackupReport { missing_journals })
    })();
    if result.is_err() && has_journals {
        let _ = std::fs::remove_dir_all(&destination);
    }
    result
}

/// Count exact file references in the database being published. A repeated reference can
/// belong to multiple result rows, and a filename alone can recur in different divisions.
fn missing_backup_journals(snapshot: &Path, journals: &Path) -> Result<usize, String> {
    let db =
        rusqlite::Connection::open_with_flags(snapshot, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| error.to_string())?;
    let mut query = db
        .prepare("SELECT DISTINCT division_id, journal FROM mat_outbox WHERE journal <> ''")
        .map_err(|error| error.to_string())?;
    let files = query
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| error.to_string())?;
    let mut missing = 0;
    for file in files {
        let (division, name) = file.map_err(|error| error.to_string())?;
        // Journal references are filenames, never relative paths or Windows stream names.
        if name.ends_with('.')
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
        {
            missing += 1;
            continue;
        }
        let path = journals.join(division.to_string()).join(name);
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => missing += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => missing += 1,
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(missing)
}

pub(crate) fn copy_tournament(source: &Path, target: &Path) -> Result<(), String> {
    tournament_snapshot(source, target)?
        .persist_noclobber(target)
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn tournament_snapshot(source: &Path, target: &Path) -> Result<tempfile::NamedTempFile, String> {
    let connection =
        rusqlite::Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| error.to_string())?;
    let _ = connection.busy_timeout(std::time::Duration::from_secs(5));
    if target.exists() {
        return Err("secretary.errors.exists".into());
    }
    let parent = target.parent().ok_or("secretary.errors.failed")?;
    let temporary = tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    let temporary_name = temporary.path().to_str().ok_or("secretary.errors.failed")?;
    connection
        .execute("VACUUM INTO ?1", [temporary_name])
        .map_err(|error| error.to_string())?;
    Ok(temporary)
}

fn copy_journals(source: &Path, target: &Path) -> Result<(), String> {
    let source = mat::journals_dir(source);
    if source.exists() {
        let destination = mat::journals_dir(target);
        std::fs::create_dir(&destination).map_err(|error| error.to_string())?;
        copy_journal_contents(&source, &destination).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn copy_journal_contents(source: &Path, target: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let destination = target.join(entry.file_name());
        if kind.is_dir() {
            std::fs::create_dir(&destination)?;
            copy_journal_contents(&entry.path(), &destination)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), destination)?;
        } else {
            return Err(std::io::Error::other("Unsupported journal entry"));
        }
    }
    Ok(())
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
    if matches!(
        cmd,
        MatCommand::Press(_) | MatCommand::SetJudgeSource { .. } | MatCommand::ClearHybridOverrides
    ) {
        // High-frequency scoring/timekeeper presses and hybrid seat switches must never stall
        // behind secretary exports or LAN synchronization.
        let handle = state
            .mat_handle()
            .map_err(|e| CommandError::new("NotOpen", &e))?;
        handle.command(cmd)?;
        return Ok(());
    }
    let _action = lock(&state.mat_actions);
    let handle = state
        .mat_handle()
        .map_err(|e| CommandError::new("NotOpen", &e))?;
    let placing_bout = matches!(cmd, MatCommand::ShowOnBoard);
    let result_confirmed = matches!(
        cmd,
        MatCommand::ConfirmResult { .. } | MatCommand::AwardVictory { .. }
    );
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
    if result_confirmed {
        if let Some(client) = current_lan_client(&state) {
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(error) = client.send() {
                    tracing::warn!("the mat's result could not reach the secretary: {error}");
                }
            });
        }
    }
    if placing_bout {
        // The command may return before the coalesced operator event is sent.
        let mut equipment = equipment::lock(&state.equipment);
        if equipment.set_bout_on_board(true) {
            mat::emit_board(&app, equipment.presentation());
        }
    }
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretaryLiveMatContext {
    tournament_name: String,
    same_workspace: Option<bool>,
}

fn same_tournament_file(mat: Option<&Path>, secretary: Option<&Path>) -> Option<bool> {
    Some(mat?.canonicalize().ok()? == secretary?.canonicalize().ok()?)
}

#[tauri::command(async)]
pub fn secretary_live_mat_context(
    state: tauri::State<AppState>,
) -> Option<SecretaryLiveMatContext> {
    let _actions = lock(&state.mat_actions);
    let view = state.mat_handle().ok()?.operator_view()?;
    let settings = state.current();
    Some(SecretaryLiveMatContext {
        tournament_name: view.tournament_name,
        same_workspace: same_tournament_file(
            settings.last_tournament.as_deref(),
            settings.secretary_tournament.as_deref(),
        ),
    })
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
) -> Result<SignedReport<CallSheetView>, String> {
    let _actions = lock(&state.mat_actions);
    let report = state
        .mat_handle()?
        .call_sheet(limit)
        .map_err(|e| e.to_string())?;
    let officials = report_officials(&mat_report_source(&state)?)?;
    Ok(SignedReport { report, officials })
}

#[tauri::command(async)]
pub fn get_bout_protocol(
    state: tauri::State<AppState>,
    division: DivisionId,
    key: BoutKey,
) -> Result<SignedReport<ProtocolView>, String> {
    let _actions = lock(&state.mat_actions);
    let report = state
        .mat_handle()?
        .bout_protocol(division, key)
        .map_err(|e| e.to_string())?;
    let officials = report_officials(&mat_report_source(&state)?)?;
    Ok(SignedReport { report, officials })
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
pub fn phone_server_status(
    state: tauri::State<AppState>,
) -> Option<champ_phone::PhoneServerStatus> {
    state.phone_remotes.status()
}

fn escape_wifi_qr_field(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '\\' | ';' | ',' | '"' | ':') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn build_wifi_qr_payload(ssid: &str, password: &str, hidden: bool) -> Result<String, String> {
    let ssid = ssid.trim();
    if ssid.is_empty() || ssid.len() > 128 || password.len() > 128 {
        return Err("Invalid Wi-Fi credentials".into());
    }
    let esc_ssid = escape_wifi_qr_field(ssid);
    let hidden_flag = if hidden { "H:true;" } else { "" };
    if password.is_empty() {
        Ok(format!("WIFI:T:nopass;S:{esc_ssid};{hidden_flag};"))
    } else {
        let esc_pass = escape_wifi_qr_field(password);
        Ok(format!(
            "WIFI:T:WPA;S:{esc_ssid};P:{esc_pass};{hidden_flag};"
        ))
    }
}

#[tauri::command(async)]
pub fn phone_wifi_qr(
    ssid: String,
    password: String,
    hidden: Option<bool>,
) -> Result<String, String> {
    let payload = build_wifi_qr_payload(&ssid, &password, hidden.unwrap_or(false))?;
    champ_phone::qr::render_svg(&payload).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn phone_current_wifi_ssid() -> Option<String> {
    #[cfg(windows)]
    {
        use std::{os::windows::process::CommandExt, process::Command};
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = Command::new("cmd")
            .args(["/c", "chcp 65001 >nul && netsh wlan show interfaces"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("SSID") {
                if let Some((_, val)) = rest.split_once(':') {
                    let ssid = val.trim();
                    if !ssid.is_empty() && !ssid.contains('\u{FFFD}') {
                        return Some(ssid.to_owned());
                    }
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[tauri::command(async)]
pub fn start_phone_server(
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<champ_phone::PhoneServerStatus, String> {
    let _actions = lock(&state.mat_actions);
    let app_for_cmd = app.clone();
    let scope = state.phone_remotes.command_scope();
    let sink: champ_phone::CommandSink = Arc::new(move |cmd| {
        let current = app_for_cmd.state::<AppState>();
        let handle = current.mat_handle()?;
        // Check after acquiring this particular handle. An old request
        // could have waited for open_in to replace the entire tournament.
        if !scope.ptr_eq(&current.phone_remotes.command_scope()) {
            return Err("seat_released".into());
        }
        handle.command(cmd).map_err(|e| match e {
            champ_mat::MatError::NoAnswer | champ_mat::MatError::CommandFault => {
                "press_uncertain".into()
            }
            champ_mat::MatError::NotOnBoard => "no_bout".into(),
            champ_mat::MatError::PhoneRejected(code) => code.into(),
            _ => "mat_refused".into(),
        })
    });
    state.phone_remotes.start(app, sink)
}

#[tauri::command(async)]
pub fn stop_phone_server(state: tauri::State<AppState>) {
    let _actions = lock(&state.mat_actions);
    state.phone_remotes.stop();
    if let Ok(handle) = state.mat_handle() {
        if handle.command(MatCommand::PhoneDisconnected(None)).is_err() {
            tracing::warn!(target: "champtkd_mat", "phone server stopped, check judge sources on the mat");
        }
    }
}

#[tauri::command(async)]
pub fn set_phone_server_options(
    state: tauri::State<AppState>,
    locked: Option<bool>,
    allow_timekeeper: Option<bool>,
    auto_hybrid: Option<bool>,
) -> Result<champ_phone::PhoneServerStatus, String> {
    state
        .phone_remotes
        .set_options(locked, allow_timekeeper, auto_hybrid)
}

#[tauri::command(async)]
pub fn kick_phone_role(
    state: tauri::State<AppState>,
    role: champ_phone::PhoneRole,
) -> Result<champ_phone::PhoneServerStatus, String> {
    state.phone_remotes.kick_role(role)
}

#[tauri::command(async)]
pub fn get_phone_attendance(state: tauri::State<AppState>) -> crate::phone_remotes::MatAttendance {
    state.phone_remotes.attendance()
}

#[tauri::command(async)]
pub fn set_phone_attendance(
    state: tauri::State<AppState>,
    scope: u64,
    key: String,
    status: Option<champ_phone::AttendanceStatus>,
    revision: u64,
) -> Result<crate::phone_remotes::MatAttendance, String> {
    let _actions = lock(&state.mat_actions);
    state
        .phone_remotes
        .set_attendance(scope, &key, status, revision)
}

#[tauri::command(async)]
pub fn clear_phone_attendance(
    state: tauri::State<AppState>,
    key: String,
    revision: u64,
) -> Result<champ_phone::PhoneServerStatus, String> {
    state.phone_remotes.clear_attendance(&key, revision)
}

#[tauri::command(async)]
pub fn regenerate_phone_pin(
    state: tauri::State<AppState>,
) -> Result<champ_phone::PhoneServerStatus, String> {
    state.phone_remotes.regenerate_pin()
}

#[tauri::command(async)]
pub fn equipment_status(app: AppHandle, state: tauri::State<AppState>) -> EquipmentStatus {
    let (ports, no_driver) = lock(&state.port_inventory).read();
    let settings = state.current();
    let (link, active_judges, handset_check, test_picture, simulation_allowed) = {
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
        if equipment.has_picture() {
            mat::emit_board(&app, equipment.presentation());
        }
        (
            link,
            equipment.active_judges(),
            equipment.handset_check(),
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
        handset_check,
        test_picture,
        simulation_allowed,
        winner_display: settings.winner_display,
        device: settings.device,
        animations: settings.animations,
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

#[tauri::command(async)]
pub fn check_handsets(
    state: tauri::State<AppState>,
    action: equipment::HandsetAction,
    expected: Option<JudgeId>,
) -> Result<(), CommandError> {
    let _action = lock(&state.mat_actions);
    equipment::lock(&state.equipment).check_handsets(action, expected)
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
    #[test]
    fn secretary_transfer_targets_its_own_workspace_without_promoting_a_client() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace.champ");
        let other = dir.path().join("other.champ");
        std::fs::write(&workspace, []).unwrap();
        std::fs::write(&other, []).unwrap();
        let state = |last_tournament| {
            AppState::new(
                dir.path().to_owned(),
                dir.path().to_owned(),
                Settings {
                    secretary_tournament: Some(workspace.clone()),
                    last_tournament,
                    ..Settings::default()
                },
            )
        };
        assert_eq!(secretary_transfer_path(&state(None)).unwrap(), workspace);
        assert_eq!(
            secretary_transfer_path(&state(Some(other.clone()))).unwrap(),
            workspace
        );
        std::fs::write(other.with_extension("mat"), []).unwrap();
        assert_eq!(
            secretary_transfer_path(&state(Some(other))).unwrap_err(),
            "operator.assignment.hostOnly"
        );
        std::fs::write(workspace.with_extension("mat"), []).unwrap();
        assert_eq!(
            secretary_transfer_path(&state(None)).unwrap_err(),
            "operator.assignment.hostOnly"
        );
    }

    #[test]
    fn protest_scope_distinguishes_a_local_tournament_the_head_and_a_mat_copy() {
        let root = tempfile::tempdir().unwrap();
        let state = AppState::new(
            root.path().to_owned(),
            root.path().to_owned(),
            Settings::default(),
        );
        let tournament = root.path().join("rounds.champ");
        std::fs::write(&tournament, b"tournament").unwrap();
        assert_eq!(
            protest_result_scope(&state, &tournament),
            ResultChangeScope::Local
        );
        std::fs::write(
            tournament.with_extension("lan"),
            br#"{"code":"test-code","mats":{"1":"test-session"}}"#,
        )
        .unwrap();
        assert_eq!(
            protest_result_scope(&state, &tournament),
            ResultChangeScope::UnassignedOnly
        );
        std::fs::write(tournament.with_extension("mat"), b"saved mat pairing").unwrap();
        assert_eq!(
            protest_result_scope(&state, &tournament),
            ResultChangeScope::MatCopy
        );
    }

    #[test]
    fn live_tournament_relation_compares_files_instead_of_tournament_names() {
        let root = tempfile::tempdir().unwrap();
        let other = root.path().join("other");
        std::fs::create_dir(&other).unwrap();
        let mat = root.path().join("same.champ");
        let secretary = other.join("same.champ");
        std::fs::write(&mat, b"same name").unwrap();
        std::fs::write(&secretary, b"same name").unwrap();
        assert_eq!(same_tournament_file(Some(&mat), Some(&mat)), Some(true));
        assert_eq!(
            same_tournament_file(Some(&mat), Some(&secretary)),
            Some(false)
        );
        assert_eq!(same_tournament_file(Some(&mat), None), None);
    }

    #[test]
    fn lan_status_announces_repeated_failures_and_clears_after_sync() {
        let failed = Err::<(), _>("timed out".to_owned());
        let mut failures = 0;
        let first = lan_sync_status(None, &mut failures, &failed);
        assert_eq!(first, None);
        let retry = lan_sync_status(first, &mut failures, &failed);
        assert_eq!(retry, Some(LAN_SYNC_RETRYING));
        assert_eq!(lan_sync_status(retry, &mut failures, &Ok(())), None);
        assert_eq!(lan_sync_status(None, &mut failures, &failed), None);
        assert_eq!(
            lan_sync_status(Some(lan::BRACKET_CONFLICT), &mut failures, &failed),
            Some(lan::BRACKET_CONFLICT)
        );
    }

    #[test]
    fn copy_based_roster_edits_refuse_running_or_paired_lan_tournaments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tournament.champ");
        let other = dir.path().join("other.champ");
        std::fs::write(&path, []).unwrap();
        std::fs::write(&other, []).unwrap();
        assert!(check_secretary_replacement(&path, Some(&other)).is_ok());
        assert!(check_secretary_replacement(&path, Some(&path)).is_err());

        // Connected mats can still have offline results after the host has closed.
        let pairing = path.with_extension("lan");
        std::fs::write(&pairing, r#"{"code":"123456","mats":{"2":"session"}}"#).unwrap();
        assert_eq!(
            check_secretary_replacement(&path, None).unwrap_err(),
            "secretary.errors.sharedRoster"
        );
        std::fs::write(&pairing, r#"{"code":"123456","mats":{}}"#).unwrap();
        assert!(check_secretary_replacement(&path, None).is_ok());
    }

    #[test]
    fn complete_backup_preserves_database_and_nested_bout_journals() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.champ");
        let target = dir.path().join("backup.champ");
        let connection = rusqlite::Connection::open(&source).unwrap();
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE marker (value TEXT);
                 INSERT INTO marker VALUES ('confirmed result');
                 CREATE TABLE mat_outbox (division_id INTEGER, journal TEXT);
                 INSERT INTO mat_outbox VALUES (17,'bout.jsonl');",
            )
            .unwrap();
        let journal = mat::journals_dir(&source).join("17");
        std::fs::create_dir_all(&journal).unwrap();
        std::fs::write(journal.join("bout.jsonl"), "recorded bout\n").unwrap();

        let report = copy_tournament_with_journals(&source, &target).unwrap();
        assert_eq!(report.missing_journals, 0);
        let copy = rusqlite::Connection::open(&target).unwrap();
        let value: String = copy
            .query_row("SELECT value FROM marker", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "confirmed result");
        assert_eq!(
            std::fs::read_to_string(mat::journals_dir(&target).join("17/bout.jsonl")).unwrap(),
            "recorded bout\n"
        );
        assert!(copy_tournament_with_journals(&source, &target).is_err());
        assert_eq!(
            std::fs::read_to_string(journal.join("bout.jsonl")).unwrap(),
            "recorded bout\n"
        );
    }

    #[test]
    fn backup_counts_distinct_missing_references_without_discarding_results() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.champ");
        let target = dir.path().join("backup.champ");
        let connection = rusqlite::Connection::open(&source).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE mat_outbox (division_id INTEGER, journal TEXT);
                 INSERT INTO mat_outbox VALUES
                     (17,'bout-00001-123.jnl'), (17,'bout-00001-123.jnl'),
                     (18,'bout-00001-123.jnl'), (18,'bout-00001-123.jnl'),
                     (17,''), (17,'../bout-00002-123.jnl');",
            )
            .unwrap();
        let journals = mat::journals_dir(&source);
        std::fs::create_dir_all(journals.join("17")).unwrap();
        std::fs::write(journals.join("17/bout-00001-123.jnl"), b"local journal").unwrap();
        std::fs::write(
            journals.join("bout-00002-123.jnl"),
            b"not a valid reference",
        )
        .unwrap();

        let report = copy_tournament_with_journals(&source, &target).unwrap();
        assert_eq!(report.missing_journals, 2);
        let copy = rusqlite::Connection::open(&target).unwrap();
        assert_eq!(
            copy.query_row("SELECT COUNT(*) FROM mat_outbox", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            6
        );
        assert_eq!(
            std::fs::read(mat::journals_dir(&target).join("17/bout-00001-123.jnl")).unwrap(),
            b"local journal"
        );
    }

    #[test]
    fn backup_refuses_a_destination_inside_the_source_journals() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.champ");
        let journals = mat::journals_dir(&source);
        let nested = journals.join("17");
        std::fs::create_dir_all(&nested).unwrap();
        let target = nested.join("backup.champ");
        let original = nested.join("bout-00001-123.jnl");
        std::fs::write(&original, b"journal").unwrap();

        assert_eq!(
            copy_tournament_with_journals(&source, &target).unwrap_err(),
            "secretary.errors.backupInsideJournals"
        );
        assert!(!target.exists());
        assert!(!mat::journals_dir(&target).exists());
        assert_eq!(std::fs::read(original).unwrap(), b"journal");
    }

    #[test]
    fn backup_refuses_an_existing_journal_directory_without_touching_it() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.champ");
        let target = dir.path().join("backup.champ");
        let destination = mat::journals_dir(&target);
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(destination.join("keep"), "existing").unwrap();
        assert!(copy_tournament_with_journals(&source, &target).is_err());
        assert!(!target.exists());
        assert_eq!(
            std::fs::read_to_string(destination.join("keep")).unwrap(),
            "existing"
        );
    }

    #[test]
    fn backup_cleans_only_its_new_journals_if_database_copy_fails() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("invalid.champ");
        let target = dir.path().join("backup.champ");
        std::fs::write(&source, "not sqlite").unwrap();
        let journals = mat::journals_dir(&source);
        std::fs::create_dir(&journals).unwrap();
        std::fs::write(journals.join("bout.jsonl"), "keep source").unwrap();
        assert!(copy_tournament_with_journals(&source, &target).is_err());
        assert!(!target.exists());
        assert!(!mat::journals_dir(&target).exists());
        assert_eq!(
            std::fs::read_to_string(journals.join("bout.jsonl")).unwrap(),
            "keep source"
        );
    }

    #[test]
    fn correction_copy_preserves_nested_journals_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.champ");
        let target = dir.path().join("corrected.champ");
        let journal = super::mat::journals_dir(&source).join("17");
        std::fs::create_dir_all(&journal).unwrap();
        std::fs::write(journal.join("bout.jsonl"), "recorded bout\n").unwrap();
        super::copy_journals(&source, &target).unwrap();
        let copied = super::mat::journals_dir(&target).join("17/bout.jsonl");
        assert_eq!(std::fs::read_to_string(&copied).unwrap(), "recorded bout\n");
        std::fs::write(journal.join("bout.jsonl"), "changed source").unwrap();
        assert!(super::copy_journals(&source, &target).is_err());
        assert_eq!(std::fs::read_to_string(copied).unwrap(), "recorded bout\n");
    }

    use super::*;

    #[test]
    fn tournament_copy_includes_the_latest_wal_data_and_never_overwrites() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("tour.champ");
        let target = directory.path().join("copy.champ");
        let connection = rusqlite::Connection::open(&source).unwrap();
        connection.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE settings (name TEXT); INSERT INTO settings VALUES ('Original');").unwrap();
        copy_tournament(&source, &target).unwrap();
        connection
            .execute("UPDATE settings SET name = 'Updated'", [])
            .unwrap();
        assert!(copy_tournament(&source, &target).is_err());
        let copy = rusqlite::Connection::open(&target).unwrap();
        let name: String = copy
            .query_row("SELECT name FROM settings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(name, "Original");
    }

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
    fn former_mat_session_does_not_block_another_tournaments_monitor() {
        let d = tempfile::tempdir().unwrap();
        let st = state(d.path(), Language::Ru);
        let head = d.path().join("new.champ");
        let mat = d.path().join("former.champ");
        std::fs::write(&head, b"").unwrap();
        std::fs::write(&mat, b"").unwrap();
        std::fs::write(
            mat.with_extension("mat"),
            br#"{"address":"127.0.0.1:47831","code":"123456","mat":2}"#,
        )
        .unwrap();
        *lock(&st.lan_client) = Some(lan::Client::restored(mat.clone()).unwrap());
        lock(&st.settings).last_tournament = Some(mat.clone());
        lock(&st.settings).secretary_tournament = Some(head.clone());
        assert_eq!(st.monitor_path().unwrap(), head);
        lock(&st.settings).secretary_tournament = Some(mat);
        assert!(st.monitor_path().is_err());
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
    fn phone_wifi_qr_escapes_special_chars_and_rejects_empty_ssid() {
        assert_eq!(escape_wifi_qr_field(r"a;b,c:d\e"), r"a\;b\,c\:d\\e");
        assert!(phone_wifi_qr("  ".into(), "secret".into(), None).is_err());
        let svg = phone_wifi_qr("TP-Link_Hall".into(), "pass;word:1".into(), None).unwrap();
        assert!(svg.starts_with("<svg "));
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
    fn the_board_reads_only_its_display_settings() {
        let mut settings = Settings {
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
        settings.winner_display = settings::WinnerDisplay {
            seconds: Some(5),
            show_score: false,
        };
        assert_eq!(
            serde_json::to_value(BoardSettings::of(&settings)).unwrap(),
            serde_json::json!({"language": "en", "animations": false,
                "winnerDisplay": {"seconds": 5, "showScore": false}})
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

    #[test]
    fn wifi_qr_handles_open_hidden_cyrillic_and_special_characters() {
        // 4.2: Open network (no password)
        assert_eq!(
            build_wifi_qr_payload("Hall Free WiFi", "", false).unwrap(),
            "WIFI:T:nopass;S:Hall Free WiFi;;"
        );
        // 4.2: Hidden open network
        assert_eq!(
            build_wifi_qr_payload("HiddenHall", "", true).unwrap(),
            "WIFI:T:nopass;S:HiddenHall;H:true;;"
        );
        // 4.2: Special chars (;, :, \, ", ,) + Cyrillic + hidden WPA
        let payload = build_wifi_qr_payload(r#"Зал №1;Ковёр:2"#, r#"p;a:s\s,"w"#, true).unwrap();
        assert_eq!(
            payload,
            r#"WIFI:T:WPA;S:Зал №1\;Ковёр\:2;P:p\;a\:s\\s\,\"w;H:true;;"#
        );
        // SVG renders cleanly for complex payload
        let svg = phone_wifi_qr(
            r#"Зал №1;Ковёр:2"#.into(),
            r#"p;a:s\s,"w"#.into(),
            Some(true),
        )
        .unwrap();
        assert!(svg.contains("<svg"));
        // Rejects empty SSID and oversized credentials
        assert!(build_wifi_qr_payload("   ", "12345678", false).is_err());
        assert!(build_wifi_qr_payload(&"A".repeat(129), "12345678", false).is_err());
        assert!(build_wifi_qr_payload("Hall", &"P".repeat(129), false).is_err());
    }
}
