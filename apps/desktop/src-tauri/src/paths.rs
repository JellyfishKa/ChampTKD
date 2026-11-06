//! Per-user directory derivation.

use std::ffi::OsString;
use std::path::PathBuf;

/// Directory root from an environment value (`LOCALAPPDATA`/`APPDATA`).
/// Returns the path and whether the temp-dir fallback was used because the
/// value was missing or empty.
pub fn base_dir_from(value: Option<OsString>) -> (PathBuf, bool) {
    match value {
        Some(v) if !v.is_empty() => (PathBuf::from(v), false),
        _ => (std::env::temp_dir(), true),
    }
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
}
