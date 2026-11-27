//! The saved protest journal as an Excel workbook with report officials and signature fields.

use std::{collections::BTreeMap, io::ErrorKind, path::Path};

use champ_core::{BoutKey, Date, ProtestDecision, Timestamp};
use champ_mat::{category_label, Lang};
use champ_store::{ResultsSnapshot, Store};
use chrono::{Local, TimeZone};
use rust_xlsxwriter::{Format, FormatAlign, Workbook, XlsxError};

const EXISTS: &str = "secretary.protestExportExists";
const FAILED: &str = "secretary.protestExportFailed";
const TITLE: &str = "Журнал протестов";
const HEADERS: [(&str, f64); 16] = [
    ("№", 7.0),
    ("Код категории", 13.0),
    ("Категория", 34.0),
    ("Доян", 9.0),
    ("Бой", 16.0),
    ("Спортсмены и клубы", 40.0),
    ("Заявитель", 27.0),
    ("Клуб / регион заявителя", 25.0),
    ("Подан", 30.0),
    ("Содержание протеста", 52.0),
    ("Статус", 16.0),
    ("Решение", 32.0),
    ("Кто принял решение", 27.0),
    ("Время решения", 30.0),
    ("Обоснование решения", 52.0),
    ("Отменено результатов", 14.0),
];

pub fn export(source: &Path, target: &Path) -> Result<(), String> {
    let store = Store::open_read_only(source).map_err(failure)?;
    let snapshot = store.load_results_snapshot().map_err(failure)?;
    if !snapshot.officials.is_complete() {
        return Err("secretary.errors.reportOfficialsRequired".into());
    }
    let records = store.load_secretary_protests().map_err(failure)?;
    let mut book = workbook(&snapshot, &records).map_err(failure)?;
    let directory = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(failure)?;
    book.save_to_writer(temporary.as_file_mut())
        .map_err(failure)?;
    temporary
        .persist_noclobber(target)
        .map(|_| ())
        .map_err(|error| match error.error.kind() {
            ErrorKind::AlreadyExists => EXISTS.into(),
            _ => failure(error),
        })
}

