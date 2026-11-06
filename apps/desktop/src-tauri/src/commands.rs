//! Tauri commands. Logic lives in plain functions and methods so it can be
//! tested without a running app.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use crate::settings::{self, Language, Settings};

/// Longest UI-supplied log message, in characters.
pub const UI_LOG_MAX_CHARS: usize = 2000;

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

    fn lock(&self) -> MutexGuard<'_, Settings> {
        // A poisoned lock still holds valid settings; keep serving them.
        self.settings.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Current settings.
    pub fn current(&self) -> Settings {
        self.lock().clone()
    }

    /// Sets the language and persists it. The in-memory settings are updated
    /// and saved under one lock, never reloaded from disk, so a transient
    /// read failure cannot reset the other settings. Memory changes only
    /// when saving succeeded.
    pub fn set_language(&self, language: Language) -> Result<Settings, String> {
        let mut guard = self.lock();
        let mut next = guard.clone();
        next.language = language;
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        settings::save(&self.dir, &next).map_err(|e| e.to_string())?;
        *guard = next.clone();
        Ok(next)
    }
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

#[tauri::command]
pub fn get_settings(state: tauri::State<AppState>) -> Settings {
    state.current()
}

#[tauri::command]
pub fn set_language(state: tauri::State<AppState>, language: Language) -> Result<Settings, String> {
    state.set_language(language).inspect_err(|e| {
        tracing::warn!("cannot save language: {e}");
    })
}

/// Lets the UI put its errors into the log file.
#[tauri::command]
pub fn log_ui_error(message: String) {
    tracing::warn!(target: "ui", "{}", sanitize_ui_message(&message));
}

#[tauri::command]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(dir: &std::path::Path, language: Language) -> AppState {
        AppState::new(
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
