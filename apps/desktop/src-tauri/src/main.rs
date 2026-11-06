#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use champtkd_desktop::commands::{self, AppState};
use champtkd_desktop::{logging, settings};
use tauri::{Manager, RunEvent};

/// Per-user directory root, mirroring where Tauri puts app data on Windows.
fn base_dir(var: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

fn main() {
    let context = tauri::generate_context!();
    let id = context.config().identifier.clone();
    let log_dir = base_dir("LOCALAPPDATA").join(&id).join("logs");
    let config_dir = base_dir("APPDATA").join(&id);

    // Logging first, so everything after it is recorded. A broken log
    // directory must not stop the program from starting.
    let guard = logging::init(&log_dir).ok();
    std::panic::set_hook(Box::new({
        let previous = std::panic::take_hook();
        move |info| {
            tracing::error!("panic: {info}");
            previous(info);
        }
    }));
    tracing::info!("ChampTKD {} starting", env!("CARGO_PKG_VERSION"));

    let _ = std::fs::create_dir_all(&config_dir);
    let state = AppState::new(config_dir.clone(), settings::load(&config_dir));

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
            commands::app_version
        ])
        .build(context)
        .expect("failed to build the application");

    let mut guard = guard;
    app.run(move |_, event| {
        if let RunEvent::Exit = event {
            tracing::info!("exiting");
            guard.take();
        }
    });
}
