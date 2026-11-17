//! Per-user directory derivation.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Directory root from an environment value (`LOCALAPPDATA`/`APPDATA`).
/// Returns the path and whether the temp-dir fallback was used because the
/// value was missing or empty.
pub fn base_dir_from(value: Option<OsString>) -> (PathBuf, bool) {
    match value {
        Some(v) if !v.is_empty() => (PathBuf::from(v), false),
        _ => (std::env::temp_dir(), true),
    }
}

/// The training tournaments' folder in the local data directory.
pub fn training_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("training")
}

/// The training tournament's one file: it goes on until it is started again.
pub fn training_file(data_dir: &Path) -> PathBuf {
    training_dir(data_dir).join("training.champ")
}

/// A file in the training folder is a training tournament: the emulator may stand in for the box.
pub fn is_training(data_dir: &Path, db: &Path) -> bool {
    db.parent() == Some(training_dir(data_dir).as_path())
}

pub fn secretary_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("secretary-demo")
}

/// Sounds that replace the bundled ones, by the cue's file name.
pub fn sounds_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("sounds")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_value_is_used() {
        let (p, fallback) = base_dir_from(Some(OsString::from("C:/Data")));
        assert_eq!(p, PathBuf::from("C:/Data"));
        assert!(!fallback);
    }
    #[test]
    fn unset_or_empty_falls_back_to_temp() {
        for v in [None, Some(OsString::new())] {
            let (p, fallback) = base_dir_from(v);
            assert_eq!(p, std::env::temp_dir());
            assert!(fallback);
        }
    }
    #[test]
    fn training_files_are_known_by_their_folder() {
        let data = Path::new("C:/Users/Сергей/AppData/Local/org.champtkd.app");
        let file = training_file(data);
        assert!(is_training(data, &file));
        assert!(!is_training(data, Path::new("C:/Турниры/кубок.champ")));
    }
}
