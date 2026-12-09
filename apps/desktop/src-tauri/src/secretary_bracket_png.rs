//! Lossless public brackets and power scorecards rendered from one tournament snapshot.
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufWriter},
    path::{Path, PathBuf},
};

use champ_core::{
    places, BoutKey, Bracket, Discipline, DivisionEntryId, DivisionId, DivisionState, Medal,
    Participant, ScoredList, Side, StrikeResult,
};
use champ_mat::{board_category, Lang};
use champ_store::{ResultsDivision, ResultsSnapshot, Store};
use fontdue::{Font, FontSettings};

use crate::{secretary_protocol::discipline_label, secretary_reports::division_state};

type Color = [u8; 3];
const INK: Color = [23, 35, 58];
const MUTED: Color = [79, 94, 117];
const LINE: Color = [177, 190, 206];
const WHITE: Color = [255; 3];
const RED: Color = [157, 40, 55];
const BLUE: Color = [35, 75, 149];
const PAGE: Color = [241, 245, 250];
const WIN: Color = [227, 243, 230];
const PAD: usize = 36;
const CARD_W: usize = 395;
const CARD_H: usize = 79;
const COLUMN_GAP: usize = 52;
const PAIR_PITCH: usize = 104;
const HEADER_ACCENT: Color = [172, 196, 227];
const HEADER_HEIGHT: usize = 135;
const TOP: usize = 185;
const SIGNATURE_HEIGHT: usize = 106;
const SIGNATURE_NAME_SIZE: f32 = 18.;
const SIGNATURE_LINE_HEIGHT: usize = 21;
const PODIUM_HEADING_HEIGHT: usize = 49;
const PODIUM_ROW_HEIGHT: usize = 32;
const FILE_EXISTS: &str = "secretary.errors.reportBracketsExist";

fn error(problem: impl std::fmt::Display) -> String {
    problem.to_string()
}

/// Exports one PNG per drawn bracket or power scorecard. A preflight collision rejects the batch.
pub fn export(source: &Path, folder: &Path) -> Result<usize, String> {
    let snapshot = Store::open(source)
        .and_then(|store| store.load_results_snapshot())
        .map_err(error)?;
    export_snapshot(&snapshot, folder, desktop_file_name)
}

/// Exports only completed categories, optionally restricted to one selected category.
pub fn export_results(
    source: &Path,
    folder: &Path,
    division: Option<DivisionId>,
) -> Result<usize, String> {
    let snapshot = Store::open(source)
        .and_then(|store| store.load_results_snapshot())
        .map_err(error)?;
    if !snapshot.officials.is_complete() {
        return Err("secretary.errors.reportOfficialsRequired".into());
    }
    export_images(&snapshot, folder, desktop_file_name, false, |data| {
        division.is_none_or(|id| data.division.id == id)
            && division_state(data) == DivisionState::Finished
    })
}

enum PublicSheet<'a> {
    Bracket(&'a Bracket),
    Power(&'a ScoredList),
}

fn public_sheet(data: &ResultsDivision) -> Option<PublicSheet<'_>> {
    if matches!(
        data.division.discipline,
        Discipline::PowerMeter
            | Discipline::Breaking
            | Discipline::ChildPower
            | Discipline::SpecialTechnique
    ) {
        return data.scored.as_ref().map(PublicSheet::Power);
    }
    data.bracket.as_ref().map(PublicSheet::Bracket)
}

pub(crate) fn has_public_image(data: &ResultsDivision) -> bool {
    public_sheet(data).is_some()
}

pub(crate) fn export_snapshot(
    snapshot: &ResultsSnapshot,
    folder: &Path,
    file_name: impl Fn(i64, &str) -> String,
) -> Result<usize, String> {
    export_images(snapshot, folder, file_name, true, |_| true)
}

fn export_images(
    snapshot: &ResultsSnapshot,
    folder: &Path,
    file_name: impl Fn(i64, &str) -> String,
    include_roster: bool,
    include: impl Fn(&ResultsDivision) -> bool,
) -> Result<usize, String> {
    let jobs: Vec<_> = snapshot
        .divisions
        .iter()
        .filter(|data| include(data))
        .filter_map(|data| {
            let sheet = public_sheet(data)?;
            let title = board_category(&data.division, Lang::Ru);
            let discipline = discipline_label(data.division.discipline);
            let name = file_title(&title, data.division.code.as_deref(), discipline);
            let path = folder.join(file_name(data.division.id.0, &name));
            Some((data, sheet, title, discipline, path))
        })
        .collect();
    for (_, _, _, _, path) in &jobs {
        if path.try_exists().map_err(error)? {
            return Err(FILE_EXISTS.into());
        }
    }
    if jobs.is_empty() {
        return Ok(0);
    }
    let font = system_font()?;
    let mut staged = Vec::with_capacity(jobs.len());
    for (data, sheet, title, discipline, path) in jobs {
        let participants = data
            .division
            .entrants
            .iter()
            .map(|entry| (entry.id, person(snapshot, entry.participant)))
            .collect();
        let image = match &sheet {
            PublicSheet::Bracket(bracket) => draw(
                &font,
                bracket,
                &participants,
                &snapshot.settings.name,
                &title,
                discipline,
                data.mat,
            ),
            PublicSheet::Power(list) => draw_power(
                &font,
                list,
                &participants,
                &snapshot.settings.name,
                &title,
                discipline,
                data.mat,
            ),
        }?;
        let podium = prize_names(&sheet, division_state(data), &participants);
        let image = append_details(image, snapshot, include_roster.then_some(data), &podium)?;
        let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(error)?;
        image.write(temp.as_file_mut())?;
        staged.push((temp, path));
    }

    let mut created = Vec::with_capacity(staged.len());
    for (temp, path) in staged {
        if let Err(problem) = temp.persist_noclobber(&path) {
            for output in created {
                let _ = fs::remove_file(output);
            }
            if problem.error.kind() == io::ErrorKind::AlreadyExists {
                return Err(FILE_EXISTS.into());
            }
            return Err(error(problem));
        }
        created.push(path);
    }
    Ok(created.len())
}

