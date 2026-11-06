//! Tauri commands. Logic lives in plain functions taking a directory so it
//! can be tested without a running app.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::settings::{self, Language, Settings};

/// Shared application state: where settings live and their current value.
pub struct AppState {
    dir: PathBuf,
    settings: Mutex<Settings>,
}

impl AppState {
    pub fn new(dir: PathBuf, settings: Settings) -> Self {
        AppState {
            dir,
            settings: Mutex::new(settings),
        }
    }
}

/// Sets the language and persists it; returns the stored settings.
pub fn set_language_in(dir: &Path, language: Language) -> Result<Settings, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut s = settings::load(dir);
    s.language = language;
    settings::save(dir, &s).map_err(|e| e.to_string())?;
    Ok(s)
}

#[tauri::command]
pub fn get_settings(state: tauri::State<AppState>) -> Settings {
    lock(&state).clone()
}

#[tauri::command]
pub fn set_language(state: tauri::State<AppState>, language: Language) -> Result<Settings, String> {
    let s = set_language_in(&state.dir, language)?;
    *lock(&state) = s.clone();
    Ok(s)
}

#[tauri::command]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

fn lock<'a>(state: &'a AppState) -> std::sync::MutexGuard<'a, Settings> {
    // A poisoned lock still holds valid settings; keep serving them.
    state.settings.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{self, Language};

    #[test]
    fn set_language_persists() {
        let d = tempfile::tempdir().unwrap();
        let s = set_language_in(d.path(), Language::En).unwrap();
        assert_eq!(s.language, Language::En);
        assert_eq!(settings::load(d.path()).language, Language::En);
    }
}