fn workbook(
    snapshot: &ResultsSnapshot,
    records: &[champ_store::SecretaryProtestRecord],
) -> Result<Workbook, XlsxError> {
    // The labels and people recorded when a protest was filed are historical facts.
    // The current category label and fight number only supply missing or display metadata.
    let divisions: BTreeMap<_, _> = snapshot
        .divisions
        .iter()
        .map(|item| (item.division.id, item))
        .collect();
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    let last_column = HEADERS.len() as u16 - 1;
    sheet.set_name(TITLE)?;
    let section = Format::new().set_bold().set_background_color("BCD8F2");
    let title = Format::new().set_bold().set_background_color("EDF4FC");
    let header = Format::new()
        .set_bold()
        .set_text_wrap()
        .set_background_color("D6E8F8");
    let cell = Format::new().set_text_wrap().set_align(FormatAlign::Top);
    sheet.merge_range(0, 0, 0, last_column, TITLE, &section)?;
    let settings = &snapshot.settings;
    let mut tournament = settings.name.clone();
    if !settings.place.trim().is_empty() {
        tournament.push_str(" · ");
        tournament.push_str(&settings.place);
    }
    tournament.push_str(" · ");
    tournament.push_str(&date_label(settings.start_date));
    if settings.start_date != settings.end_date {
        tournament.push('–');
        tournament.push_str(&date_label(settings.end_date));
    }
    sheet.merge_range(1, 0, 1, last_column, &tournament, &title)?;
    for (column, (label, width)) in HEADERS.into_iter().enumerate() {
        sheet.set_column_width(column as u16, width)?;
        sheet.write_string_with_format(2, column as u16, label, &header)?;
    }
    sheet.set_row_height(2, 32)?;
    sheet.set_freeze_panes(3, 2)?;
    sheet.set_landscape().set_paper_size(9);
    sheet.set_repeat_rows(2, 2)?;

    let mut row = 3;
    for record in records {
        let protest = &record.protest;
        let current = divisions.get(&protest.division_id);
        let category = if protest.discipline_text.trim().is_empty() {
            current
                .map(|item| category_label(&item.division, Lang::Ru))
                .unwrap_or_default()
        } else {
            protest.discipline_text.clone()
        };
        let fight = protest.bout.map_or_else(String::new, |key| {
            current
                .and_then(|item| item.bracket.as_ref())
                .and_then(|bracket| bracket.bout(key).ok())
                .map_or_else(|| fight_label(key), |bout| bout.number.to_string())
        });
        let athletes = protest
            .athletes
            .iter()
            .map(|athlete| {
                if athlete.region_or_club.trim().is_empty() {
                    athlete.full_name.clone()
                } else {
                    format!("{} · {}", athlete.full_name, athlete.region_or_club)
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let filing = time_label(record.filed_at_ms, protest.filed_at);
        let (status, decision, official, ruling_time, reason) = match &protest.ruling {
            Some(ruling) => (
                "Рассмотрен",
                decision_label(&ruling.decision),
                ruling.decided_by.as_str(),
                time_label(record.ruled_at_ms, ruling.decided_at),
                record.reason.as_str(),
            ),
            None => ("На рассмотрении", "", "", String::new(), ""),
        };
        sheet.write_string_with_format(row, 0, protest.id.0.to_string(), &cell)?;
        for (column, value) in [
            protest.category_number.as_str(),
            &category,
            &protest.dojang,
            &fight,
            &athletes,
            &protest.coach_name,
            &protest.region_or_club,
            &filing,
            &protest.content,
            status,
            decision,
            official,
            &ruling_time,
            reason,
        ]
        .into_iter()
        .enumerate()
        {
            sheet.write_string_with_format(row, column as u16 + 1, value, &cell)?;
        }
        if let Some(ruling) = &protest.ruling {
            sheet.write_number_with_format(
                row,
                last_column,
                ruling.reverted.len() as f64,
                &cell,
            )?;
        }
        row += 1;
    }
    if records.is_empty() {
        sheet.merge_range(row, 0, row, last_column, "Протестов нет", &cell)?;
        row += 1;
    } else {
        sheet.autofilter(2, 0, row - 1, last_column)?;
    }
    crate::secretary_protocol::append_signatures(sheet, row + 1, last_column, &snapshot.officials)?;
    Ok(book)
}

fn fight_label(key: BoutKey) -> String {
    match key {
        BoutKey::ThirdPlace => "Бой за 3-е место".into(),
        BoutKey::Main { round: 1, .. } => "Финал".into(),
        BoutKey::Main { round, pair } => format!("Раунд {round}, пара {}", u64::from(pair) + 1),
    }
}

fn decision_label(decision: &ProtestDecision) -> &'static str {
    match decision {
        ProtestDecision::Rejected => "Отклонён",
        ProtestDecision::RepeatBout => "Переигровка",
        ProtestDecision::AwardWinToLoser => "Победа присуждена сопернику",
        ProtestDecision::AmendResult { .. } => "Результат изменён",
        ProtestDecision::DisqualifyBoth => "Оба участника дисквалифицированы",
    }
}

fn time_label(milliseconds: Option<i64>, saved: Timestamp) -> String {
    milliseconds
        .and_then(|value| Local.timestamp_millis_opt(value).single())
        .map(|value| value.format("%d.%m.%Y %H:%M:%S %:z").to_string())
        .unwrap_or_else(|| {
            format!(
                "{} {:02}:{:02}",
                date_label(saved.date),
                saved.time.hour,
                saved.time.minute
            )
        })
}

fn date_label(date: Date) -> String {
    format!("{:02}.{:02}.{:04}", date.day, date.month, date.year)
}

fn failure(error: impl std::fmt::Display) -> String {
    tracing::warn!(%error, "could not export the protest journal");
    FAILED.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::{open_workbook, Data, Reader, Xlsx};
    use champ_bout::UnixMillis;
    use champ_core::{Protest, ProtestAthlete, ProtestId, Side, TimeOfDay, WinMethod};
    use champ_store::ReportOfficials;

    const NOW: i64 = 1_795_447_400_111;
    const JUDGE: &str = "Иванов Иван Иванович";
    const SECRETARY: &str = "Петров Пётр Петрович";

    fn officials() -> ReportOfficials {
        ReportOfficials {
            chief_judge: JUDGE.into(),
            chief_secretary: SECRETARY.into(),
        }
    }

    fn read(path: &Path) -> calamine::Range<Data> {
        let mut book: Xlsx<_> = open_workbook(path).unwrap();
        assert_eq!(book.sheet_names(), [TITLE]);
        book.worksheet_range(TITLE).unwrap()
    }

    #[test]
    fn saved_journal_exports_both_statuses_historical_values_and_signatures() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("tournament.champ");
        let target = dir.path().join("Журнал протестов.xlsx");
        let mut store = champ_mat::create_training_tournament(&source, Lang::Ru, 1).unwrap();
        store.save_report_officials(&officials()).unwrap();
        let division_id = store.list_divisions().unwrap()[0];
        let (division, bracket, _) = store.load_division(division_id).unwrap();
        let mut bracket = bracket.unwrap();
        let bout = bracket.pending_bouts()[0];
        bracket
            .decide(bout, Side::Red, WinMethod::ManualEntry)
            .unwrap();
        let number = bracket.bout(bout).unwrap().number;
        store
            .save_division(&division, Some(&bracket), None)
            .unwrap();
        let filed_at = Timestamp {
            date: Date::new(2026, 11, 22).unwrap(),
            time: TimeOfDay::new(13, 25).unwrap(),
        };
        let protest = Protest {
            id: ProtestId(0),
            division_id,
            bout: Some(bout),
            match_ended_at: None,
            filed_at,
            region_or_club: "Север".into(),
            coach_name: "Тренер команды".into(),
            athletes: vec![
                ProtestAthlete {
                    full_name: "Первый спортсмен".into(),
                    region_or_club: "Север".into(),
                },
                ProtestAthlete {
                    full_name: "Второй спортсмен".into(),
                    region_or_club: "Юг".into(),
                },
            ],
            category_number: "01007".into(),
            discipline_text: "Название при подаче".into(),
            dojang: "1".into(),
            chair_name: String::new(),
            content: "=1+1\nПроверить решение судей".into(),
            coach_signed: false,
            fee_paid: false,
            ruling: None,
        };
        let id = store.file_secretary_protest(protest.clone(), NOW).unwrap();
        store
            .rule_secretary_protest(
                id,
                ProtestDecision::Rejected,
                JUDGE.into(),
                filed_at,
                UnixMillis(NOW + 1000),
                "Результат подтверждён",
            )
            .unwrap();
        // Represent a recorded protest from before millisecond audit fields existed.
        store
            .save_protest(&Protest {
                id: ProtestId(id.0 + 1),
                content: "Ожидает проверки".into(),
                ..protest
            })
            .unwrap();
        drop(store);

        export(&source, &target).unwrap();
        let data = read(&target);
        let rows: Vec<_> = data.rows().collect();
        assert_eq!(data.width(), HEADERS.len());
        assert_eq!(rows[3][0].to_string(), id.0.to_string());
        assert_eq!(rows[3][1], Data::String("01007".into()));
        assert_eq!(rows[3][2].to_string(), "Название при подаче");
        assert_eq!(rows[3][4].to_string(), number.to_string());
        assert_eq!(
            rows[3][5].to_string(),
            "Первый спортсмен · Север\nВторой спортсмен · Юг"
        );
        assert_eq!(rows[3][6].to_string(), "Тренер команды");
        assert_eq!(rows[3][7].to_string(), "Север");
        assert_eq!(rows[3][8].to_string(), time_label(Some(NOW), filed_at));
        assert_eq!(rows[3][9].to_string(), "=1+1\nПроверить решение судей");
        assert_eq!(rows[3][10].to_string(), "Рассмотрен");
        assert_eq!(rows[3][11].to_string(), "Отклонён");
        assert_eq!(rows[3][12].to_string(), JUDGE);
        assert_eq!(
            rows[3][13].to_string(),
            time_label(Some(NOW + 1000), filed_at)
        );
        assert_eq!(rows[3][14].to_string(), "Результат подтверждён");
        assert_eq!(rows[3][15], Data::Float(0.0));
        assert_eq!(rows[4][8].to_string(), "22.11.2026 13:25");
        assert_eq!(rows[4][10].to_string(), "На рассмотрении");
        assert!(rows[4][11..].iter().all(|cell| cell == &Data::Empty));
        assert_eq!(rows[6][3].to_string(), JUDGE);
        assert_eq!(rows[7][6].to_string(), "Подпись");
        assert_eq!(rows[8][3].to_string(), SECRETARY);
        assert_eq!(rows[9][6].to_string(), "Подпись");
    }

    #[test]
    fn requires_officials_and_never_overwrites_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("tournament.champ");
        let target = dir.path().join("existing.xlsx");
        let mut store = champ_mat::create_training_tournament(&source, Lang::Ru, 1).unwrap();
        assert_eq!(
            export(&source, &target),
            Err("secretary.errors.reportOfficialsRequired".into())
        );
        assert!(!target.exists());
        store.save_report_officials(&officials()).unwrap();
        drop(store);
        std::fs::write(&target, b"keep this file").unwrap();
        assert_eq!(export(&source, &target), Err(EXISTS.into()));
        assert_eq!(std::fs::read(&target).unwrap(), b"keep this file");
        let empty = dir.path().join("empty.xlsx");
        export(&source, &empty).unwrap();
        assert_eq!(
            read(&empty).get((3, 0)).unwrap().to_string(),
            "Протестов нет"
        );
    }
}
