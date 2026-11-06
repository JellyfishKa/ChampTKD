//! Name handling. Names are stored as given; only `MatchKey` folds for comparison.

/// Trims and collapses internal whitespace to one space. Case and `ё` are untouched.
/// The only rewrite ever applied to a name, at import.
pub fn tidy_name(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Comparison key: no serde, no conversion to `String`, never stored.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MatchKey(String);

impl MatchKey {
    /// `tidy_name`, Unicode lowercase, `ё` folded to `е`.
    pub fn of(s: &str) -> MatchKey {
        MatchKey(
            tidy_name(s)
                .to_lowercase()
                .chars()
                .map(|c| if c == 'ё' { 'е' } else { c })
                .collect(),
        )
    }

    pub fn pair(a: &str, b: &str) -> MatchKey {
        MatchKey(format!("{}\u{1f}{}", MatchKey::of(a).0, MatchKey::of(b).0))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_key_normalisation() {
        assert_eq!(
            MatchKey::of("  Иванов-Петров  Ё. "),
            MatchKey::of("иванов-петров ё.")
        );
        assert_eq!(MatchKey::of("СК \"Тигр\"").as_str(), "ск \"тигр\"");
        assert_eq!(MatchKey::of("Mordovia\tRM").as_str(), "mordovia rm");
        assert_eq!(MatchKey::of("Семёнов"), MatchKey::of("Семенов"));
    }

    #[test]
    fn tidy_name_never_touches_yo_or_case() {
        assert_eq!(tidy_name("  Семёнова   Алёна "), "Семёнова Алёна");
        assert_eq!(tidy_name("ЁЛКИНА"), "ЁЛКИНА");
    }

    #[test]
    fn pair_and_emptiness() {
        assert_eq!(MatchKey::pair("А  б", "В").as_str(), "а б\u{1f}в");
        assert!(MatchKey::of("   ").is_empty());
        assert!(!MatchKey::of("а").is_empty());
    }
}
