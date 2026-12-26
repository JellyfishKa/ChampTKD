//! SecTKD-compatible XLSX exports for the secretariat and tournament bot.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use champ_core::{
    places, Affiliation, AttemptOutcome, Discipline, DivisionEntryId, Mode, Participant, Place,
    QualKind, Side, WinMethod,
};
use champ_mat::{board_category, Lang};
use champ_store::{ReportOfficials, ResultsSnapshot, Store};
use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook, Worksheet, XlsxError};

const HEADERS: [(&str, f64); 11] = [
    ("№", 7.0),
    ("ФИО", 34.0),
    ("Дата рождения", 16.0),
    ("Спортивная квалификация", 20.0),
    ("Техническая квалификация", 20.0),
    ("Область, край, республика", 22.0),
    ("Федеральный округ", 18.0),
    ("ДСО, ведомство", 20.0),
    ("СК, ДЮСШ, СДЮСШОР", 28.0),
    ("Ф.И.О. тренера", 34.0),
    ("Призовое место", 16.0),
];

pub fn export(source: &Path, target: &Path, final_results: bool) -> Result<(), String> {
    let snapshot = Store::open(source)
        .and_then(|store| store.load_results_snapshot())
        .map_err(|error| error.to_string())?;
    let mut book = workbook(snapshot, final_results).map_err(|error| error.to_string())?;
    let directory = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary =
        tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    book.save_to_writer(temporary.as_file_mut())
        .map_err(|error| error.to_string())?;
    temporary
        .persist(target)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn workbook(mut snapshot: ResultsSnapshot, final_results: bool) -> Result<Workbook, XlsxError> {
    let mut regions = BTreeMap::<String, Vec<Vec<String>>>::new();
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name("Протокол")?;
    sheet.set_landscape();
    sheet.set_print_fit_to_pages(1, 0);
    let header = Format::new()
        .set_bold()
        .set_text_wrap()
        .set_background_color("D6E8F8");
    let category = Format::new().set_bold().set_background_color("EDF4FC");
    let section = Format::new().set_bold().set_background_color("BCD8F2");
    let last_column = if final_results { 10 } else { 9 };
    // The bot checks row 3 for column names. A title without «протокол» also lets
    // the place column identify an interim final export with no awards at its start.
    let title = if final_results {
        "Итоги турнира"
    } else {
        "Общий протокол"
    };
    sheet.merge_range(0, 0, 0, last_column, title, &section)?;
    sheet.merge_range(1, 0, 1, last_column, &snapshot.settings.name, &category)?;
    for (col, (label, width)) in HEADERS.iter().enumerate().take(last_column as usize + 1) {
        let col = col as u16;
        sheet.set_column_width(col, *width)?;
        sheet.write_string_with_format(2, col, *label, &header)?;
    }
    sheet.set_row_height(2, 32)?;
    sheet.set_freeze_panes(3, 0)?;

    let athletes: BTreeMap<_, _> = snapshot
        .entries
        .iter()
        .map(|entry| (entry.id, entry))
        .collect();
    let teams: BTreeMap<_, _> = snapshot.teams.iter().map(|team| (team.id, team)).collect();
    let blank = Affiliation::default();
    snapshot.divisions.sort_by_key(|data| {
        (
            category_day(data.division.code.as_deref()),
            data.mat,
            data.division.seq,
            data.division.id,
        )
    });
    let mut row = 3;
    let mut number = 1;
    let mut previous_day = None;
    let mut previous_mat = None;
    for data in &snapshot.divisions {
        let division = &data.division;
        if division.entrants.is_empty() {
            continue;
        }
        let day = category_day(division.code.as_deref());
        if day != previous_day {
            if let Some(day) = day {
                sheet.merge_range(row, 0, row, last_column, &format!("ДЕНЬ {day}"), &section)?;
                row += 1;
            }
            previous_day = day;
            previous_mat = None;
        }
        if Some(data.mat) != previous_mat {
            let label = data.mat.map_or("ДОЯНГ не назначен".into(), |mat| {
                format!("ДОЯНГ {mat}")
            });
            sheet.merge_range(row, 0, row, last_column, &label, &section)?;
            row += 1;
            previous_mat = Some(data.mat);
        }
        let mut plain = division.clone();
        plain.code = None;
        let label = board_category(&plain, Lang::Ru);
        let code = division
            .code
            .clone()
            .unwrap_or_else(|| division.id.0.to_string());
        let mode = if division.mode == Mode::Team {
            "командные, "
        } else {
            ""
        };
        let label = format!(
            "{code} {mode}{} — {label}",
            discipline_label(division.discipline)
        );
        sheet.merge_range(row, 0, row, last_column, &label, &category)?;
        row += 1;

        let placings = if final_results {
            if let Some(bracket) = &data.bracket {
                places(bracket)
            } else if let Some(scored) = &data.scored {
                scored
                    .placings()
                    .into_iter()
                    .filter(|_| {
                        scored.closed
                            || !matches!(
                                division.discipline,
                                Discipline::PowerMeter | Discipline::ChildPower
                            )
                    })
                    .filter_map(|p| p.place.map(|place| (p.id, place)))
                    .collect()
            } else {
                BTreeMap::new()
            }
        } else {
            BTreeMap::new()
        };
        let dsq_entrants: BTreeSet<DivisionEntryId> = if final_results {
            data.bracket
                .as_ref()
                .map(|bracket| {
                    let mut out = BTreeSet::new();
                    for (&key, bout) in &bracket.bouts {
                        if let Some(AttemptOutcome::Winner { side, method }) =
                            bout.attempts.last().map(|a| &a.outcome)
                        {
                            if matches!(
                                method,
                                WinMethod::OpponentDisqualified
                                    | WinMethod::OpponentAccumulatedPenalties
                            ) {
                                if let Ok((red, blue)) = bracket.bout_entrants(key) {
                                    let loser = match side {
                                        Side::Red => blue,
                                        Side::Blue => red,
                                    };
                                    if let Some(id) = loser {
                                        out.insert(id);
                                    }
                                }
                            }
                        }
                    }
                    for (&id, &method) in &bracket.withdraw_methods {
                        if matches!(
                            method,
                            WinMethod::OpponentDisqualified
                                | WinMethod::OpponentAccumulatedPenalties
                        ) {
                            out.insert(id);
                        }
                    }
                    out
                })
                .unwrap_or_default()
        } else {
            BTreeSet::new()
        };
        for entrant in &division.entrants {
            let (name, date, sport_rank, qualification, affiliation) = match entrant.participant {
                Participant::Athlete(id) => athletes.get(&id).map(|entry| {
                    (
                        entry.full_name.as_str(),
                        entry.birth_date,
                        entry.sport_rank.as_deref().unwrap_or(""),
                        entry.qual_for(division.discipline),
                        &entry.affiliation,
                    )
                }),
                Participant::Team(id) => teams
                    .get(&id)
                    .map(|team| (team.name.as_str(), None, "", None, &team.affiliation)),
            }
            .unwrap_or(("—", None, "", None, &blank));
            let date = date.map_or(String::new(), |d| {
                format!("{:02}.{:02}.{:04}", d.day, d.month, d.year)
            });
            let grade = qualification.map_or(String::new(), |q| match q.kind() {
                QualKind::Gup(n) => format!("{n} гуп"),
                QualKind::Dan(n) => format!("{n} дан"),
            });
            if final_results {
                regions
                    .entry(nonempty(&affiliation.region, "Регион не указан"))
                    .or_default()
                    .push(vec![
                        nonempty(&affiliation.club, "Клуб не указан"),
                        nonempty(&affiliation.coach, "Тренер не указан"),
                        name.to_owned(),
                        date.clone(),
                        match division.mode {
                            Mode::Individual => "Личное",
                            Mode::Team => "Команда",
                            Mode::Pair => "Пара",
                        }
                        .into(),
                        code.clone(),
                        label.clone(),
                        place_text(
                            placings.get(&entrant.id).copied(),
                            dsq_entrants.contains(&entrant.id),
                        ),
                    ]);
            }
            sheet.write_number(row, 0, number)?;
            for (col, value) in [
                name,
                &date,
                sport_rank,
                &grade,
                &affiliation.region,
                &affiliation.district,
                &affiliation.department,
                &affiliation.club,
                &affiliation.coach,
            ]
            .into_iter()
            .enumerate()
            {
                sheet.write_string(row, col as u16 + 1, value)?;
            }
            let is_dsq = dsq_entrants.contains(&entrant.id);
            if let Some(place) = placings.get(&entrant.id) {
                if is_dsq {
                    sheet.write_string(row, 10, place_text(Some(*place), true))?;
                } else {
                    match place {
                        Place::Exact(value) => {
                            sheet.write_number(row, 10, *value)?;
                        }
                        Place::SharedThird => {
                            sheet.write_number(row, 10, 3)?;
                        }
                        Place::Range { from, to } => {
                            sheet.write_string(row, 10, format!("{from}–{to}"))?;
                        }
                        Place::Eliminated => {
                            sheet.write_string(row, 10, "Выбыл")?;
                        }
                        Place::Withdrawn => {
                            sheet.write_string(row, 10, "Снят")?;
                        }
                    }
                }
            } else if final_results {
                // Incomplete categories remain visible alongside completed results.
                // A missing place is not a zero, a loss or an inferred medal.
                sheet.write_string(row, 10, "Место не определено")?;
            }
            row += 1;
            number += 1;
        }
    }
    append_signatures(sheet, row + 1, last_column, &snapshot.officials)?;
    let mut used = BTreeSet::from(["протокол".to_owned(), "history".to_owned()]);
    for (region, mut rows) in regions {
        rows.sort(); // club → coach → athlete → category; every participation stays a row.
        let name = region_sheet_name(&region, &mut used);
        let sheet = book.add_worksheet();
        sheet.set_name(&name)?;
        sheet.set_landscape();
        sheet.set_print_fit_to_pages(1, 0);
        sheet.merge_range(0, 0, 0, 7, &region, &section)?;
        sheet.merge_range(1, 0, 1, 7, &snapshot.settings.name, &category)?;
        for (column, title) in [
            "Клуб",
            "Тренер",
            "Спортсмен / команда",
            "Дата рождения",
            "Участие",
            "Код категории",
            "Категория",
            "Место / статус",
        ]
        .iter()
        .enumerate()
        {
            sheet.write_string_with_format(2, column as u16, *title, &header)?;
            sheet.set_column_width(column as u16, if column == 6 { 65 } else { 25 })?;
        }
        sheet.set_freeze_panes(3, 3)?;
        for (index, values) in rows.iter().enumerate() {
            for (column, value) in values.iter().enumerate() {
                sheet.write_string(index as u32 + 3, column as u16, value)?;
            }
        }
        if !rows.is_empty() {
            sheet.autofilter(2, 0, rows.len() as u32 + 2, 7)?;
        }
        append_signatures(sheet, rows.len() as u32 + 4, 7, &snapshot.officials)?;
    }
    Ok(book)
}

pub(crate) fn append_signatures(
    sheet: &mut Worksheet,
    first_row: u32,
    last_column: u16,
    officials: &ReportOfficials,
) -> Result<(), XlsxError> {
    let name_format = Format::new()
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap();
    let role_format = name_format.clone().set_bold();
    let line = Format::new().set_border_bottom(FormatBorder::Thin);
    let caption = Format::new()
        .set_font_size(9)
        .set_align(FormatAlign::Center);
    for (row, role, name) in [
        (
            first_row,
            "Главный судья соревнований",
            &officials.chief_judge,
        ),
        (
            first_row + 2,
            "Главный секретарь соревнований",
            &officials.chief_secretary,
        ),
    ] {
        sheet.set_row_height(row, 44)?;
        sheet.merge_range(row, 0, row, 2, role, &role_format)?;
        sheet.merge_range(row, 3, row, 5, name.trim(), &name_format)?;
        sheet.merge_range(row, 6, row, last_column, "", &line)?;
        sheet.merge_range(row + 1, 6, row + 1, last_column, "Подпись", &caption)?;
    }
    Ok(())
}

fn nonempty(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.into()
    } else {
        value.trim().into()
    }
}

