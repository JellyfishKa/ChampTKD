#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use champtkd_desktop::commands::{self, AppState};
use champtkd_desktop::{logging, paths, settings, startup};
use tauri::{Manager, RunEvent};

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
            tracing::error!("{text}");
            previous(info);
        }
    }));
    tracing::info!("ChampTKD {} starting", env!("CARGO_PKG_VERSION"));
    for w in &warnings {
        tracing::warn!("{w}");
    }

    let loaded = settings::load(&config_dir);
    let language = loaded.language;
    let state = AppState::new(config_dir.clone(), loaded);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::set_language,
            commands::log_ui_error,
            commands::app_version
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
    app.run(move |_, event| {
        if let RunEvent::Exit = event {
            tracing::info!("exiting");
            guard.take();
        }
    });
}