fn desktop_file_name(id: i64, title: &str) -> String {
    format!("{} [{id}].png", file_stem(title))
}

fn file_title(title: &str, code: Option<&str>, discipline: &str) -> String {
    match title
        .split_once(" · ")
        .filter(|(prefix, _)| Some(*prefix) == code)
    {
        Some((code, category)) => format!("{code} · {discipline} — {category}"),
        None => format!("{discipline} — {title}"),
    }
}

fn file_stem(title: &str) -> String {
    let name: String = title
        .chars()
        .take(100)
        .map(|ch| {
            if ch.is_control() || r#"<>:"/\|?*"#.contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() { "Сетка" } else { name }.to_owned()
}

fn system_font() -> Result<Font, String> {
    let mut paths = Vec::new();
    if let Some(windows) = std::env::var_os("SystemRoot") {
        let fonts = PathBuf::from(windows).join("Fonts");
        paths.extend(["segoeui.ttf", "arial.ttf"].map(|name| fonts.join(name)));
    }
    paths.extend([
        PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf"),
    ]);
    for path in paths {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                return Ok(font);
            }
        }
    }
    Err("Не найден системный шрифт для экспорта сеток PNG.".into())
}

fn person(snapshot: &ResultsSnapshot, participant: Participant) -> (&str, &str) {
    match participant {
        Participant::Athlete(id) => snapshot
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| (entry.full_name.as_str(), entry.affiliation.club.as_str())),
        Participant::Team(id) => snapshot
            .teams
            .iter()
            .find(|team| team.id == id)
            .map(|team| (team.name.as_str(), team.affiliation.club.as_str())),
    }
    .unwrap_or(("Участник не найден", ""))
}

fn prize_names<'a>(
    sheet: &PublicSheet<'_>,
    state: DivisionState,
    participants: &BTreeMap<DivisionEntryId, (&'a str, &str)>,
) -> [Vec<&'a str>; 3] {
    let mut podium: [Vec<&str>; 3] = Default::default();
    if state != DivisionState::Finished {
        return podium;
    }
    let results = match sheet {
        PublicSheet::Bracket(bracket) => places(bracket),
        PublicSheet::Power(list) => list
            .placings()
            .into_iter()
            .filter_map(|row| row.place.map(|place| (row.id, place)))
            .collect(),
    };
    for (id, place) in results {
        let index = match place.medal() {
            Some(Medal::Gold) => 0,
            Some(Medal::Silver) => 1,
            Some(Medal::Bronze) => 2,
            None => continue,
        };
        if let Some(&(name, _)) = participants.get(&id) {
            podium[index].push(name);
        }
    }
    podium
}

fn append_details<'a>(
    image: Canvas<'a>,
    snapshot: &ResultsSnapshot,
    roster: Option<&ResultsDivision>,
    podium: &[Vec<&str>; 3],
) -> Result<Canvas<'a>, String> {
    let podium_height = if podium.iter().all(Vec::is_empty) {
        0
    } else {
        PODIUM_HEADING_HEIGHT
            + podium.iter().map(|names| names.len().max(1)).sum::<usize>() * PODIUM_ROW_HEIGHT
    };
    let base = image.height + podium_height;
    let signature_top = base + roster.map_or(PAD, |data| 52 + data.division.entrants.len() * 76);
    let signature_width = (image.width - 3 * PAD) / 2;
    let names = [
        &snapshot.officials.chief_judge,
        &snapshot.officials.chief_secretary,
    ]
    .map(|name| wrap_signature_name(image.font, name, signature_width));
    let extra_height = names
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .saturating_sub(1)
        * SIGNATURE_LINE_HEIGHT;
    let height = signature_top + SIGNATURE_HEIGHT + extra_height + PAD;
    let mut extended = Canvas::new(image.font, image.width, height)?;
    extended.pixels[..image.pixels.len()].copy_from_slice(&image.pixels);
    if podium_height != 0 {
        draw_podium(&mut extended, image.height, podium_height, podium);
    }
    if let Some(data) = roster {
        extended.text(
            "Участники · клуб · регион · тренер",
            PAD,
            base + 26,
            image.width - PAD * 2,
            20.,
            INK,
        );
        draw_roster(&mut extended, snapshot, data, base);
    }
    draw_signatures(&mut extended, signature_top, extra_height, &names);
    Ok(extended)
}

