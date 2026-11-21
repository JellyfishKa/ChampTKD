//! SecTKD-compatible XLSX exports for the secretariat and tournament bot.

use std::{collections::BTreeMap, path::Path};

use champ_core::{places, Affiliation, Discipline, Mode, Participant, Place, QualKind};
use champ_mat::{board_category, Lang};
use champ_store::{ResultsSnapshot, Store};
use rust_xlsxwriter::{Format, Workbook, XlsxError};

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
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name("Протокол")?;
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
            if let Some(place) = placings.get(&entrant.id) {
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
                    Place::Eliminated | Place::Withdrawn => {}
                }
            }
            row += 1;
            number += 1;
        }
    }
    Ok(book)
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
