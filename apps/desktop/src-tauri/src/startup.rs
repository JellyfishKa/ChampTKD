//! Text for the shell's own message boxes: the one shown when the application
//! cannot start, and the question before closing during a bout. It is taken
//! from the UI locale files, so every user-facing string stays in
//! `ui/src/locales/`.

use std::path::Path;

use crate::settings::Language;

const RU: &str = include_str!("../../ui/src/locales/ru.json");
const EN: &str = include_str!("../../ui/src/locales/en.json");

/// Looks up a dotted key such as `startup.failedTitle` in a locale file.
fn lookup(json: &str, key: &str) -> Option<String> {
    let mut value: &serde_json::Value = &serde_json::from_str(json).ok()?;
    for part in key.split('.') {
        value = value.get(part)?;
    }
    value.as_str().map(str::to_owned)
}

/// The text of `key` in `language`. A key that cannot be found (prevented by
/// tests) is shown as the key itself.
pub fn text(language: Language, key: &str) -> String {
    let json = match language {
        Language::Ru => RU,
        Language::En => EN,
    };
    lookup(json, key).unwrap_or_else(|| key.to_owned())
}

/// Title and body of the startup-failure message box in `language`, with
/// `{{path}}` replaced by the log directory.
pub fn failure_text(language: Language, log_dir: &Path) -> (String, String) {
    let get = |key: &str| text(language, key);
    (
        get("startup.failedTitle"),
        get("startup.failedBody").replace("{{path}}", &log_dir.display().to_string()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_in_the_saved_language_and_names_the_log_folder() {
        let dir = Path::new(r"C:\Users\Сергей\AppData\Local\org.champtkd.app\logs");
        let (ru_title, ru_body) = failure_text(Language::Ru, dir);
        let (en_title, en_body) = failure_text(Language::En, dir);
        assert_eq!(en_title, "ChampTKD cannot start");
        assert_eq!(ru_title, "ChampTKD не запускается");
        for body in [&ru_body, &en_body] {
            assert!(body.contains(&dir.display().to_string()));
            assert!(!body.contains("{{"));
        }
        assert!(ru_body.contains("Подробности"));
        assert!(en_body.contains("Details"));
    }
    #[test]
    fn keys_exist_in_both_languages() {
        for json in [RU, EN] {
            for key in [
                "startup.failedTitle",
                "startup.failedBody",
                "close.boutTitle",
                "close.boutBody",
                "close.draftTitle",
                "close.draftBody",
            ] {
                assert!(lookup(json, key).is_some_and(|s| !s.is_empty()), "{key}");
            }
        }
    }
}