fn draw_roster(
    canvas: &mut Canvas<'_>,
    snapshot: &ResultsSnapshot,
    data: &ResultsDivision,
    base: usize,
) {
    let width = canvas.width - PAD * 2;
    for (index, entrant) in data.division.entrants.iter().enumerate() {
        let (name, _) = person(snapshot, entrant.participant);
        let affiliation = match entrant.participant {
            Participant::Athlete(id) => snapshot
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| &entry.affiliation),
            Participant::Team(id) => snapshot
                .teams
                .iter()
                .find(|team| team.id == id)
                .map(|team| &team.affiliation),
        };
        let top = base + 52 + index * 76;
        canvas.text(name, PAD, top + 18, width, 19., INK);
        if let Some(affiliation) = affiliation {
            let place = [&affiliation.club, &affiliation.region]
                .into_iter()
                .filter(|value| !value.is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" · ");
            canvas.text(&place, PAD, top + 39, width, 16., MUTED);
            if !affiliation.coach.is_empty() {
                canvas.text(
                    &format!("Тренер · {}", affiliation.coach),
                    PAD,
                    top + 60,
                    width,
                    16.,
                    MUTED,
                );
            }
        }
    }
}

fn draw_podium(canvas: &mut Canvas<'_>, top: usize, height: usize, podium: &[Vec<&str>; 3]) {
    let width = canvas.width - PAD * 2;
    canvas.rect(PAD, top, width, height, WHITE);
    canvas.text("Призовые места", PAD + 16, top + 29, width - 32, 23., INK);
    let mut y = top + PODIUM_HEADING_HEIGHT;
    let colors = [[245, 232, 186], [232, 238, 243], [240, 226, 216]];
    for (index, names) in podium.iter().enumerate() {
        let names = if names.is_empty() {
            &["—"][..]
        } else {
            names
        };
        for name in names {
            canvas.rect(PAD + 16, y - 6, 85, 26, colors[index]);
            canvas.text(
                &format!("{} место", index + 1),
                PAD + 24,
                y + 12,
                73,
                16.,
                INK,
            );
            canvas.text(name, PAD + 121, y + 12, width - 137, 19., INK);
            y += PODIUM_ROW_HEIGHT;
        }
    }
    canvas.rect(PAD, top + height - 1, width, 1, LINE);
}

fn wrap_signature_name<'a>(font: &Font, name: &'a str, width: usize) -> Vec<&'a str> {
    let mut rest = name.trim();
    let mut lines = Vec::new();
    while !rest.is_empty() {
        let mut used = 0.;
        let mut end = rest.len();
        for (index, ch) in rest.char_indices() {
            used += font.metrics(ch, SIGNATURE_NAME_SIZE).advance_width;
            // Leave room for a glyph that extends beyond its advance width.
            if used > width.saturating_sub(4) as f32 && index > 0 {
                end = index;
                if !ch.is_whitespace() {
                    end = rest[..end]
                        .rfind(char::is_whitespace)
                        .filter(|index| *index > 0)
                        .unwrap_or(end);
                }
                break;
            }
        }
        lines.push(rest[..end].trim_end());
        rest = rest[end..].trim_start();
    }
    lines
}

fn draw_signatures(
    canvas: &mut Canvas<'_>,
    top: usize,
    extra_height: usize,
    names: &[Vec<&str>; 2],
) {
    let width = (canvas.width - 3 * PAD) / 2;
    for (column, role) in [
        "Главный судья соревнований",
        "Главный секретарь соревнований",
    ]
    .into_iter()
    .enumerate()
    {
        let x = PAD + column * (width + PAD);
        canvas.text(role, x, top + 26, width, 19., INK);
        for (line, name) in names[column].iter().enumerate() {
            canvas.text(
                name,
                x,
                top + 52 + line * SIGNATURE_LINE_HEIGHT,
                width,
                SIGNATURE_NAME_SIZE,
                INK,
            );
        }
        canvas.rect(x, top + 72 + extra_height, width, 2, INK);
        let caption = if names[column].is_empty() {
            "Подпись / ФИО"
        } else {
            "Подпись"
        };
        canvas.text(caption, x, top + 94 + extra_height, width, 16., MUTED);
    }
}

fn round_label(round: u8) -> String {
    match round {
        1 => "Финал".into(),
        2 => "Полуфинал".into(),
        3 => "Четвертьфинал".into(),
        _ => format!(
            "1/{} финала",
            1u64.checked_shl(u32::from(round - 1)).unwrap_or(0)
        ),
    }
}

fn card_y(pair: usize, level: usize) -> usize {
    let pitch = PAIR_PITCH << level;
    TOP + pair * pitch + (pitch - PAIR_PITCH) / 2
}

