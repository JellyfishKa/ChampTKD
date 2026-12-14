//! What the program says to the device: the bout setup frame `B1`.
//! Sent only to a quiet device (`Tracker::bout_in_progress()` is false); no response is awaited.

use champ_bout::guesses::DEVICE_SETUP_SETS_MODE_AND_TIME;
use champ_bout::{BoutSetup, Mode};

pub const SETUP_FRAME_LEN: usize = 50;
const SETUP_START: u8 = 0xB1;
const SETUP_END: u8 = 0xB3;
const NAME_WIDTH: usize = 20;
/// `B0h` to `B6h` are frame bytes on this line; a field value must stay below them.
const FIELD_LIMIT: u32 = 0xB0;

/// The complete DPPNN code belongs to the laptop. The recorded B1 format has
/// a single numeric field, so the two-digit local number is sent as one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelCategory {
    pub full: u32,
    pub local: u8,
}

impl PanelCategory {
    pub(crate) fn from_label(category: &str) -> Option<Self> {
        let code = category_code(category)?;
        Some(Self {
            full: code.parse().ok()?,
            local: code[3..].parse().ok()?,
        })
    }
}

/// `B1`, 20 bytes name 1, 20 bytes name 2, plus, category, bout, minutes, seconds, rounds or mode,
/// break, 0, `B3`. Names are `name`, line feed, `club`, cut to 20 bytes, as the old program did.
pub fn setup_frame(setup: &BoutSetup) -> [u8; SETUP_FRAME_LEN] {
    let mut f = [0u8; SETUP_FRAME_LEN];
    f[0] = SETUP_START;
    f[1..21].copy_from_slice(&encode_text(
        &line(&setup.red.name, &setup.red.club),
        NAME_WIDTH,
    ));
    f[21..41].copy_from_slice(&encode_text(
        &line(&setup.blue.name, &setup.blue.club),
        NAME_WIDTH,
    ));
    f[41] = u8::from(setup.category.contains('+'));
    f[42] = category_field(&setup.category);
    f[43] = field(u32::from(setup.bout_number));
    // Firmware writes a non-zero time straight into the running timer (07 section 5), so no time
    // goes out until the capture proves that an idle device takes it safely.
    if DEVICE_SETUP_SETS_MODE_AND_TIME && !setup.mode.is_tul_like() {
        f[44] = field(u32::from(setup.round_seconds / 60));
        f[45] = field(u32::from(setup.round_seconds % 60));
    }
    f[46] = match setup.mode {
        Mode::Tul => 0x37,
        Mode::TeamTul => 0x38,
        Mode::TraditionalSparring => 0x39,
        Mode::Sparring | Mode::TeamSparring => 0,
    };
    f[SETUP_FRAME_LEN - 1] = SETUP_END;
    f
}

fn line(name: &str, club: &str) -> String {
    let flat = |s: &str| s.replace(['\r', '\n'], " ");
    format!("{}\n{}", flat(name), flat(club))
}

fn field(n: u32) -> u8 {
    if n < FIELD_LIMIT {
        n as u8
    } else {
        0
    }
}

/// Only the five-digit DPPNN prefix identifies a tournament category. A year
/// inside a free-form name or a weight is not a DPPNN code.
pub(crate) fn category_code(category: &str) -> Option<&str> {
    let prefix = category
        .trim_start()
        .split(|c: char| !c.is_ascii_digit())
        .next()?;
    (prefix.len() == 5).then_some(prefix)
}

fn category_field(category: &str) -> u8 {
    if let Some(code) = PanelCategory::from_label(category) {
        return code.local;
    }
    let number = category
        .split(|c: char| !c.is_ascii_digit())
        .find(|s| !s.is_empty());
    field(number.and_then(|s| s.parse().ok()).unwrap_or(0))
}

/// cp1251 for this line: ASCII and Cyrillic mapped, the rest `?`, cut to `width`, padded with 00.
/// Never holds `B0h` to `B6h`: `°`, `±`, `²`, `µ`, `¶` become `?`; `І`, `і`, `ґ` become `I`, `i`, `г`.
pub fn encode_text(text: &str, width: usize) -> Vec<u8> {
    let mut out: Vec<u8> = text.chars().take(width).map(cp1251).collect();
    out.resize(width, 0);
    out
}

