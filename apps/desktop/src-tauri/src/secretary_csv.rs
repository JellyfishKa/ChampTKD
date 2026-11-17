use super::{WorkbookPreview, WorkbookSheet, ERROR, MAX_BYTES, MAX_ROWS};
use std::{collections::BTreeMap, path::Path};

pub(super) const LEGACY_TEAM_FIELDS: [&str; 4] = [
    "Командный спарринг",
    "Командный туль",
    "Командная сила",
    "Командная спецтехника",
];

pub(super) fn legacy_csv_preview(path: &Path) -> Result<WorkbookPreview, String> {
    if std::fs::metadata(path).map_err(|_| ERROR)?.len() > MAX_BYTES {
        return Err("secretary.errors.tooLong".into());
    }
    let bytes = std::fs::read(path).map_err(|_| ERROR)?;
    let content = match std::str::from_utf8(&bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => decode_windows_1251(&bytes),
    };
    let records = parse(&content)?;
    let labels = [
        "ФИО",
        "Пол",
        "Дата рождения",
        "",
        "Разряд или звание",
        "Техническая квалификация",
        "Квалификация туля",
        "Вес, кг",
        "Спарринг",
        "Туль",
        "Разбивание досок",
        "Спецтехника",
        "Командный спарринг",
        "Командный туль",
        "Командная сила",
        "Командная спецтехника",
        "Традиционный спарринг",
        "Регион",
        "Федеральный округ",
        "СамФСО",
        "ДЮСШ, клуб",
        "ФИО тренера",
    ];
    let mut rows = BTreeMap::from([(
        0,
        labels
            .into_iter()
            .enumerate()
            .filter(|(_, label)| !label.is_empty())
            .map(|(i, label)| (i as u32, label.into()))
            .collect(),
    )]);
    for (index, record) in records.into_iter().enumerate() {
        if record.len() != 22 {
            return Err(format!("secretary.errors.rowColumns:{}", index + 1));
        }
        rows.insert(
            index as u32 + 1,
            record
                .into_iter()
                .enumerate()
                .map(|(i, value)| (i as u32, value))
                .collect(),
        );
    }
    Ok(WorkbookPreview {
        source_name: path
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or("Заявки.csv")
            .into(),
        sheets: vec![WorkbookSheet {
            name: "CSV · 22".into(),
            rows,
        }],
    })
}

// Windows-1251 is the encoding of the legacy program's exports. The upper half
// is a fixed Unicode mapping; ASCII is identical. Undefined 0x98 stays visible.
fn decode_windows_1251(bytes: &[u8]) -> String {
    const SPECIAL: [char; 64] = [
        'Ђ', 'Ѓ', '‚', 'ѓ', '„', '…', '†', '‡', '€', '‰', 'Љ', '‹', 'Њ', 'Ќ', 'Ћ', 'Џ', 'ђ', '‘',
        '’', '“', '”', '•', '–', '—', '�', '™', 'љ', '›', 'њ', 'ќ', 'ћ', 'џ', '\u{a0}', 'Ў', 'ў',
        'Ј', '¤', 'Ґ', '¦', '§', 'Ё', '©', 'Є', '«', '¬', '\u{ad}', '®', 'Ї', '°', '±', 'І', 'і',
        'ґ', 'µ', '¶', '·', 'ё', '№', 'є', '»', 'ј', 'Ѕ', 'ѕ', 'ї',
    ];
    bytes
        .iter()
        .map(|&b| match b {
            0..=127 => b as char,
            128..=191 => SPECIAL[(b - 128) as usize],
            _ => char::from_u32(0x410 + u32::from(b - 192)).unwrap_or('\u{fffd}'),
        })
        .collect()
}

fn parse(content: &str) -> Result<Vec<Vec<String>>, String> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut value = String::new();
    let mut quoted = false;
    let mut closed = false;
    let mut chars = content.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    value.push('"');
                } else {
                    quoted = false;
                    closed = true;
                }
            } else {
                value.push(ch);
            }
        } else {
            match ch {
                '"' if value.is_empty() && !closed => quoted = true,
                ';' => {
                    record.push(std::mem::take(&mut value));
                    closed = false;
                }
                '\r' | '\n' => {
                    if ch == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    record.push(std::mem::take(&mut value));
                    closed = false;
                    if record.iter().any(|cell| !cell.trim().is_empty()) {
                        records.push(std::mem::take(&mut record));
                    } else {
                        record.clear();
                    }
                }
                _ if closed || ch == '"' => return Err(ERROR.into()),
                _ => value.push(ch),
            }
        }
        if records.len() > MAX_ROWS || record.len() > 22 || value.len() > 4096 {
            return Err("secretary.errors.tooLong".into());
        }
    }
    if quoted {
        return Err(ERROR.into());
    }
    if !value.is_empty() || !record.is_empty() || closed {
        record.push(value);
        records.push(record);
    }
    if records.len() > MAX_ROWS {
        return Err("secretary.errors.tooLong".into());
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoting_keeps_separators_newlines_and_escaped_quotes() {
        assert_eq!(
            parse("\u{feff}\"Иван; Иванов\";\"Клуб \"\"Север\"\"\";\"two\nlines\"\r\n").unwrap(),
            vec![vec!["Иван; Иванов", "Клуб \"Север\"", "two\nlines"]]
        );
        assert!(parse("\"unfinished").is_err());
        assert!(parse("\"closed\"oops").is_err());
    }
    #[test]
    fn legacy_encoding_and_flags() {
        assert_eq!(
            decode_windows_1251(&[0xcc, 0xee, 0xf1, 0xea, 0xe2, 0xe0]),
            "Москва"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.csv");
        std::fs::write(&path, "Учебный Иван;м;01.01.2010;;КМС;1 гуп;2 гуп;60;+;+;;;;+;;;;Москва;ЦФО;Федерация;Клуб;Тренер").unwrap();
        let book = legacy_csv_preview(&path).unwrap();
        let mapping = book.sheets[0].rows[&0]
            .iter()
            .map(|(&col, label)| (label.clone(), col))
            .collect();
        let super::super::WorkbookImport::Signup(rows) = super::super::import_mapped(
            book,
            0,
            0,
            mapping,
            String::new(),
            super::super::WorkbookKind::Signup,
            1,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(rows[0].disciplines, "Спарринг, Туль");
        assert_eq!(rows[0].legacy_team_flags, vec!["Командный туль"]);
        assert_eq!(rows[0].tul_qual, "2 гуп");
    }
}