fn draw_header(
    canvas: &mut Canvas<'_>,
    tournament: &str,
    title: &str,
    discipline: &str,
    mat: Option<u16>,
) {
    let width = canvas.width;
    canvas.rect(0, 0, width, HEADER_HEIGHT, INK);
    let header_width = width - PAD * 2;
    canvas.text(tournament, PAD, 32, header_width, 19., HEADER_ACCENT);
    let session = mat.map_or_else(
        || discipline.to_uppercase(),
        |mat| format!("{} · ДОЯНГ {mat}", discipline.to_uppercase()),
    );
    canvas.text(&session, PAD, 66, header_width, 24., HEADER_ACCENT);
    canvas.text(title, PAD, 108, header_width, 30., WHITE);
}

fn draw<'a>(
    font: &'a Font,
    bracket: &Bracket,
    names: &BTreeMap<DivisionEntryId, (&str, &str)>,
    tournament: &str,
    title: &str,
    discipline: &str,
    mat: Option<u16>,
) -> Result<Canvas<'a>, String> {
    let levels = usize::from(bracket.depth);
    let first_pairs = bracket
        .slots
        .get(levels)
        .map_or(0, |slots| slots.len() / 2)
        .max(1);
    let width = (2 * PAD + levels.max(1) * CARD_W + levels.saturating_sub(1) * COLUMN_GAP).max(850);
    let height = TOP
        + first_pairs * PAIR_PITCH
        + PAD
        + if bracket.third_place.is_some() {
            PAIR_PITCH + 25
        } else {
            0
        };
    let mut canvas = Canvas::new(font, width, height)?;
    draw_header(&mut canvas, tournament, title, discipline, mat);
    if levels == 0 {
        let sole = bracket
            .slots
            .first()
            .and_then(|slots| slots.first())
            .and_then(|slot| slot.entrant);
        let name = sole.and_then(|id| names.get(&id)).map_or("—", |row| row.0);
        canvas.text("Один участник · без боя", PAD, TOP - 12, CARD_W, 20., MUTED);
        canvas.text(name, PAD, TOP + 30, CARD_W, 23., INK);
        return Ok(canvas);
    }
    for (level, round) in (1..=bracket.depth).rev().enumerate() {
        let x = PAD + level * (CARD_W + COLUMN_GAP);
        canvas.text(&round_label(round), x, TOP - 16, CARD_W, 21., INK);
        let count = bracket
            .slots
            .get(usize::from(round))
            .map_or(0, |slots| slots.len() / 2);
        for pair in 0..count {
            let y = card_y(pair, level);
            if level > 0 {
                let left = x - COLUMN_GAP;
                let middle = left + COLUMN_GAP / 2;
                for side in 0..2 {
                    let from = card_y(pair * 2 + side, level - 1) + CARD_H / 2;
                    let to = y + 37 + side * 26;
                    canvas.rect(left, from, middle - left, 2, LINE);
                    canvas.rect(middle, from.min(to), 2, from.abs_diff(to) + 2, LINE);
                    canvas.rect(middle, to, x - middle, 2, LINE);
                }
            }
            let key = BoutKey::Main {
                round,
                pair: u32::try_from(pair).map_err(error)?,
            };
            card(&mut canvas, bracket, names, key, x, y);
        }
    }
    if bracket.third_place.is_some() {
        let x = PAD + (levels - 1) * (CARD_W + COLUMN_GAP);
        let y = TOP + first_pairs * PAIR_PITCH + 25;
        canvas.text("Третье место", x, y - 12, CARD_W, 21., INK);
        card(&mut canvas, bracket, names, BoutKey::ThirdPlace, x, y);
    }
    Ok(canvas)
}

fn strike_text(strike: Option<&StrikeResult>) -> String {
    match strike {
        Some(StrikeResult::Points(points)) => points.to_string(),
        Some(StrikeResult::Refused) => "Отказ".into(),
        Some(StrikeResult::Void) => "Незачёт".into(),
        None => String::new(),
    }
}

