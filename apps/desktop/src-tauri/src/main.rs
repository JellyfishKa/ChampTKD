#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(not(debug_assertions), dev))]
compile_error!("Release builds must enable --features tauri/custom-protocol so frontendDist is embedded instead of localhost:1420.");

use champtkd_desktop::board_window::{self, BOARD_LABEL, MAIN_LABEL};
use champtkd_desktop::commands::{self, AppState};
use champtkd_desktop::{logging, mat, paths, settings, startup};
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};

/// When closing would interrupt a bout or discard secretary edits, ask on a separate
/// thread so both windows keep working while the question is open.
fn close_main(app: AppHandle) {
    if !app.state::<AppState>().begin_close() {
        return;
    }
    let app_for_close = app.clone();
    let spawned = std::thread::Builder::new()
        .name("close".into())
        .spawn(move || {
            let app = app_for_close;
            let state = app.state::<AppState>();
            let language = state.current().language;
            if state.bout_on_board() {
                notify_close_blocked(&app, language, "close.boutTitle", "close.boutBody");
                state.close_cancelled();
                return;
            }
            let can_close = !state.secretary_unsaved()
                || ask_to_close(&app, language, "close.draftTitle", "close.draftBody");
            if can_close {
                app.exit(0);
            } else {
                state.close_cancelled();
            }
        });
    if let Err(e) = spawned {
        app.state::<AppState>().close_cancelled();
        tracing::error!("cannot ask before closing, the program stays open: {e}");
    }
}