fn cp1251(c: char) -> u8 {
    match c {
        ' '..='~' | '\n' => c as u8,
        'А'..='я' => (c as u32 - 0x410) as u8 + 0xC0,
        'Ё' => 0xA8,
        'ё' => 0xB8,
        'Ў' => 0xA1,
        'ў' => 0xA2,
        'Є' => 0xAA,
        'є' => 0xBA,
        'Ї' => 0xAF,
        'ї' => 0xBF,
        'І' => b'I',
        'і' => b'i',
        'Ґ' => 0xC3,
        'ґ' => 0xE3,
        _ => b'?',
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::ROUND_PRESETS;
    use proptest::prelude::*;

    fn setup() -> BoutSetup {
        let mut s = BoutSetup::sparring(ROUND_PRESETS[0]);
        s.red.name = "Иванов И.".into();
        s.blue.name = "Петров П.".into();
        s.bout_number = 12;
        s.category = "63".into();
        s
    }

    #[test]
    fn dppnn_keeps_day_and_mat_off_the_wire_even_when_two_codes_share_a_number() {
        let mut s = setup();
        s.category = "2".into();
        let reference = setup_frame(&s);
        for full in [10102, 10202, 20102, 95002] {
            s.category = format!("{full} · Туль");
            let pair = PanelCategory::from_label(&s.category).unwrap();
            assert_eq!(pair, PanelCategory { full, local: 2 });
            let frame = setup_frame(&s);
            assert_eq!(frame[42], pair.local);
            assert_eq!(frame, reference);
        }
        for legacy in ["2", "+63 кг", "Мужчины 10102", "101020", ""] {
            assert_eq!(PanelCategory::from_label(legacy), None);
        }
    }

    #[test]
    fn dppnn_uses_only_the_local_number_and_keeps_legacy_fields() {
        for (label, expected) in [
            ("10101 · Туль", 1),
            ("10102 · Туль", 2),
            ("  90199", 99),
            ("10100", 0),
            ("101012", 0),
            ("Мужчины 10101", 0),
            ("42", 42),
            ("+63 кг", 63),
            ("+179", 0),
        ] {
            let mut s = setup();
            s.category = label.into();
            let f = setup_frame(&s);
            assert_eq!(f[42], expected, "{label}");
            assert_eq!(f[43], 12);
            assert_eq!(&f[44..47], &[0, 0, 0]);
        }
    }

    #[test]
    fn tail_matches_the_recording_in_sparring() {
        let f = setup_frame(&setup());
        assert_eq!((f[0], f.len()), (0xB1, 50));
        assert_eq!(&f[41..], &[0x00, 0x3F, 0x0C, 0, 0, 0, 0, 0, 0xB3]);
    }

    #[test]
    fn tail_matches_the_recording_in_tul() {
        let mut s = setup().with_mode(Mode::Tul);
        s.bout_number = 9;
        s.category = String::new();
        assert_eq!(
            &setup_frame(&s)[41..],
            &[0x00, 0x00, 0x09, 0, 0, 0x37, 0, 0, 0xB3]
        );
        assert_eq!(setup_frame(&s.clone().with_mode(Mode::TeamTul))[46], 0x38);
        assert_eq!(
            setup_frame(&s.with_mode(Mode::TraditionalSparring))[46],
            0x39
        );
    }

    #[test]
    fn no_time_goes_out_while_the_check_is_open() {
        let f = setup_frame(&setup());
        assert_eq!((f[44], f[45]), (0, 0));
        const { assert!(!DEVICE_SETUP_SETS_MODE_AND_TIME) };
    }

    #[test]
    fn names_are_name_line_feed_club_cut_to_twenty() {
        let mut s = setup();
        s.red.club = "Клуб".into();
        let f = setup_frame(&s);
        assert_eq!(&f[1..21], &encode_text("Иванов И.\nКлуб", 20)[..]);
        s.red.name = "абвгдежзийклмнопрстуф".into();
        assert_eq!(&setup_frame(&s)[1..21], &encode_text(&s.red.name, 20)[..]);
    }

    #[test]
    fn text_is_cp1251_cut_and_padded() {
        assert_eq!(encode_text("Аб", 4), vec![0xC0, 0xE1, 0, 0]);
        assert_eq!(
            encode_text("ЁёЎўЄєЇї", 8),
            vec![0xA8, 0xB8, 0xA1, 0xA2, 0xAA, 0xBA, 0xAF, 0xBF]
        );
        assert_eq!(encode_text("абвгдежзийклмнопрстуф", 20).len(), 20);
        assert_eq!(encode_text("€", 1), vec![b'?']);
    }

    #[test]
    fn b1_never_holds_a_frame_byte_in_a_field() {
        assert_eq!(encode_text("Міхайло", 7)[1], b'i');
        let mut s = setup();
        s.red.name = "Іі ґ ° ± ² µ ¶".into();
        s.bout_number = 179;
        s.category = "+179".into();
        let f = setup_frame(&s);
        assert!(
            f[1..49].iter().all(|b| !(0xB0..=0xB6).contains(b)),
            "{f:x?}"
        );
        assert_eq!((f[41], f[42], f[43]), (1, 0, 0));
    }

    proptest! {
        #[test]
        fn any_text_keeps_the_frame_whole(name in ".{0,60}", club in ".{0,60}", bout in any::<u16>()) {
            let mut s = setup();
            s.red.name = name;
            s.blue.club = club;
            s.bout_number = bout;
            let f = setup_frame(&s);
            prop_assert_eq!(f[49], 0xB3);
            prop_assert!(f[1..49].iter().all(|b| !(0xB0..=0xB6).contains(b)));
        }
    }
}