fn draw_power<'a>(
    font: &'a Font,
    list: &ScoredList,
    names: &BTreeMap<DivisionEntryId, (&str, &str)>,
    tournament: &str,
    title: &str,
    discipline: &str,
    mat: Option<u16>,
) -> Result<Canvas<'a>, String> {
    const ROW: usize = 39;
    let main_round = 1;
    let board: BTreeMap<_, _> = list
        .leaderboard()
        .into_iter()
        .map(|row| (row.id, row))
        .collect();
    let protocols: BTreeMap<_, _> = list
        .rows
        .iter()
        .map(|row| ((row.entrant, row.round_no), &row.strikes))
        .collect();
    let rerounds: Vec<_> = list
        .rounds
        .iter()
        .filter(|round| round.round_no != main_round)
        .collect();
    let mut columns = vec![
        ("№".into(), 50),
        ("Участник".into(), 335),
        ("Клуб / команда".into(), 255),
    ];
    for attempt in 1..=list.format.strikes {
        columns.push((
            if list.format.strikes == 1 {
                "Удар".into()
            } else {
                format!("Удар {attempt}")
            },
            94,
        ));
    }
    columns.push(("Результат".into(), 105));
    for (index, _) in rerounds.iter().enumerate() {
        columns.push((format!("Перебивка {}", index + 1), 119));
    }
    if rerounds.is_empty() {
        columns.push(("Перебивка".into(), 119));
    }
    columns.push(("Место".into(), 82));
    let table_width = columns.iter().map(|(_, width)| width).sum::<usize>();
    let height = TOP + (list.entrants.len() + 1) * ROW + PAD;
    let mut canvas = Canvas::new(font, table_width + 2 * PAD, height)?;
    draw_header(&mut canvas, tournament, title, discipline, mat);
    let started = board
        .values()
        .any(|row| row.strikes_done > 0 || row.withdrawn);
    let status = if list.closed {
        "Итоговый протокол"
    } else if started {
        "Промежуточный протокол · места могут измениться"
    } else {
        "Стартовый лист · по порядку выступления"
    };
    canvas.text(status, PAD, TOP - 14, table_width, 19., INK);
    canvas.rect(PAD, TOP, table_width, ROW, [224, 231, 243]);
    let mut x = PAD;
    for (label, width) in &columns {
        canvas.text(label, x + 9, TOP + 25, width - 17, 17., INK);
        x += width;
    }
    for (index, entrant) in list.entrants.iter().enumerate() {
        let y = TOP + (index + 1) * ROW;
        canvas.rect(
            PAD,
            y,
            table_width,
            ROW,
            if index % 2 == 0 { WHITE } else { PAGE },
        );
        canvas.rect(PAD, y + ROW - 1, table_width, 1, LINE);
        let (name, club) = names.get(&entrant.id).copied().unwrap_or(("—", ""));
        let mut cells = vec![entrant.order.to_string(), name.into(), club.into()];
        let main = protocols.get(&(entrant.id, main_round));
        cells.extend(
            (1..=list.format.strikes)
                .map(|i| strike_text(main.and_then(|strikes| strikes.get(&i)))),
        );
        cells.push(
            list.main_total(entrant.id)
                .map(|total| total.to_string())
                .unwrap_or_default(),
        );
        cells.extend(rerounds.iter().map(|round| {
            let strike = protocols
                .get(&(entrant.id, round.round_no))
                .and_then(|strikes| strikes.get(&1));
            strike_text(strike)
        }));
        if rerounds.is_empty() {
            cells.push(String::new());
        }
        let rank = board.get(&entrant.id).and_then(|row| row.rank);
        cells.push(rank.map(|place| place.to_string()).unwrap_or_else(|| {
            if entrant.withdrawn {
                "Снят".into()
            } else {
                String::new()
            }
        }));
        let mut x = PAD;
        for (value, (_, width)) in cells.iter().zip(&columns) {
            canvas.text(value, x + 9, y + 26, width - 17, 18., INK);
            x += width;
            canvas.rect(x - 1, y, 1, ROW, LINE);
        }
    }
    Ok(canvas)
}

fn card(
    canvas: &mut Canvas<'_>,
    bracket: &Bracket,
    names: &BTreeMap<DivisionEntryId, (&str, &str)>,
    key: BoutKey,
    x: usize,
    y: usize,
) {
    let (red, blue) = bracket.bout_entrants(key).unwrap_or((None, None));
    let bout = bracket.bouts.get(&key);
    let winner = bout.and_then(|bout| bout.winner);
    let status = if bracket.bout_position(key).is_err() {
        "Без боя".to_owned()
    } else {
        bout.filter(|bout| bout.number > 0).map_or_else(
            || "Номер не назначен".to_owned(),
            |bout| format!("Бой № {}", bout.number),
        )
    };
    canvas.rect(x, y, CARD_W, CARD_H, WHITE);
    canvas.rect(x, y, CARD_W, 24, [224, 231, 243]);
    canvas.text(&status, x + 11, y + 18, CARD_W - 22, 14., MUTED);
    for (index, (id, side, mark, color)) in
        [(red, Side::Red, "К", RED), (blue, Side::Blue, "С", BLUE)]
            .into_iter()
            .enumerate()
    {
        let row_top = y + 25 + 26 * index;
        let won = winner == Some(side);
        if won {
            canvas.rect(x + 1, row_top, CARD_W - 2, 26, WIN);
        }
        canvas.text(mark, x + 11, row_top + 18, 19, 16., color);
        let who = id.and_then(|id| names.get(&id)).map_or_else(
            || "—".to_owned(),
            |(name, club)| {
                if club.is_empty() {
                    (*name).to_owned()
                } else {
                    format!("{name} · {club}")
                }
            },
        );
        canvas.text(
            &who,
            x + 34,
            row_top + 18,
            CARD_W - if won { 105 } else { 43 },
            16.,
            INK,
        );
        if won {
            canvas.text(
                "Победа",
                x + CARD_W - 65,
                row_top + 18,
                58,
                14.,
                [31, 110, 65],
            );
        }
    }
    canvas.rect(x, y + CARD_H - 1, CARD_W, 1, LINE);
}