fn place_text(place: Option<Place>, dsq: bool) -> String {
    let base = match place {
        Some(Place::Exact(value)) => value.to_string(),
        Some(Place::SharedThird) => "3".into(),
        Some(Place::Range { from, to }) => format!("{from}–{to}"),
        Some(Place::Eliminated) => "Выбыл".into(),
        Some(Place::Withdrawn) => "Снят".into(),
        None => "Место не определено".into(),
    };
    if dsq && place.is_some() {
        format!("{base} (DSQ)")
    } else {
        base
    }
}

fn region_sheet_name(region: &str, used: &mut BTreeSet<String>) -> String {
    let clean: String = region
        .chars()
        .map(|c| {
            if c.is_control() || "[]:*?/\\".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let base = nonempty(clean.trim_matches([' ', '\'']), "Регион");
    for index in 1.. {
        let suffix = if index == 1 {
            String::new()
        } else {
            format!(" ({index})")
        };
        let limit = 31 - suffix.len();
        let mut candidate = String::new();
        let mut length = 0;
        for c in base.chars() {
            if length + c.len_utf16() > limit {
                break;
            }
            candidate.push(c);
            length += c.len_utf16();
        }
        candidate = candidate.trim_end_matches([' ', '\'']).to_owned();
        candidate.push_str(&suffix);
        if used.insert(candidate.to_lowercase()) {
            return candidate;
        }
    }
    unreachable!()
}

pub(crate) fn category_day(code: Option<&str>) -> Option<u8> {
    let bytes = code?.as_bytes();
    (bytes.len() == 5 && bytes.iter().all(u8::is_ascii_digit))
        .then(|| bytes[0] - b'0')
        .filter(|day| *day != 0)
}

pub(crate) fn discipline_label(discipline: Discipline) -> &'static str {
    match discipline {
        Discipline::Sparring(_) => "Спарринг",
        Discipline::Tul => "Туль",
        Discipline::Traditional => "Традиционный поединок",
        Discipline::Breaking => "Разбивание досок",
        Discipline::PowerMeter => "Сила удара",
        Discipline::ChildPower => "Детская сила удара",
        Discipline::SpecialTechnique => "Спецтехника",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::{open_workbook, Data, Reader, Xlsx};
    use champ_core::{
        DivisionId, ScoredFormat, ScoredList, Side, StrikeResult, TiedThird, WinMethod,
    };

    fn mixed_snapshot() -> ResultsSnapshot {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("protocol.champ");
        let input = serde_json::from_value(serde_json::json!({
            "name":"Protocol test", "date":{"year":2026,"month":11,"day":23},
            "signups":"Athlete A\tClub\t2010\tM\t57\nAthlete B\tClub\t2010\tM\t57"
        }))
        .unwrap();
        crate::secretary::prepare(&path, input).unwrap();
        let mut data = Store::open(&path).unwrap().load_results_snapshot().unwrap();
        assert_eq!(data.divisions.len(), 1);
        let bracket = data.divisions[0].bracket.as_mut().unwrap();
        while let Some(key) = bracket.pending_bouts().first().copied() {
            bracket
                .decide(key, Side::Red, WinMethod::ManualEntry)
                .unwrap();
        }
        let source = &data.divisions[0];
        let mut division = source.division.clone();
        division.id = DivisionId(2);
        division.discipline = Discipline::PowerMeter;
        division.seq = 2;
        let ids: Vec<_> = division.entrants.iter().map(|e| e.id).collect();
        let scored = ScoredList::from_order(
            ScoredFormat {
                strikes: 1,
                strike_names: vec![],
            },
            TiedThird::ShareTwoBronzes,
            &ids,
        );
        data.divisions.push(champ_store::ResultsDivision {
            division,
            mat: Some(1),
            bracket: None,
            scored: Some(scored),
        });
        data
    }

    fn cells(snapshot: ResultsSnapshot, final_results: bool) -> calamine::Range<Data> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("protocol.xlsx");
        workbook(snapshot, final_results)
            .unwrap()
            .save(&path)
            .unwrap();
        let mut book: Xlsx<_> = open_workbook(&path).unwrap();
        book.worksheet_range("Протокол").unwrap()
    }

    #[test]
    fn final_protocol_keeps_completed_results_and_marks_missing_power_places() {
        let sheet = cells(mixed_snapshot(), true);
        let places: Vec<_> = sheet
            .rows()
            .filter(|r| matches!(r.first(), Some(Data::Float(_)) | Some(Data::Int(_))))
            .map(|r| r[10].to_string())
            .collect();
        assert_eq!(places.len(), 4);
        assert!(places[..2].contains(&"1".into()));
        assert!(places[..2].contains(&"2".into()));
        assert_eq!(&places[2..], ["Место не определено", "Место не определено"]);
        assert!(sheet
            .rows()
            .any(|r| r[0].to_string().contains("Сила удара")));
    }

    #[test]
    fn completed_power_results_are_not_excluded_or_replaced_by_missing_status() {
        let mut data = mixed_snapshot();
        let ids: Vec<_> = data.divisions[1]
            .division
            .entrants
            .iter()
            .map(|e| e.id)
            .collect();
        let list = data.divisions[1].scored.as_mut().unwrap();
        for (index, id) in ids.into_iter().enumerate() {
            list.set_strike(id, 1, 1, StrikeResult::Points(10 + index as u32))
                .unwrap();
        }
        list.closed = true;
        let sheet = cells(data, true);
        let places: Vec<_> = sheet
            .rows()
            .filter(|r| matches!(r.first(), Some(Data::Float(_)) | Some(Data::Int(_))))
            .map(|r| r[10].to_string())
            .collect();
        assert_eq!(places.len(), 4);
        assert!(places[2..].contains(&"1".into()) && places[2..].contains(&"2".into()));
    }

    #[test]
    fn general_protocol_remains_without_results_column() {
        assert_eq!(cells(mixed_snapshot(), false).width(), 10);
    }

    #[test]
    fn regional_sheets_group_club_coach_athlete_and_keep_pending_categories() {
        let mut data = mixed_snapshot();
        for entry in &mut data.entries {
            entry.affiliation.region = "Север".into();
            entry.affiliation.coach = "Тренер".into();
        }
        data.entries[0].affiliation.club = "Я клуб".into();
        data.entries[1].affiliation.club = "А клуб".into();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("regions.xlsx");
        workbook(data, true).unwrap().save(&path).unwrap();
        let mut book: Xlsx<_> = open_workbook(&path).unwrap();
        assert_eq!(book.sheet_names(), ["Протокол", "Север"]);
        let region = book.worksheet_range("Север").unwrap();
        let rows: Vec<_> = region.rows().skip(3).take(4).collect();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0][0].to_string(), "А клуб");
        assert_eq!(rows[1][0].to_string(), "А клуб");
        assert_eq!(rows[2][0].to_string(), "Я клуб");
        assert_eq!(
            rows.iter()
                .filter(|row| row[7] == "Место не определено")
                .count(),
            2
        );
        assert_eq!(
            rows.iter()
                .filter(|row| row[6].to_string().contains("Сила удара"))
                .count(),
            2
        );
    }

    #[test]
    fn protocol_footers_name_both_officials_on_every_sheet() {
        const JUDGE: &str = "Судейкин Сергей Александрович";
        const SECRETARY: &str = "Секретарёв Андрей Валерьевич";
        let dir = tempfile::tempdir().unwrap();
        for final_results in [false, true] {
            let mut snapshot = mixed_snapshot();
            snapshot.officials = ReportOfficials {
                chief_judge: JUDGE.into(),
                chief_secretary: SECRETARY.into(),
            };
            let path = dir.path().join(format!("protocol-{final_results}.xlsx"));
            workbook(snapshot, final_results)
                .unwrap()
                .save(&path)
                .unwrap();
            let mut book: Xlsx<_> = open_workbook(&path).unwrap();
            assert_eq!(book.sheet_names().len(), if final_results { 2 } else { 1 });
            for name in book.sheet_names() {
                let sheet = book.worksheet_range(&name).unwrap();
                let rows: Vec<_> = sheet.rows().collect();
                if name == "Протокол" {
                    assert_eq!(rows[2][0].to_string(), "№");
                    assert_eq!(rows[2][1].to_string(), "ФИО");
                    assert_eq!(sheet.width(), if final_results { 11 } else { 10 });
                }
                let footer = &rows[rows.len() - 4..];
                assert_eq!(footer[0][0].to_string(), "Главный судья соревнований");
                assert_eq!(footer[0][3].to_string(), JUDGE);
                assert_eq!(footer[0][6], Data::Empty);
                assert_eq!(footer[1][6].to_string(), "Подпись");
                assert_eq!(footer[2][0].to_string(), "Главный секретарь соревнований");
                assert_eq!(footer[2][3].to_string(), SECRETARY);
                assert_eq!(footer[2][6], Data::Empty);
                assert_eq!(footer[3][6].to_string(), "Подпись");
            }
        }
    }

    #[test]
    fn worksheet_names_are_valid_unique_and_missing_affiliation_is_explicit() {
        let mut used = BTreeSet::from(["протокол".into(), "history".into()]);
        let mut book = Workbook::new();
        for raw in [
            "Протокол",
            "протокол",
            "History",
            "A/B",
            "A:B",
            "''",
            "Очень длинное название региона Российской Федерации",
            "Очень длинное название региона Российской Федерации 2",
        ] {
            let name = region_sheet_name(raw, &mut used);
            assert!(name.encode_utf16().count() <= 31);
            book.add_worksheet().set_name(&name).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        book.save(dir.path().join("names.xlsx")).unwrap();
        let mut data = mixed_snapshot();
        for entry in &mut data.entries {
            entry.affiliation = Affiliation::default();
        }
        let path = dir.path().join("missing.xlsx");
        workbook(data, true).unwrap().save(&path).unwrap();
        let mut book: Xlsx<_> = open_workbook(&path).unwrap();
        let missing = book.worksheet_range("Регион не указан").unwrap();
        assert_eq!(missing.get((3, 0)).unwrap().to_string(), "Клуб не указан");
        assert_eq!(missing.get((3, 1)).unwrap().to_string(), "Тренер не указан");
        let path = dir.path().join("general.xlsx");
        workbook(mixed_snapshot(), false)
            .unwrap()
            .save(&path)
            .unwrap();
        let book: Xlsx<_> = open_workbook(&path).unwrap();
        assert_eq!(book.sheet_names(), ["Протокол"]);
    }

    #[test]
    fn dsq_preserves_stage_place_with_dsq_note_in_main_and_region_sheets() {
        // 7.2: An entrant disqualified in the final keeps 2nd place with "(DSQ)" marker.
        let mut data = mixed_snapshot();
        data.entries[0].affiliation.region = "Мордовия".into();
        data.entries[1].affiliation.region = "Мордовия".into();
        let bracket = data.divisions[0].bracket.as_mut().unwrap();
        for bout in bracket.bouts.values_mut() {
            if let Some(last) = bout.attempts.last_mut() {
                if let AttemptOutcome::Winner { method, .. } = &mut last.outcome {
                    *method = WinMethod::OpponentDisqualified;
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dsq_protocol.xlsx");
        workbook(data, true).unwrap().save(&path).unwrap();
        let mut book: Xlsx<_> = open_workbook(&path).unwrap();
        let main_sheet = book.worksheet_range("Протокол").unwrap();
        let main_places: Vec<String> = main_sheet
            .rows()
            .filter(|r| matches!(r.first(), Some(Data::Float(_)) | Some(Data::Int(_))))
            .map(|r| r[10].to_string())
            .collect();
        assert!(
            main_places.iter().any(|p| p == "2 (DSQ)"),
            "expected preserved 2nd place with DSQ marker, got {main_places:?}"
        );
        let region_sheet = book.worksheet_range("Мордовия").unwrap();
        let region_places: Vec<String> = region_sheet
            .rows()
            .skip(3)
            .filter_map(|r| r.get(7).map(|c| c.to_string()))
            .collect();
        assert!(
            region_places.iter().any(|p| p == "2 (DSQ)"),
            "expected DSQ marker in regional sheet, got {region_places:?}"
        );
    }
}