/// Hard-block closing while a bout is active on the board (any discipline).
fn notify_close_blocked(app: &AppHandle, language: settings::Language, title: &str, body: &str) {
    let mut dialog = rfd::MessageDialog::new();
    if let Some(main) = app.get_webview_window(MAIN_LABEL) {
        dialog = dialog.set_parent(&main);
    }
    dialog
        .set_level(rfd::MessageLevel::Warning)
        .set_title(startup::text(language, title))
        .set_description(startup::text(language, body))
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

/// The question has the main window for its parent, so it stays above it and is not lost.
fn ask_to_close(app: &AppHandle, language: settings::Language, title: &str, body: &str) -> bool {
    let mut dialog = rfd::MessageDialog::new();
    if let Some(main) = app.get_webview_window(MAIN_LABEL) {
        dialog = dialog.set_parent(&main);
    }
    let answer = dialog
        .set_level(rfd::MessageLevel::Warning)
        .set_title(startup::text(language, title))
        .set_description(startup::text(language, body))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    answer == rfd::MessageDialogResult::Yes
}

/// The window never opened, and this is a GUI-subsystem binary with no
/// console: record the failure on disk and tell the user in a message box.
fn report_startup_failure(log_dir: &std::path::Path, error: &str, language: settings::Language) {
    tracing::error!("cannot build the application: {error}");
    if let Err(e) = logging::append_panic(log_dir, &format!("startup failure: {error}")) {
        eprintln!("ChampTKD: cannot write panic.log: {e}");
    }
    let (title, body) = startup::failure_text(language, log_dir);
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(body)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

fn main() {
    let context = tauri::generate_context!();
    let id = context.config().identifier.clone();

    // Startup problems are collected, printed to stderr at once and logged
    // as warnings as soon as logging works. None of them stops startup.
    let mut warnings: Vec<String> = Vec::new();
    let (local, local_fallback) = paths::base_dir_from(std::env::var_os("LOCALAPPDATA"));
    let (roaming, roaming_fallback) = paths::base_dir_from(std::env::var_os("APPDATA"));
    if local_fallback {
        warnings.push("LOCALAPPDATA is not set; logs go to the temp directory".into());
    }
    if roaming_fallback {
        warnings.push("APPDATA is not set; settings go to the temp directory".into());
    }
    let log_dir = local.join(&id).join("logs");
    let config_dir = roaming.join(&id);

    let guard = match logging::init(&log_dir) {
        Ok(g) => Some(g),
        Err(e) => {
            warnings.push(format!(
                "cannot start logging in {}: {e}",
                log_dir.display()
            ));
            None
        }
    };
    if let Err(e) = std::fs::create_dir_all(&config_dir) {
        warnings.push(format!("cannot create {}: {e}", config_dir.display()));
    }
    for w in &warnings {
        eprintln!("ChampTKD: {w}");
    }

    // The panic text is written to disk synchronously, independent of the
    // log pipeline, then also logged and passed on to the default hook.
    std::panic::set_hook(Box::new({
        let previous = std::panic::take_hook();
        let log_dir = log_dir.clone();
        move |info| {
            let text = format!("panic: {info}");
            if let Err(e) = logging::append_panic(&log_dir, &text) {
                eprintln!("ChampTKD: cannot write panic.log: {e}");
            }
            tracing::error!(target: "champtkd_panic", "{text}");
            previous(info);
        }
    }));
    tracing::info!("ChampTKD {} starting", env!("CARGO_PKG_VERSION"));
    for w in &warnings {
        tracing::warn!("{w}");
    }

    let loaded = settings::load(&config_dir);
    let language = loaded.language;
    let state = AppState::new(config_dir.clone(), local.join(&id), loaded);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window(MAIN_LABEL) {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .manage(state)
        .setup(|app| {
            board_window::watch(app.handle().clone());
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("startup".into())
                .spawn(move || handle.state::<AppState>().start(handle.clone()))?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                match window.label() {
                    BOARD_LABEL => {
                        api.prevent_close();
                        window.state::<AppState>().board().closed();
                        let _ = window.hide();
                    }
                    MAIN_LABEL => {
                        api.prevent_close();
                        close_main(window.app_handle().clone());
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::get_board_settings,
            commands::set_language,
            commands::log_ui_error,
            commands::export_diagnostics_logs,
            commands::set_secretary_unsaved,
            commands::app_version,
            commands::tournament_open,
            commands::start_training_tournament,
            commands::secretary_preview,
            commands::secretary_prepare,
            commands::secretary_has_prepared,
            commands::secretary_open_mat,
            commands::start_lan_host,
            commands::join_lan_mat,
            commands::finish_mat_session,
            commands::rebind_lan_mat,
            commands::lan_rebind_available,
            commands::sync_lan_results,
            commands::host_category_overview,
            commands::category_preview,
            commands::host_mat_monitor,
            commands::export_mat_monitor,
            commands::export_competition_logs,
            commands::host_assign_category,
            commands::host_cancel_category_assignment,
            commands::host_save_category_format,
            commands::secretary_load,
            commands::secretary_open_tournament,
            commands::save_secretary_draft_file,
            commands::secretary_save_plan,
            commands::secretary_edit_bracket,
            commands::mat_bracket_editor,
            commands::mat_edit_bracket,
            commands::secretary_register_late_entry,
            commands::secretary_mandate,
            commands::secretary_correct_entry,
            commands::secretary_edit_group,
            commands::secretary_update_roster,
            commands::secretary_import_xlsx,
            commands::preview_secretary_workbook,
            commands::import_mapped_secretary_workbook,
            commands::secretary_export_xlsx,
            commands::secretary_export_bracket_png,
            commands::secretary_export_result_brackets,
            commands::secretary_save_report_officials,
            commands::mat_report_officials,
            commands::secretary_print_brackets,
            commands::secretary_export_vk_coach,
            commands::secretary_push_eta_webhook,
            commands::secretary_export_protocol,
            commands::secretary_registered_workbooks,
            commands::secretary_call_sheet,
            commands::secretary_results,
            commands::secretary_protests,
            commands::secretary_file_protest,
            commands::secretary_decide_protest,
            commands::secretary_preview_protest,
            commands::secretary_export_protests,
            commands::secretary_statistics,
            commands::secretary_export_tournament,
            commands::secretary_import_journals,
            commands::mat_command,
            commands::get_operator_view,
            commands::secretary_live_mat_context,
            commands::get_call_sheet,
            commands::get_bout_protocol,
            commands::get_board_view,
            commands::get_tournament_banner,
            commands::set_tournament_banner,
            commands::list_monitors,
            commands::choose_board_monitor,
            commands::set_winner_display,
            commands::set_animations,
            commands::set_device_mode,
            commands::show_board_preview,
            commands::equipment_status,
            commands::set_equipment_picture,
            commands::simulate_handset,
            commands::check_handsets,
            commands::set_port_override,
            commands::finish_equipment_check,
            commands::test_sound,
            commands::phone_server_status,
            commands::phone_wifi_qr,
            commands::phone_current_wifi_ssid,
            commands::start_phone_server,
            commands::stop_phone_server,
            commands::set_phone_server_options,
            commands::kick_phone_role,
            commands::clear_phone_attendance,
            commands::get_phone_attendance,
            commands::set_phone_attendance,
            commands::regenerate_phone_pin
        ])
        .build(context);
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            report_startup_failure(&log_dir, &e.to_string(), language);
            std::process::exit(1);
        }
    };

    let mut guard = guard;
    app.run(move |app, event| {
        if let RunEvent::Exit = event {
            tracing::info!("exiting");
            let state = app.state::<AppState>();
            state.shutdown();
            // The mat goes first: its worker holds the box's port. It is closed off the main
            // thread, and the program does not wait for it longer than `mat::EXIT_WAIT`.
            if let Some(open) = state.take_mat() {
                if !mat::drop_within(open, mat::EXIT_WAIT) {
                    tracing::warn!("the mat did not close in time, the program exits anyway");
                }
            }
            guard.take();
        }
    });
}