struct Canvas<'a> {
    font: &'a Font,
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl<'a> Canvas<'a> {
    fn new(font: &'a Font, width: usize, height: usize) -> Result<Self, String> {
        let bytes = width
            .checked_mul(height)
            .and_then(|size| size.checked_mul(3))
            .filter(|&size| size <= 128 * 1024 * 1024)
            .ok_or("Сетка слишком большая для одного PNG.")?;
        let mut image = Self {
            font,
            width,
            height,
            pixels: vec![0; bytes],
        };
        image.rect(0, 0, width, height, PAGE);
        Ok(image)
    }

    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, color: Color) {
        if x >= self.width {
            return;
        }
        let end = (x + w).min(self.width);
        for row in y..(y + h).min(self.height) {
            for pixel in self.pixels[(row * self.width + x) * 3..(row * self.width + end) * 3]
                .as_chunks_mut::<3>()
                .0
            {
                pixel.copy_from_slice(&color);
            }
        }
    }

    fn text(&mut self, text: &str, x: usize, baseline: usize, width: usize, px: f32, color: Color) {
        let measure = |px| {
            text.chars()
                .map(|ch| self.font.metrics(ch, px).advance_width)
                .sum::<f32>()
        };
        let measured = measure(px);
        let px = if measured > width as f32 {
            (px * width as f32 / measured).max(12.)
        } else {
            px
        };
        let mut cursor = x as f32;
        let clip = (x + width).min(self.width) as i32;
        for ch in text.chars() {
            let (metrics, glyph) = self.font.rasterize(ch, px);
            let left = cursor.round() as i32 + metrics.xmin;
            let top = baseline as i32 - metrics.height as i32 - metrics.ymin;
            if left >= clip {
                break;
            }
            for (idx, coverage) in glyph.into_iter().enumerate() {
                let gx = left + (idx % metrics.width) as i32;
                let gy = top + (idx / metrics.width) as i32;
                if coverage == 0 || gx < 0 || gx >= clip || gy < 0 || gy >= self.height as i32 {
                    continue;
                }
                let offset = 3 * (gy as usize * self.width + gx as usize);
                let alpha = u16::from(coverage);
                for (dst, src) in self.pixels[offset..offset + 3].iter_mut().zip(color) {
                    *dst = ((u16::from(src) * alpha + u16::from(*dst) * (255 - alpha)) / 255) as u8;
                }
            }
            cursor += metrics.advance_width;
        }
    }

    fn write(&self, output: impl io::Write) -> Result<(), String> {
        let mut encoder = png::Encoder::new(
            BufWriter::new(output),
            self.width as u32,
            self.height as u32,
        );
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(error)?;
        writer.write_image_data(&self.pixels).map_err(error)?;
        writer.finish().map_err(error)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use champ_store::ReportOfficials;

    #[test]
    fn finished_bracket_lists_both_bronze_medalists() {
        use champ_core::{draw, DrawEntrant, DrawMode, WinMethod};

        let names = BTreeMap::from([
            (DivisionEntryId(1), ("Иван Тестов", "")),
            (DivisionEntryId(2), ("Пётр Примеров", "")),
            (DivisionEntryId(3), ("Олег Макетов", "")),
            (DivisionEntryId(4), ("Андрей Образцов", "")),
        ]);
        let entrants: Vec<_> = names
            .keys()
            .map(|&id| DrawEntrant {
                id,
                key: None,
                seed: None,
            })
            .collect();
        let (mut bracket, _, _) = draw(&entrants, DrawMode::Spread, 3).unwrap();
        let mut bronze = Vec::new();
        for key in bracket.pending_bouts() {
            let (_, loser) = bracket.bout_entrants(key).unwrap();
            bronze.push(loser.unwrap());
            bracket
                .decide(key, Side::Red, WinMethod::ManualEntry)
                .unwrap();
        }
        assert!(
            prize_names(&PublicSheet::Bracket(&bracket), bracket.state(), &names)
                .iter()
                .all(Vec::is_empty)
        );
        let final_bout = bracket.pending_bouts()[0];
        let (gold, silver) = bracket.bout_entrants(final_bout).unwrap();
        bracket
            .decide(final_bout, Side::Red, WinMethod::ManualEntry)
            .unwrap();
        bronze.sort_unstable();
        assert_eq!(
            prize_names(&PublicSheet::Bracket(&bracket), bracket.state(), &names),
            [
                vec![names[&gold.unwrap()].0],
                vec![names[&silver.unwrap()].0],
                bronze.iter().map(|id| names[id].0).collect(),
            ]
        );
    }

    #[test]
    fn power_scorecard_is_shared_with_vk_and_updates_after_tiebreak() {
        use champ_core::ReroundBasis;

        let dir = tempfile::TempDir::new().unwrap();
        let source = dir.path().join("power.champ");
        crate::lan::tests::prepare_power_trial(&source);
        let print_folder = dir.path().join("print");
        fs::create_dir(&print_folder).unwrap();
        assert_eq!(export(&source, &print_folder).unwrap(), 1);
        let printable = fs::read_dir(&print_folder)
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert!(printable
            .file_name()
            .to_string_lossy()
            .starts_with("Сила удара — "));
        let before = fs::read(printable.path()).unwrap();

        let vk_folder = crate::vk_coach_export::export(&source, dir.path()).unwrap();
        let index: serde_json::Value =
            serde_json::from_slice(&fs::read(vk_folder.join("index.json")).unwrap()).unwrap();
        let categories = index["categories"].as_array().unwrap();
        let [category] = categories.as_slice() else {
            panic!("expected one power category");
        };
        let mut store = Store::open(&source).unwrap();
        let division = store.list_divisions_on_mat(2).unwrap()[0];
        let stable_name = format!("{}.png", division.0);
        assert_eq!(category["bracketFile"], stable_name);
        assert_eq!(fs::read(vk_folder.join(&stable_name)).unwrap(), before);

        let results_folder = dir.path().join("results");
        fs::create_dir(&results_folder).unwrap();
        assert!(export_results(&source, &results_folder, Some(division)).is_err());
        store
            .save_report_officials(&ReportOfficials {
                chief_judge: "Судейкин Сергей Александрович".into(),
                chief_secretary: "Секретарёв Андрей Валерьевич".into(),
            })
            .unwrap();

        let (_, _, list) = store.load_division(division).unwrap();
        let list = list.unwrap();
        let left = list.entrants[0].id;
        let right = list.entrants[1].id;
        for entrant in [left, right] {
            store
                .set_strike(division, entrant, 1, 1, StrikeResult::Points(10), None)
                .unwrap();
        }
        store
            .open_scored_reround(division, 1, ReroundBasis::DrawnStrike(1), None, None)
            .unwrap();
        for (entrant, points) in [(left, 12), (right, 9)] {
            store
                .set_strike(division, entrant, 2, 1, StrikeResult::Points(points), None)
                .unwrap();
        }
        let (_, _, list) = store.load_division(division).unwrap();
        let scored = PublicSheet::Power(list.as_ref().unwrap());
        let names = BTreeMap::from([(left, ("Иван Тестов", "")), (right, ("Пётр Примеров", ""))]);
        assert!(prize_names(&scored, DivisionState::Running, &names)
            .iter()
            .all(Vec::is_empty));
        assert_eq!(
            prize_names(&scored, DivisionState::Finished, &names),
            [vec!["Иван Тестов"], vec!["Пётр Примеров"], vec![]]
        );
        assert_eq!(
            export_results(&source, &results_folder, Some(division)).unwrap(),
            0
        );
        store.set_scored_closed(division, true, None).unwrap();
        assert_eq!(
            export_results(&source, &results_folder, Some(DivisionId(99_999))).unwrap(),
            0
        );
        assert_eq!(
            export_results(&source, &results_folder, Some(division)).unwrap(),
            1
        );
        let after_folder = dir.path().join("after");
        fs::create_dir(&after_folder).unwrap();
        let after_bundle = crate::vk_coach_export::export(&source, &after_folder).unwrap();
        let after = fs::read(after_bundle.join(stable_name)).unwrap();
        let decode = |bytes: &[u8]| {
            let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            let image = reader.next_frame(&mut pixels).unwrap();
            (image.width as usize, image.height as usize, pixels)
        };
        let (width, height, before) = decode(&before);
        let (after_width, after_height, after) = decode(&after);
        assert_eq!(after_width, width);
        assert_eq!(
            after_height,
            height + PODIUM_HEADING_HEIGHT + 3 * PODIUM_ROW_HEIGHT
        );
        let vertical_span = (TOP + 39 + 2)..(TOP + 39 + 36);
        for (column_start, column_width) in [(640, 94), (734, 105), (839, 119), (958, 82)] {
            let ranges = vertical_span.clone().map(|y| {
                let start = (y * width + PAD + column_start + 1) * 3;
                start..(start + (column_width - 2) * 3)
            });
            assert!(ranges.clone().all(|span| before[span]
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| *p == WHITE)));
            assert!(ranges.into_iter().any(|span| after[span]
                .as_chunks::<3>()
                .0
                .iter()
                .any(|p| *p != WHITE)));
        }
    }

    #[test]
    fn long_official_names_wrap_without_losing_characters() {
        let font = system_font().unwrap();
        let name = "Оченьдлиннаяфамилияизнеобычнобольшогочислабуквиможетбытьбольшеоднойстрокинаподписи НесокращённоеИмя ДлинноеОтчество";
        let width = (850 - 3 * PAD) / 2;
        let lines = wrap_signature_name(&font, name, width);
        assert!(lines.len() > 1);
        assert_eq!(lines.concat().replace(' ', ""), name.replace(' ', ""));
        assert!(lines.iter().all(|line| line
            .chars()
            .map(|ch| font.metrics(ch, SIGNATURE_NAME_SIZE).advance_width)
            .sum::<f32>()
            <= (width - 4) as f32));
    }

    #[test]
    fn exports_a_decodable_png_and_refuses_to_replace_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let source = dir.path().join("sample.champ");
        let output = dir.path().join("images");
        fs::create_dir(&output).unwrap();
        let mut input: crate::secretary::SecretaryInput = serde_json::from_value(serde_json::json!({
            "name": "Проверка сеток",
            "signups": "Иван Тестов\tСевер\t2015\tМ\t30\nПётр Примеров\tЮг\t2015\tМ\t31\nОлег Макетов\tВосток\t2015\tМ\t32\nАндрей Образцов\tСевер\t2015\tМ\t40\nАлексей Проверочный\tЮг\t2015\tМ\t41",
            "date": {"year": 2026, "month": 11, "day": 22},
            "categoryRules": "Юноши\tindividual\tM\t0\t\t\t\tСпарринг\t33"
        })).unwrap();
        let preview = crate::secretary::preview(input.clone()).unwrap();
        assert_eq!(preview.divisions.len(), 2);
        input
            .category_codes
            .insert(preview.divisions[0].id.clone(), "10130".into());
        input
            .category_codes
            .insert(preview.divisions[1].id.clone(), "10131".into());
        crate::secretary::prepare(&source, input).unwrap();
        let officials = ReportOfficials {
            chief_judge: "Судейкин Сергей Александрович".into(),
            chief_secretary: "Секретарёв Андрей Валерьевич".into(),
        };
        Store::open(&source)
            .unwrap()
            .save_report_officials(&officials)
            .unwrap();

        assert_eq!(export(&source, &output).unwrap(), 2);
        let files: Vec<_> = fs::read_dir(&output)
            .unwrap()
            .map(|file| file.unwrap().path())
            .collect();
        assert_eq!(files.len(), 2);
        let file_of = |code: &str| {
            files
                .iter()
                .find(|path| {
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(code)
                })
                .unwrap()
        };
        let path = file_of("10130");
        assert!(file_of("10131").is_file());
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("10130 · Спарринг — "));
        let bytes = fs::read(path).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let image = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(image.color_type, png::ColorType::Rgb);
        assert!(image.width >= 850 && image.height >= 325);
        assert!(pixels[..image.buffer_size()]
            .as_chunks::<3>()
            .0
            .contains(&WHITE));
        let width = image.width as usize;
        let font = system_font().unwrap();
        let mut expected = Canvas::new(&font, width, HEADER_HEIGHT).unwrap();
        expected.rect(0, 0, width, HEADER_HEIGHT, INK);
        expected.text(
            "СПАРРИНГ · ДОЯНГ 1",
            PAD,
            66,
            width - PAD * 2,
            24.,
            HEADER_ACCENT,
        );
        let discipline_line = 40 * width * 3..76 * width * 3;
        assert_eq!(
            &pixels[discipline_line.clone()],
            &expected.pixels[discipline_line],
            "the discipline and doyang must be rendered as their own header line",
        );
        let signature_width = (width - 3 * PAD) / 2;
        let signature_top = (image.height as usize - PAD - SIGNATURE_HEIGHT) * width * 3;
        let mut expected = Canvas::new(&font, width, SIGNATURE_HEIGHT).unwrap();
        for (index, name) in [officials.chief_judge, officials.chief_secretary]
            .iter()
            .enumerate()
        {
            expected.text(
                name,
                PAD + index * (signature_width + PAD),
                52,
                signature_width,
                SIGNATURE_NAME_SIZE,
                INK,
            );
        }
        let names_range = 31 * width * 3..61 * width * 3;
        assert_eq!(
            &pixels[signature_top + names_range.start..signature_top + names_range.end],
            &expected.pixels[names_range],
        );
        let line_start = ((image.height as usize - PAD - SIGNATURE_HEIGHT + 72) * width + PAD) * 3;
        let signature_line = &pixels[line_start..line_start + (signature_width * 2 + PAD) * 3];
        assert!(signature_line[..signature_width * 3]
            .as_chunks::<3>()
            .0
            .iter()
            .all(|pixel| *pixel == INK));
        assert!(
            signature_line[signature_width * 3..(signature_width + PAD) * 3]
                .as_chunks::<3>()
                .0
                .iter()
                .all(|pixel| *pixel == PAGE)
        );
        assert!(signature_line[(signature_width + PAD) * 3..]
            .as_chunks::<3>()
            .0
            .iter()
            .all(|pixel| *pixel == INK));
        assert!(export(&source, &output).is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);

        let vk_folder = crate::vk_coach_export::export(&source, dir.path()).unwrap();
        let index: serde_json::Value =
            serde_json::from_slice(&fs::read(vk_folder.join("index.json")).unwrap()).unwrap();
        let categories = index["categories"].as_array().unwrap();
        assert_eq!(categories.len(), 2);
        for category in categories {
            let vk_path = vk_folder.join(category["bracketFile"].as_str().unwrap());
            assert_eq!(
                fs::read(vk_path).unwrap(),
                fs::read(file_of(category["code"].as_str().unwrap())).unwrap(),
            );
        }
        let athletes = index["athletes"].as_array().unwrap();
        assert_eq!(athletes.len(), 5);
        assert!(athletes.iter().all(|athlete| {
            athlete["categoryIds"].as_array().unwrap().len() == 1
                && athlete.get("birthDate").is_none()
                && athlete.get("phone").is_none()
        }));
        assert!(crate::vk_coach_export::export(&source, dir.path()).is_err());
    }
}
