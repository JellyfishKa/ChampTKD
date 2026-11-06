//! User settings stored as `settings.json`. Loading never fails.

use std::fs;
use std::io;
use std::path::Path;

pub const SETTINGS_SCHEMA: u32 = 1;
const FILE_NAME: &str = "settings.json";
const BAD_NAME: &str = "settings.json.bad";
const TMP_NAME: &str = "settings.json.tmp";

/// `#[serde(default)]`: a file written by an older version (missing fields)
/// loads with those fields defaulted instead of being treated as invalid.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema: u32,
    pub language: Language,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Ru,
    En,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            schema: SETTINGS_SCHEMA,
            language: Language::Ru,
        }
    }
}

/// Loads settings from `dir`. Any problem yields defaults; an unusable
/// file is preserved as `settings.json.bad`.
pub fn load(dir: &Path) -> Settings {
    let path = dir.join(FILE_NAME);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::warn!("cannot read settings: {e}");
            }
            return Settings::default();
        }
    };
    match serde_json::from_slice::<Settings>(&bytes) {
        Ok(s) if s.schema <= SETTINGS_SCHEMA => s,
        Ok(s) => {
            tracing::warn!("settings schema {} is newer than supported", s.schema);
            keep_as_bad(dir);
            Settings::default()
        }
        Err(e) => {
            tracing::warn!("settings file is invalid: {e}");
            if !bytes.is_empty() {
                keep_as_bad(dir);
            }
            Settings::default()
        }
    }
}

fn keep_as_bad(dir: &Path) {
    let bad = dir.join(BAD_NAME);
    // fs::rename replaces an existing destination on Windows and Unix alike.
    if let Err(e) = fs::rename(dir.join(FILE_NAME), &bad) {
        tracing::warn!("cannot keep bad settings file: {e}");
    }
}

/// Atomically writes settings: temp file in the same directory, then rename.
pub fn save(dir: &Path, s: &Settings) -> io::Result<()> {
    use io::Write;
    let json = serde_json::to_vec_pretty(s).map_err(io::Error::other)?;
    let tmp = dir.join(TMP_NAME);
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, dir.join(FILE_NAME)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_missing_file_gives_defaults() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load(d.path()), Settings::default());
    }
    #[test]
    fn save_then_load_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings {
            schema: SETTINGS_SCHEMA,
            language: Language::En,
        };
        save(d.path(), &s).unwrap();
        assert_eq!(load(d.path()), s);
    }
    #[test]
    fn save_overwrites_existing_and_leaves_no_temp() {
        let d = tempfile::tempdir().unwrap();
        save(d.path(), &Settings::default()).unwrap();
        let s = Settings {
            schema: SETTINGS_SCHEMA,
            language: Language::En,
        };
        save(d.path(), &s).unwrap();
        assert_eq!(load(d.path()), s);
        assert!(!d.path().join(TMP_NAME).exists());
    }
    #[test]
    fn corrupt_file_gives_defaults_and_is_kept_as_bad() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("settings.json"), b"{not json").unwrap();
        assert_eq!(load(d.path()), Settings::default());
        assert!(d.path().join("settings.json.bad").exists());
    }
    #[test]
    fn second_corrupt_file_overwrites_older_bad() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("settings.json.bad"), b"old").unwrap();
        std::fs::write(d.path().join("settings.json"), b"{new").unwrap();
        assert_eq!(load(d.path()), Settings::default());
        assert_eq!(
            std::fs::read(d.path().join("settings.json.bad")).unwrap(),
            b"{new"
        );
    }
    #[test]
    fn empty_file_gives_defaults() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("settings.json"), b"").unwrap();
        assert_eq!(load(d.path()), Settings::default());
    }
    #[test]
    fn newer_schema_gives_defaults_and_is_kept_as_bad() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("settings.json"),
            br#"{"schema":999,"language":"en"}"#,
        )
        .unwrap();
        assert_eq!(load(d.path()), Settings::default());
        assert!(d.path().join("settings.json.bad").exists());
    }
    #[test]
    fn file_missing_a_field_loads_with_default_and_is_not_renamed() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("settings.json"), br#"{"schema":1}"#).unwrap();
        let s = load(d.path());
        assert_eq!(s.language, Settings::default().language);
        assert!(d.path().join("settings.json").exists());
        assert!(!d.path().join("settings.json.bad").exists());
    }
    #[test]
    fn unknown_language_value_is_still_kept_as_bad() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("settings.json"),
            br#"{"schema":1,"language":"xx"}"#,
        )
        .unwrap();
        assert_eq!(load(d.path()), Settings::default());
        assert!(d.path().join("settings.json.bad").exists());
    }
    #[test]
    fn works_in_cyrillic_path_with_spaces() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("Сергей Иванов").join("ChampTKD");
        std::fs::create_dir_all(&p).unwrap();
        let s = Settings {
            schema: SETTINGS_SCHEMA,
            language: Language::En,
        };
        save(&p, &s).unwrap();
        assert_eq!(load(&p), s);
    }
}
