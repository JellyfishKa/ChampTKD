//! User settings stored as `settings.json`. Loading never fails.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub use champ_mat::DeviceChoice;

/// 2: the board's monitor, animations, the device and the last tournament.
pub const SETTINGS_SCHEMA: u32 = 2;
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
    /// The monitor the hall's board goes to, by its name; `None` picks the first that is not the
    /// main one.
    pub board_monitor: Option<String>,
    /// Advanced override for the automatic FTDI port scan.
    pub port_override: Option<String>,
    pub animations: bool,
    pub winner_display: WinnerDisplay,
    pub device: DeviceChoice,
    /// The tournament file opened last, opened again at startup.
    pub last_tournament: Option<PathBuf>,
    /// The most recent demonstration tournament prepared in the secretary workspace.
    pub secretary_tournament: Option<PathBuf>,
    pub last_mat: Option<u16>,
    pub last_mat_practice: Option<bool>,
    pub practice_source: Option<PathBuf>,
}

/// What the hall's board reads of the settings: nothing else of them reaches its window.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct BoardSettings {
    pub language: Language,
    pub animations: bool,
    #[serde(
        rename = "winnerDisplay",
        skip_serializing_if = "WinnerDisplay::is_default"
    )]
    pub winner_display: WinnerDisplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WinnerDisplay {
    pub seconds: Option<u8>,
    pub show_score: bool,
}

impl Default for WinnerDisplay {
    fn default() -> Self {
        Self {
            seconds: None,
            show_score: true,
        }
    }
}

impl WinnerDisplay {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl BoardSettings {
    pub fn of(settings: &Settings) -> BoardSettings {
        BoardSettings {
            language: settings.language,
            animations: settings.animations,
            winner_display: settings.winner_display,
        }
    }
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
            board_monitor: None,
            port_override: None,
            animations: true,
            winner_display: WinnerDisplay::default(),
            device: DeviceChoice::Auto,
            last_tournament: None,
            secretary_tournament: None,
            last_mat: None,
            last_mat_practice: None,
            practice_source: None,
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
        // An older file has taken the defaults of the fields it lacks: it is now this schema.
        Ok(s) if s.schema <= SETTINGS_SCHEMA => Settings {
            schema: SETTINGS_SCHEMA,
            ..s
        },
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
/// Retries brief `PermissionDenied` errors caused by Windows antivirus/indexers.
pub fn save(dir: &Path, s: &Settings) -> io::Result<()> {
    use io::Write;
    let json = serde_json::to_vec_pretty(s).map_err(io::Error::other)?;
    let tmp = dir.join(TMP_NAME);
    let dest = dir.join(FILE_NAME);
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    let mut attempt = 0u8;
    loop {
        match fs::rename(&tmp, &dest) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied && attempt < 4 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20 * u64::from(attempt)));
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                return Err(err);
            }
        }
    }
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
            language: Language::En,
            ..Settings::default()
        };
        save(d.path(), &s).unwrap();
        assert_eq!(load(d.path()), s);
    }
    #[test]
    fn save_overwrites_existing_and_leaves_no_temp() {
        let d = tempfile::tempdir().unwrap();
        save(d.path(), &Settings::default()).unwrap();
        let s = Settings {
            language: Language::En,
            ..Settings::default()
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
    fn old_settings_get_new_defaults() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("settings.json"),
            br#"{"schema":1,"language":"en"}"#,
        )
        .unwrap();
        let s = load(d.path());
        assert_eq!(s.language, Language::En);
        assert_eq!(s.schema, SETTINGS_SCHEMA);
        assert_eq!(s.board_monitor, None);
        assert_eq!(s.port_override, None);
        assert!(s.animations);
        assert_eq!(s.device, DeviceChoice::Auto);
        assert_eq!(s.last_tournament, None);
        assert!(!d.path().join("settings.json.bad").exists());
    }
    #[test]
    fn new_fields_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings {
            board_monitor: Some(r"\\.\DISPLAY2".into()),
            port_override: Some("COM7".into()),
            animations: false,
            device: DeviceChoice::Emulator,
            last_tournament: Some(PathBuf::from("C:/Турниры/учебный.champ")),
            ..Settings::default()
        };
        save(d.path(), &s).unwrap();
        assert_eq!(load(d.path()), s);
    }
    #[test]
    fn works_in_cyrillic_path_with_spaces() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("Сергей Иванов").join("ChampTKD");
        std::fs::create_dir_all(&p).unwrap();
        let s = Settings {
            language: Language::En,
            ..Settings::default()
        };
        save(&p, &s).unwrap();
        assert_eq!(load(&p), s);
    }
}
