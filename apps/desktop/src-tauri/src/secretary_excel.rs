//! Excel forms used by the secretary. Imports validate input cells independently of formulas.

#[path = "secretary_csv.rs"]
mod legacy_csv;
use legacy_csv::{legacy_csv_preview, LEGACY_TEAM_FIELDS};

use std::collections::BTreeMap;
use std::path::Path;

use calamine::{open_workbook, Data, DataRef, DataType, Reader, Xlsx};
use champ_core::{
    parse_ldj_date, parse_tech_qual, Date, Discipline, LdjFile, LdjFileId, LdjRow, SparringVariant,
};
use rust_xlsxwriter::{Format, Workbook, Worksheet, XlsxError};
use serde::{Deserialize, Serialize};

const ERROR: &str = "secretary.errors.workbook";
const HEADERS: &str = "secretary.errors.workbookHeaders";
const REGION: &str = "secretary.errors.workbookRegion";
const MAX_ROWS: usize = 5_000;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const TEAM_SIGNUP: &str = "Заявка ChampTKD — команда";
pub(super) const STRIKE_POWER: &str = "Сила удара";
pub(super) const BOARD_BREAKING: &str = "Разбивание досок";
const TEAM_HEADERS: [&str; 11] = [
    "ФИО",
    "Пол",
    "Дата рождения",
    "Гуп/дан",
    "Туль",
    "Масоги",
    STRIKE_POWER,
    "Спецтехника",
    "Весовая категория",
    "Клуб",
    "Тренер",
];

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkbookKind {
    Signup,
    Ldj,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "lowercase")]
pub enum WorkbookImport {
    Signup(Vec<SignupRow>),
    Ldj(LdjFile),
    Mandate(Vec<MandateRow>),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MandateRow {
    pub id: i64,
    pub name: String,
    pub club: String,
    pub weight_grams: Option<u32>,
    pub admitted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignupRow {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_file: String,
    #[serde(default)]
    pub programmes_specified: bool,
    #[serde(default)]
    pub legacy_team_flags: Vec<String>,
    #[serde(default)]
    pub tul_qual: String,
    pub row_no: u32,
    pub full_name: String,
    pub birth_date: String,
    pub sex: String,
    pub sport_qual: String,
    pub tech_qual: String,
    pub weight: String,
    #[serde(default)]
    pub weight_category: String,
    pub disciplines: String,
    pub city: String,
    pub region: String,
    pub district: String,
    pub department: String,
    #[serde(default)]
    pub federation: String,
    pub club: String,
    pub coach: String,
    pub medical: String,
}

const SIGNUP: [&str; 15] = [
    "№ п/п",
    "ФИО",
    "Дата рождения",
    "Пол",
    "Разряд или звание",
    "Техническая квалификация",
    "Вес, кг",
    "Дисциплины",
    "Город",
    "Регион",
    "Федеральный округ",
    "СамФСО",
    "ДЮСШ, клуб",
    "ФИО тренера",
    "Виза врача",
];
const LDJ: [&str; 10] = [
    "Паспорт спортсмена или дан-карта",
    "ФИО",
    "Пол",
    "Дата рождения",
    "Спортивная квалификация",
    "Техническая квалификация",
    "Вес, кг",
    "СамФСО",
    "ДЮСШ, клуб",
    "ФИО тренера",
];
const PROGRAMMES: [(&str, Discipline); 9] = [
    ("Спарринг", Discipline::Sparring(SparringVariant::Standard)),
    ("Фул-лайт", Discipline::Sparring(SparringVariant::FullLight)),
    ("Лайт-лоу", Discipline::Sparring(SparringVariant::LightLow)),
    ("Туль", Discipline::Tul),
    ("Традиционный спарринг", Discipline::Traditional),
    (BOARD_BREAKING, Discipline::Breaking),
    ("Силомер", Discipline::PowerMeter),
    ("Детский силовой тест", Discipline::ChildPower),
    ("Спецтехника", Discipline::SpecialTechnique),
];

pub fn discipline_named(name: &str) -> Option<Discipline> {
    let name = normalize(name);
    if name == normalize(STRIKE_POWER) || name == "сила" {
        return Some(Discipline::PowerMeter);
    }
    if matches!(name.as_str(), "масоги" | "мацоги") {
        return Some(Discipline::Sparring(SparringVariant::Standard));
    }
    if matches!(name.as_str(), "спец техн" | "спец. техн" | "спец. техн.") {
        return Some(Discipline::SpecialTechnique);
    }
    PROGRAMMES
        .iter()
        .find_map(|(label, discipline)| (normalize(label) == name).then_some(*discipline))
}

type SheetRow = BTreeMap<u32, String>;

fn cell(row: &SheetRow, column: u32) -> &str {
    row.get(&column).map_or("", String::as_str)
}

fn normalize(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

fn matches_header(value: &str, label: &str) -> bool {
    let value = normalize(value);
    let trimmed = value.trim_end_matches(':').trim();
    let label = normalize(label);
    value == label
        || trimmed == label
        || match label.as_str() {
            "фио" => matches!(
                trimmed,
                "ф.и.о." | "фамилия имя отчество" | "фио спортсмена" | "имя"
            ),
            "дата рождения" => matches!(trimmed, "дата рожд" | "дата рожд."),
            "паспорт спортсмена или дан-карта" => matches!(
                trimmed,
                "паспорт спортсмена"
                    | "дан-карта"
                    | "номер паспорта спортсмена"
                    | "№ паспорта"
                    | "номер паспорта"
                    | "паспорт"
            ),
            "разряд или звание" | "спортивная квалификация" => {
                matches!(
                    trimmed,
                    "разряд"
                        | "разряд, звание"
                        | "спортивная квалификация"
                        | "спорт квал"
                        | "спорт. квал"
                        | "спорт. квал."
                )
            }
            "техническая квалификация" => {
                matches!(
                    trimmed,
                    "гуп/дан"
                        | "гуп или дан"
                        | "техн квал"
                        | "техн. квал"
                        | "техн. квал."
                        | "тех квал"
                        | "тех. квал."
                )
            }
            "вес, кг" => matches!(trimmed, "вес" | "вес (кг)"),
            "весовая категория" => {
                matches!(trimmed, "весовая кат" | "весовая кат.")
            }
            "самфсо" => matches!(
                trimmed,
                "самфсо или командирующая организация" | "ведомство"
            ),
            "дюсш, клуб" => matches!(trimmed, "дюсш" | "клуб"),
            "фио тренера" => matches!(trimmed, "тренер" | "ф.и.о. тренера"),
            "дисциплины" => trimmed == "спортивные дисциплины",
            "регион" => matches!(
                trimmed,
                "регион заявителя" | "список участников соревнований от региона"
            ),
            _ => false,
        }
}

fn column(row: &SheetRow, label: &str) -> Option<u32> {
    row.iter()
        .find_map(|(col, value)| matches_header(value, label).then_some(*col))
}

fn preamble_value(rows: &BTreeMap<u32, SheetRow>, header_no: u32, label: &str) -> String {
    rows.range(..header_no)
        .find_map(|(_, row)| {
            let key = column(row, label)?;
            row.range((key + 1)..)
                .map(|(_, value)| value.trim())
                .find(|v| !v.is_empty() && !(v.starts_with('<') && v.ends_with('>')))
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

pub(crate) fn district_for_region(region: &str) -> &'static str {
    let low = normalize(region);
    if low.is_empty() {
        return "";
    }
    if [
        "мордовия",
        "пензен",
        "татарстан",
        "башкортостан",
        "марий эл",
        "удмурт",
        "чуваш",
        "пермск",
        "кировск",
        "нижегород",
        "оренбург",
        "самарск",
        "саратов",
        "ульянов",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        return "Приволжский федеральный округ";
    }
    if [
        "москва",
        "московск",
        "белгород",
        "брянск",
        "владимир",
        "воронеж",
        "ивановск",
        "калужск",
        "костром",
        "курск",
        "липецк",
        "орловск",
        "рязанск",
        "смоленск",
        "тамбовск",
        "тверск",
        "тульск",
        "ярослав",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        return "Центральный федеральный округ";
    }
    if [
        "санкт-петербург",
        "ленинград",
        "карел",
        "коми",
        "архангельск",
        "вологод",
        "калининград",
        "мурманск",
        "новгородск",
        "псковск",
        "ненецк",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        return "Северо-Западный федеральный округ";
    }
    if [
        "адыгея",
        "калмык",
        "крым",
        "краснодар",
        "астрахан",
        "волгоград",
        "ростовск",
        "севастопол",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        return "Южный федеральный округ";
    }
    if [
        "дагестан",
        "ингушет",
        "кабардин",
        "карачаев",
        "осети",
        "чечен",
        "ставропол",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        return "Северо-Кавказский федеральный округ";
    }
    if [
        "курганск",
        "свердлов",
        "тюменск",
        "челябинск",
        "ханты-мансий",
        "ямало-ненец",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        return "Уральский федеральный округ";
    }
    if [
        "алтай",
        "тыва",
        "хакас",
        "красноярск",
        "иркутск",
        "кемеров",
        "новосибирск",
        "омск",
        "томск",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        return "Сибирский федеральный округ";
    }
    if [
        "бурятия",
        "саха",
        "якутия",
        "забайкал",
        "камчат",
        "приморск",
        "хабаровск",
        "амурск",
        "магадан",
        "сахалин",
        "еврейск",
        "чукот",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        return "Дальневосточный федеральный округ";
    }
    ""
}

fn read_sheet(path: &Path) -> Result<BTreeMap<u32, SheetRow>, String> {
    Ok(preview(path)?.sheets.into_iter().next().ok_or(ERROR)?.rows)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkbookPreview {
    pub source_name: String,
    pub sheets: Vec<WorkbookSheet>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkbookSheet {
    pub name: String,
    pub rows: BTreeMap<u32, SheetRow>,
}

pub fn preview(path: &Path) -> Result<WorkbookPreview, String> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
    {
        return legacy_csv_preview(path);
    }
    if std::fs::metadata(path).map_err(|_| ERROR)?.len() > MAX_BYTES {
        return Err("secretary.errors.tooLong".into());
    }
    let mut workbook: Xlsx<_> = open_workbook(path).map_err(|_| ERROR)?;
    let names = workbook.sheet_names();
    if names.is_empty() || names.len() > 32 {
        return Err("secretary.errors.tooLong".into());
    }
    let mut sheets = Vec::new();
    let mut total_bytes = 0usize;
    let mut visited_cells = 0usize;
    const MAX_VISITED_CELLS: usize = 500_000;
    for name in names {
        let mut reader = workbook.worksheet_cells_reader(&name).map_err(|_| ERROR)?;
        let mut rows = BTreeMap::<u32, SheetRow>::new();
        let mut team_sheet = false;
        while let Some(item) = reader.next_cell().map_err(|_| ERROR)? {
            visited_cells += 1;
            if visited_cells > MAX_VISITED_CELLS {
                return Err("secretary.errors.tooLong".into());
            }
            let (row, col) = item.get_position();
            if item.get_value().is_empty() {
                continue;
            }
            let value = match item.get_value() {
                DataRef::DateTime(date) if team_sheet => {
                    let raw = date.as_f64();
                    if raw.fract() == 0.0 && (0.0..2_958_466.0).contains(&raw) {
                        let (year, month, day, _, _, _, _) = date.to_ymd_hms_milli();
                        format!("{day:02}.{month:02}.{year:04}")
                    } else {
                        raw.to_string()
                    }
                }
                DataRef::DateTime(date) => {
                    let raw = date.as_f64();
                    if !(0.0..2_958_466.0).contains(&raw) {
                        return Err(ERROR.into());
                    }
                    let iso = date.as_datetime().ok_or(ERROR)?.date().to_string();
                    iso_date_as_text(&iso)
                }
                DataRef::DateTimeIso(value) => {
                    iso_date_as_text(value.split('T').next().unwrap_or(value))
                }
                value => Data::from(value.clone()).to_string(),
            };
            let value = value.trim();
            if (row, col) == (0, 0) {
                team_sheet = value == TEAM_SIGNUP;
            }
            if value.is_empty() {
                continue;
            }
            total_bytes += value.len();
            if total_bytes > MAX_BYTES as usize
                || col >= 128
                || row > 10_000
                || value.len() > 4096
                || (rows.len() >= MAX_ROWS + 40 && !rows.contains_key(&row))
            {
                return Err("secretary.errors.tooLong".into());
            }
            rows.entry(row).or_default().insert(col, value.to_owned());
        }
        sheets.push(WorkbookSheet { name, rows });
    }
    Ok(WorkbookPreview {
        source_name: path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Заявки.xlsx")
            .into(),
        sheets,
    })
}

fn iso_date_as_text(value: &str) -> String {
    let parts: Vec<_> = value.split('-').collect();
    match parts.as_slice() {
        [year, month, day] => format!("{day}.{month}.{year}"),
        _ => value.to_owned(),
    }
}

fn today() -> Date {
    use chrono::Datelike;

    let today = chrono::Local::now().date_naive();
    Date {
        year: today.year(),
        month: today.month() as u8,
        day: today.day() as u8,
    }
}

fn is_team_signup(rows: &BTreeMap<u32, SheetRow>) -> bool {
    rows.get(&0).is_some_and(|row| cell(row, 0) == TEAM_SIGNUP)
}

pub(super) fn valid_weight_category(text: &str) -> bool {
    let normalized = text.to_lowercase();
    let mut words = normalized.split(' ');
    let (Some("до" | "свыше"), Some(kilos), Some("кг"), None) =
        (words.next(), words.next(), words.next(), words.next())
    else {
        return false;
    };
    !kilos.starts_with('0')
        && kilos.bytes().all(|b| b.is_ascii_digit())
        && kilos.parse::<u16>().is_ok_and(|n| (1..=300).contains(&n))
}

fn import_team_signup(
    rows: &BTreeMap<u32, SheetRow>,
    today: Date,
) -> Result<WorkbookImport, String> {
    let metadata = rows.get(&2).ok_or(REGION)?;
    if cell(metadata, 0) != "Регион" {
        return Err(REGION.into());
    }
    let region = cell(metadata, 1);
    let saransk = cell(metadata, 3) == crate::saransk_signup::PROFILE;
    let header = rows.get(&5).ok_or(HEADERS)?;
    let mut columns = TEAM_HEADERS.map(|label| column(header, label));
    let breaking = column(header, BOARD_BREAKING);
    let legacy_power = columns[6].is_none() && breaking.is_none();
    if legacy_power {
        columns[6] = column(header, "Сила");
    }
    if columns.iter().any(Option::is_none) || (!legacy_power && breaking.is_none()) {
        return Err(HEADERS.into());
    }
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    for (&row_no, row) in rows.range(6..) {
        let get = |index: usize| columns[index].map_or("", |col| cell(row, col));
        let board_flag = breaking.map_or("", |col| cell(row, col));
        if (0..TEAM_HEADERS.len()).all(|i| get(i).is_empty()) && board_flag.is_empty() {
            continue;
        }
        let mut issues = Vec::new();
        if get(0).is_empty() {
            issues.push("укажите ФИО".to_owned());
        }
        if !matches!(get(1).to_lowercase().as_str(), "м" | "ж") {
            issues.push("выберите пол М или Ж".to_owned());
        }
        let birth = parse_ldj_date(get(2)).filter(|date| date.year >= 1900 && *date <= today);
        if birth.is_none() {
            issues.push("проверьте дату рождения (ДД.ММ.ГГГГ)".to_owned());
        }
        let rank = get(3).to_lowercase();
        let valid_rank = parse_tech_qual(&rank).is_some_and(|value| {
            let canonical = match value.kind() {
                champ_core::QualKind::Gup(n) => format!("{n} гуп"),
                champ_core::QualKind::Dan(n) => format!("{n} дан"),
            };
            rank == canonical
        });
        if !valid_rank {
            issues.push("выберите гуп или дан из списка".to_owned());
        }
        let mut disciplines = Vec::new();
        let power_discipline = if legacy_power && !saransk {
            BOARD_BREAKING
        } else {
            "Силомер"
        };
        for (flag, column_label, discipline) in [
            (get(4), TEAM_HEADERS[4], "Туль"),
            (get(5), TEAM_HEADERS[5], "Спарринг"),
            (
                get(6),
                if legacy_power {
                    "Сила"
                } else {
                    TEAM_HEADERS[6]
                },
                power_discipline,
            ),
            (get(7), TEAM_HEADERS[7], "Спецтехника"),
            (board_flag, BOARD_BREAKING, BOARD_BREAKING),
        ] {
            match flag.to_lowercase().as_str() {
                "да" => disciplines.push(discipline),
                "" => {}
                _ => issues.push(format!(
                    "в колонке «{column_label}» выберите «Да» или очистите ячейку",
                )),
            }
        }
        if disciplines.is_empty() {
            issues.push("выберите хотя бы одну дисциплину".to_owned());
        }
        let category = get(8);
        if category.is_empty() {
            if disciplines.contains(&"Спарринг") {
                issues.push("укажите весовую категорию для масоги".to_owned());
            }
        } else if !valid_weight_category(category) {
            issues.push(
                "укажите весовую категорию в формате «до 45 кг» или «свыше 45 кг»".to_owned(),
            );
        } else if saransk && disciplines.contains(&"Спарринг") && valid_rank {
            let sex = get(1).to_lowercase();
            if matches!(sex.as_str(), "м" | "ж")
                && birth
                    .zip(parse_tech_qual(&rank))
                    .is_some_and(|(birth, rank)| {
                        !crate::saransk_signup::allowed(birth, &sex, rank.kind(), category)
                    })
            {
                issues.push(crate::saransk_signup::MISMATCH.to_owned());
            }
        }
        if get(9).is_empty() {
            issues.push("укажите клуб".to_owned());
        }
        if get(10).is_empty() {
            issues.push("укажите тренера".to_owned());
        }
        if !issues.is_empty() {
            errors.push(format!("Строка {} — {}", row_no + 1, issues.join("; ")));
            continue;
        }
        entries.push(SignupRow {
            programmes_specified: true,
            row_no: row_no + 1,
            full_name: get(0).into(),
            sex: get(1).into(),
            birth_date: get(2).into(),
            tech_qual: get(3).into(),
            disciplines: disciplines.join(", "),
            weight_category: category.into(),
            region: region.into(),
            district: district_for_region(region).into(),
            club: get(9).into(),
            coach: get(10).into(),
            ..SignupRow::default()
        });
    }
    if region.is_empty() && (!entries.is_empty() || !errors.is_empty()) {
        errors.insert(0, "Строка 3 — укажите регион".to_owned());
    }
    if errors.is_empty() {
        Ok(WorkbookImport::Signup(entries))
    } else {
        Err(format!("secretary.errors.teamSignup:{}", errors.join("\n")))
    }
}

pub fn import(path: &Path, kind: WorkbookKind, file_id: i64) -> Result<WorkbookImport, String> {
    let rows = read_sheet(path)?;
    import_rows(rows, path, kind, file_id)
}

pub fn import_mapped(
    preview: WorkbookPreview,
    sheet: usize,
    header_row: u32,
    mapping: BTreeMap<String, u32>,
    region: String,
    kind: WorkbookKind,
    file_id: i64,
) -> Result<WorkbookImport, String> {
    let selected = preview.sheets.into_iter().nth(sheet).ok_or(HEADERS)?;
    if selected.rows.len() > MAX_ROWS + 40
        || header_row > 10_000
        || region.len() > 500
        || preview.source_name.len() > 500
    {
        return Err("secretary.errors.tooLong".into());
    }
    let mut bytes = 0usize;
    for (&row_no, row) in &selected.rows {
        for (&col, value) in row {
            bytes += value.len();
            if row_no > 10_000 || col >= 128 || value.len() > 4096 || bytes > MAX_BYTES as usize {
                return Err("secretary.errors.tooLong".into());
            }
        }
    }
    if matches!(kind, WorkbookKind::Signup) && is_team_signup(&selected.rows) {
        return import_team_signup(&selected.rows, today());
    }
    if mapping.is_empty() || mapping.len() > 30 || !selected.rows.contains_key(&header_row) {
        return Err(HEADERS.into());
    }
    let mut columns = std::collections::BTreeSet::new();
    let mut header = BTreeMap::new();
    for (label, column) in mapping {
        if column >= 128
            || !columns.insert(column)
            || !(LEGACY_TEAM_FIELDS.contains(&label.as_str())
                || label == "Квалификация туля"
                || label == "Весовая категория"
                || label == "Федерация"
                || SIGNUP.contains(&label.as_str())
                || LDJ.contains(&label.as_str())
                || discipline_named(&label).is_some())
        {
            return Err(HEADERS.into());
        }
        header.insert(column, label);
    }
    let mut rows: BTreeMap<_, _> = selected
        .rows
        .into_iter()
        .filter(|(index, row)| {
            *index > header_row
                || (*index < header_row
                    && (column(row, "Регион").is_some()
                        || column(row, "Федеральный округ").is_some()))
        })
        .collect();
    rows.insert(header_row, header);
    // Preserve worksheet row numbers. Signup consumes region from each data row;
    // LDJ can instead consume a preamble when there is room above the header.
    if !region.trim().is_empty() {
        if header_row > 0 && matches!(kind, WorkbookKind::Ldj) {
            rows.insert(
                header_row - 1,
                BTreeMap::from([(0, "Регион".into()), (1, region)]),
            );
        } else {
            let col = rows
                .get(&header_row)
                .and_then(|header| column(header, "Регион"))
                .or_else(|| (0..128).find(|column| !columns.contains(column)))
                .ok_or(HEADERS)?;
            rows.get_mut(&header_row)
                .ok_or(HEADERS)?
                .insert(col, "Регион".into());
            for (_, row) in rows.range_mut((header_row + 1)..) {
                if row.get(&col).is_none_or(|v| v.trim().is_empty()) {
                    row.insert(col, region.clone());
                }
            }
        }
    }
    import_rows(rows, Path::new(&preview.source_name), kind, file_id)
}

fn import_rows(
    rows: BTreeMap<u32, SheetRow>,
    path: &Path,
    kind: WorkbookKind,
    file_id: i64,
) -> Result<WorkbookImport, String> {
    if matches!(kind, WorkbookKind::Signup) && is_team_signup(&rows) {
        return import_team_signup(&rows, today());
    }
    let required = match kind {
        WorkbookKind::Signup => &["ФИО", "Дата рождения"][..],
        WorkbookKind::Ldj => &[
            "ФИО",
            "Дата рождения",
            "Пол",
            "Паспорт спортсмена или дан-карта",
            "Техническая квалификация",
        ][..],
    };
    let (&header_no, header) = rows
        .iter()
        .take(40)
        .find(|(_, row)| required.iter().all(|label| column(row, label).is_some()))
        .ok_or(HEADERS)?;
    let data = rows.range((header_no + 1)..);
    let name_column = column(header, "ФИО").ok_or(HEADERS)?;
    match kind {
        WorkbookKind::Signup => {
            let columns = SIGNUP.map(|label| column(header, label));
            let flag_columns: Vec<_> = header
                .iter()
                .filter_map(|(&col, label)| discipline_named(label).map(|_| (col, label.clone())))
                .collect();
            if columns[7].is_none() && flag_columns.is_empty() {
                return Err(HEADERS.into());
            }
            let preamble_region = preamble_value(&rows, header_no, "Регион");
            let preamble_district = preamble_value(&rows, header_no, "Федеральный округ");
            let mut signups = Vec::new();
            for (&row_no, row) in data {
                let get =
                    |i: usize| -> String { columns[i].map_or("", |col| cell(row, col)).to_owned() };
                let has_flag = flag_columns
                    .iter()
                    .any(|(col, _)| !matches!(cell(row, *col), "" | "-" | "−"));
                // Skip completely blank rows AND template placeholder rows that only contain
                // default qualification dropdown values or prefilled region/city without any
                // athlete identity, anthropometry, club/coach, or discipline mark.
                if cell(row, name_column).is_empty()
                    && !has_flag
                    && [2usize, 3, 6, 7, 12, 13, 14]
                        .into_iter()
                        .all(|i| get(i).is_empty())
                {
                    continue;
                }
                for label in LEGACY_TEAM_FIELDS {
                    if let Some(col) = column(header, label) {
                        if !matches!(cell(row, col), "+" | "" | "-" | "−") {
                            return Err(format!("secretary.errors.workbookFlag:{}", row_no + 1));
                        }
                    }
                }
                let row_region = {
                    let direct = get(9);
                    if direct.is_empty() {
                        preamble_region.clone()
                    } else {
                        direct
                    }
                };
                let row_district = {
                    let direct = get(10);
                    if !direct.is_empty() {
                        direct
                    } else if !preamble_district.is_empty() {
                        preamble_district.clone()
                    } else {
                        district_for_region(&row_region).to_owned()
                    }
                };
                signups.push(SignupRow {
                    source_file: String::new(),
                    programmes_specified: true,
                    legacy_team_flags: LEGACY_TEAM_FIELDS
                        .iter()
                        .filter_map(|label| {
                            column(header, label)
                                .filter(|&col| cell(row, col) == "+")
                                .map(|_| (*label).into())
                        })
                        .collect(),
                    tul_qual: column(header, "Квалификация туля")
                        .map_or("", |col| cell(row, col))
                        .into(),
                    row_no: row_no + 1,
                    full_name: get(1),
                    birth_date: get(2),
                    sex: get(3),
                    sport_qual: get(4),
                    tech_qual: get(5),
                    weight: get(6),
                    weight_category: column(header, "Весовая категория")
                        .map_or("", |col| cell(row, col))
                        .into(),
                    disciplines: {
                        let explicit = if columns[7].is_some() {
                            get(7)
                        } else {
                            String::new()
                        };
                        if !explicit.is_empty() || flag_columns.is_empty() {
                            explicit
                        } else {
                            let mut programmes = Vec::new();
                            for (col, label) in &flag_columns {
                                let raw = cell(row, *col);
                                if raw == "+"
                                    || raw.eq_ignore_ascii_case("да")
                                    || raw.to_lowercase() == "да"
                                {
                                    programmes.push(label.clone());
                                } else if !matches!(raw, "" | "-" | "−") {
                                    return Err(format!(
                                        "secretary.errors.workbookFlag:{}",
                                        row_no + 1
                                    ));
                                }
                            }
                            programmes.join(", ")
                        }
                    },
                    city: get(8),
                    region: row_region,
                    district: row_district,
                    department: get(11),
                    federation: column(header, "Федерация")
                        .map_or("", |col| cell(row, col))
                        .into(),
                    club: get(12),
                    coach: get(13),
                    medical: get(14),
                });
            }
            Ok(WorkbookImport::Signup(signups))
        }
        WorkbookKind::Ldj => {
            let mut fixed = LDJ.map(|label| column(header, label));
            if fixed[6].is_none() {
                fixed[6] = column(header, "Весовая категория");
            }
            let programme_columns: Vec<_> = header
                .iter()
                .filter_map(|(&col, text)| {
                    discipline_named(text).map(|discipline| (col, discipline))
                })
                .collect();
            if programme_columns.is_empty() {
                return Err(HEADERS.into());
            }
            let mut region = rows
                .range(..header_no)
                .find_map(|(_, row)| {
                    let key = column(row, "Регион")?;
                    row.range((key + 1)..)
                        .map(|(_, value)| value.trim())
                        .find(|v| !v.is_empty() && !(v.starts_with('<') && v.ends_with('>')))
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            let region_column = column(header, "Регион");
            let mut entries = Vec::new();
            for (&row_no, row) in data {
                let get =
                    |i: usize| -> String { fixed[i].map_or("", |col| cell(row, col)).to_owned() };
                let has_flag = programme_columns
                    .iter()
                    .any(|&(col, _)| !matches!(cell(row, col), "" | "-" | "−"));
                if (0..LDJ.len()).all(|i| get(i).is_empty()) && !has_flag {
                    continue;
                }
                if let Some(col) = region_column {
                    let place = cell(row, col);
                    if region.is_empty() {
                        region = place.to_owned();
                    } else if !place.is_empty() && normalize(place) != normalize(&region) {
                        return Err(REGION.into());
                    }
                }
                let disciplines = programme_columns
                    .iter()
                    .map(|&(col, discipline)| {
                        let raw = cell(row, col);
                        if raw == "+" || raw.to_lowercase() == "да" {
                            Ok((discipline, true))
                        } else if matches!(raw, "" | "-" | "−") {
                            Ok((discipline, false))
                        } else {
                            Err(format!("secretary.errors.workbookFlag:{}", row_no + 1))
                        }
                    })
                    .collect::<Result<_, _>>()?;
                entries.push(LdjRow {
                    row_no: row_no + 1,
                    document: get(0),
                    full_name: get(1),
                    sex: get(2),
                    birth_date: get(3),
                    sport_qual: get(4),
                    tech_qual: get(5),
                    weight: get(6),
                    department: get(7),
                    club: get(8),
                    coach: get(9),
                    disciplines,
                });
            }
            if !entries.is_empty() && region.is_empty() {
                return Err(REGION.into());
            }
            let source_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("ЛДЖ.xlsx");
            Ok(WorkbookImport::Ldj(LdjFile {
                id: LdjFileId(file_id),
                source_name: source_name.to_owned(),
                region,
                rows: entries,
            }))
        }
    }
}

pub fn export(path: &Path, form: &WorkbookImport) -> Result<(), String> {
    save_workbook(path, create_workbook(form))
}

pub fn export_saransk_signup(path: &Path) -> Result<(), String> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_landscape().set_print_fit_to_pages(1, 0);
    crate::team_signup_template::write_profile(sheet, true).map_err(|_| ERROR)?;
    save_workbook(path, Ok(book))
}

fn save_workbook(path: &Path, workbook: Result<Workbook, XlsxError>) -> Result<(), String> {
    let directory = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(|_| ERROR)?;
    workbook
        .and_then(|mut book| book.save_to_writer(temporary.as_file_mut()))
        .map_err(|_| ERROR)?;
    temporary.as_file().sync_all().map_err(|_| ERROR)?;
    temporary.persist(path).map_err(|_| ERROR)?;
    Ok(())
}

fn create_workbook(form: &WorkbookImport) -> Result<Workbook, XlsxError> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_landscape().set_print_fit_to_pages(1, 0);
    match form {
        WorkbookImport::Signup(entries) if entries.is_empty() => {
            crate::team_signup_template::write(sheet)?;
        }
        WorkbookImport::Signup(entries) => {
            sheet.set_name("Заявки")?;
            let with_weight_category = entries
                .iter()
                .any(|entry| !entry.weight_category.is_empty());
            write_header(
                sheet,
                0,
                SIGNUP
                    .into_iter()
                    .chain(std::iter::once("Квалификация туля"))
                    .chain(LEGACY_TEAM_FIELDS)
                    .chain(std::iter::once("Федерация"))
                    .chain(with_weight_category.then_some("Весовая категория")),
            )?;
            for (i, entry) in entries.iter().enumerate() {
                let row = 1 + i as u32;
                sheet.write_string(row, 20, &entry.federation)?;
                if with_weight_category {
                    sheet.write_string(row, 21, &entry.weight_category)?;
                }
                sheet.write_string(row, 15, &entry.tul_qual)?;
                for (position, label) in LEGACY_TEAM_FIELDS.iter().enumerate() {
                    sheet.write_string(
                        row,
                        16 + position as u16,
                        if entry.legacy_team_flags.iter().any(|value| value == label) {
                            "+"
                        } else {
                            ""
                        },
                    )?;
                }
                sheet.write_number(row, 0, row)?;
                write_row(
                    sheet,
                    row,
                    1,
                    [
                        &entry.full_name,
                        &entry.birth_date,
                        &entry.sex,
                        &entry.sport_qual,
                        &entry.tech_qual,
                        &entry.weight,
                        &entry.disciplines,
                        &entry.city,
                        &entry.region,
                        &entry.district,
                        &entry.department,
                        &entry.club,
                        &entry.coach,
                        &entry.medical,
                    ],
                )?;
            }
        }
        WorkbookImport::Ldj(file) => {
            sheet.set_name("ЛДЖ")?;
            sheet
                .write_string(0, 0, "Регион")?
                .write_string(0, 1, &file.region)?;
            write_header(
                sheet,
                2,
                LDJ.into_iter().chain(PROGRAMMES.map(|(name, _)| name)),
            )?;
            for (i, entry) in file.rows.iter().enumerate() {
                let row = 3 + i as u32;
                write_row(
                    sheet,
                    row,
                    0,
                    [
                        &entry.document,
                        &entry.full_name,
                        &entry.sex,
                        &entry.birth_date,
                        &entry.sport_qual,
                        &entry.tech_qual,
                        &entry.weight,
                        &entry.department,
                        &entry.club,
                        &entry.coach,
                    ],
                )?;
                for (column, (_, discipline)) in PROGRAMMES.iter().enumerate() {
                    let value = if entry.disciplines.contains(&(*discipline, true)) {
                        "+"
                    } else {
                        "-"
                    };
                    sheet.write_string(row, (LDJ.len() + column) as u16, value)?;
                }
            }
        }
        WorkbookImport::Mandate(entries) => {
            sheet.set_name("Мандатная комиссия")?;
            write_header(
                sheet,
                0,
                [
                    "№ записи",
                    "ФИО",
                    "Клуб",
                    "Вес по заявке, кг",
                    "Вес на взвешивании, кг",
                    "Допуск",
                    "Решение комиссии",
                ],
            )?;
            for (index, entry) in entries.iter().enumerate() {
                let row = 1 + index as u32;
                sheet.write_number(row, 0, entry.id as f64)?;
                sheet.write_string(row, 1, &entry.name)?;
                sheet.write_string(row, 2, &entry.club)?;
                if let Some(grams) = entry.weight_grams {
                    sheet.write_number(row, 3, f64::from(grams) / 1000.0)?;
                }
                sheet.write_string(row, 5, if entry.admitted { "Да" } else { "Нет" })?;
            }
        }
    }
    Ok(book)
}

fn write_header<'a>(
    sheet: &mut Worksheet,
    row: u32,
    values: impl IntoIterator<Item = &'a str>,
) -> Result<(), XlsxError> {
    let style = Format::new().set_bold().set_background_color("D6E8F8");
    let text = Format::new().set_num_format("@");
    for (col, value) in values.into_iter().enumerate() {
        let col = col as u16;
        let width = match value {
            "ФИО" | "ФИО тренера" | "Дисциплины" => 34.0,
            "№ п/п" | "Пол" => 8.0,
            _ => (value.chars().count() + 3).max(15) as f64,
        };
        sheet
            .set_column_width(col, width)?
            .set_column_format(col, &text)?;
        sheet.write_string_with_format(row, col, value, &style)?;
    }
    sheet.set_freeze_panes(row + 1, 0)?;
    sheet.set_repeat_rows(0, row)?;
    Ok(())
}

fn write_row<'a>(
    sheet: &mut Worksheet,
    row: u32,
    start_col: u16,
    values: impl IntoIterator<Item = &'a String>,
) -> Result<(), XlsxError> {
    for (offset, value) in values.into_iter().enumerate() {
        if !value.is_empty() {
            sheet.write_string(row, start_col + offset as u16, value)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audit_mapped_region(header: u32) -> Vec<SignupRow> {
        let book = WorkbookPreview {
            source_name: "audit.xlsx".into(),
            sheets: vec![WorkbookSheet {
                name: "Entries".into(),
                rows: BTreeMap::from([
                    (
                        header,
                        BTreeMap::from([
                            (0, "Name".into()),
                            (1, "DOB".into()),
                            (2, "Events".into()),
                        ]),
                    ),
                    (
                        header + 1,
                        BTreeMap::from([
                            (0, "Audit Athlete".into()),
                            (1, "01.01.2010".into()),
                            (2, "Туль".into()),
                        ]),
                    ),
                ]),
            }],
        };
        let mapping = BTreeMap::from([
            ("ФИО".into(), 0),
            ("Дата рождения".into(), 1),
            ("Дисциплины".into(), 2),
        ]);
        let WorkbookImport::Signup(rows) = import_mapped(
            book,
            0,
            header,
            mapping,
            "Audit Region".into(),
            WorkbookKind::Signup,
            1,
        )
        .unwrap() else {
            panic!("signup expected")
        };
        rows
    }

    #[test]
    fn integration_audit_mapped_region_first_row() {
        let rows = audit_mapped_region(0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].region, "Audit Region");
        assert_eq!(rows[0].row_no, 2);
    }

    #[test]
    fn integration_audit_mapped_region_second_row() {
        let rows = audit_mapped_region(1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].region, "Audit Region");
        assert_eq!(rows[0].row_no, 3);
    }

    #[test]
    fn mapping_selects_sheet_and_keeps_original_row_numbers() {
        let book = WorkbookPreview {
            source_name: "sample.xlsx".into(),
            sheets: vec![
                WorkbookSheet {
                    name: "Notes".into(),
                    rows: BTreeMap::new(),
                },
                WorkbookSheet {
                    name: "Entries".into(),
                    rows: BTreeMap::from([
                        (
                            10,
                            BTreeMap::from([
                                (0, "Programme".into()),
                                (2, "Competitor".into()),
                                (5, "DOB".into()),
                            ]),
                        ),
                        (
                            11,
                            BTreeMap::from([
                                (0, "Туль".into()),
                                (2, "Иванов Иван".into()),
                                (5, "01.01.2010".into()),
                            ]),
                        ),
                    ]),
                },
            ],
        };
        let mapping = BTreeMap::from([
            ("Дисциплины".into(), 0),
            ("ФИО".into(), 2),
            ("Дата рождения".into(), 5),
        ]);
        let result = import_mapped(
            book.clone(),
            1,
            10,
            mapping.clone(),
            String::new(),
            WorkbookKind::Signup,
            1,
        )
        .unwrap();
        let WorkbookImport::Signup(entries) = result else {
            panic!()
        };
        assert_eq!(entries[0].full_name, "Иванов Иван");
        assert_eq!(entries[0].row_no, 12);
        let mut duplicate = mapping.clone();
        duplicate.insert("Пол".into(), 2);
        assert!(import_mapped(
            book.clone(),
            1,
            10,
            duplicate,
            String::new(),
            WorkbookKind::Signup,
            1
        )
        .is_err());
        let mut unknown = mapping.clone();
        unknown.insert("Unrecognized".into(), 3);
        assert!(import_mapped(
            book.clone(),
            1,
            10,
            unknown,
            String::new(),
            WorkbookKind::Signup,
            1
        )
        .is_err());
        assert!(
            import_mapped(book, 9, 10, mapping, String::new(), WorkbookKind::Signup, 1).is_err()
        );
    }
    use champ_core::{validate_ldj, LdjIssueKind};

    #[test]
    fn team_signup_reads_region_and_coaches_and_reports_all_bad_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Саранск.xlsx");
        let mut book = Workbook::new();
        let sheet = book.add_worksheet();
        sheet.write_string(0, 0, TEAM_SIGNUP).unwrap();
        write_row(
            sheet,
            2,
            0,
            [&"Регион".into(), &"Республика Мордовия".into()],
        )
        .unwrap();
        write_header(sheet, 5, TEAM_HEADERS.into_iter().chain([BOARD_BREAKING])).unwrap();
        let write_entry = |sheet: &mut Worksheet, row, entry: [&str; 11]| {
            for (col, value) in entry.into_iter().enumerate() {
                sheet.write_string(row, col as u16, value).unwrap();
            }
        };
        write_entry(
            sheet,
            6,
            [
                "Анна Примерова",
                "Ж",
                "29.02.2012",
                "6 гуп",
                "Да",
                "Да",
                "",
                "",
                "до 45 кг",
                "Вигор",
                "Тренер А",
            ],
        );
        write_entry(
            sheet,
            7,
            [
                "Иван Примеров",
                "М",
                "15.04.2014",
                "1 дан",
                "",
                "",
                "Да",
                "",
                "",
                "Вигор",
                "Тренер Б",
            ],
        );
        // A formula warning column may have a value even in an otherwise empty row.
        sheet.write_string(6, 11, "Да").unwrap();
        sheet.write_string(8, 12, "Вычисляемая подсказка").unwrap();
        book.save(&path).unwrap();
        let WorkbookImport::Signup(entries) = import(&path, WorkbookKind::Signup, 0).unwrap()
        else {
            panic!("expected signup");
        };
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].region, "Республика Мордовия");
        assert_eq!(entries[0].coach, "Тренер А");
        assert_eq!(entries[1].coach, "Тренер Б");
        assert_eq!(entries[0].disciplines, "Туль, Спарринг, Разбивание досок");
        assert_eq!(entries[0].weight_category, "до 45 кг");
        assert!(entries[0].weight.is_empty());
        assert_eq!(entries[1].disciplines, "Силомер");
        assert_eq!(
            discipline_named(&entries[1].disciplines),
            Some(Discipline::PowerMeter)
        );

        let sheet = book.worksheet_from_index(0).unwrap();
        sheet.write_string(6, 1, "мальчик").unwrap();
        sheet.write_string(6, 2, "31.02.2012").unwrap();
        sheet.write_string(6, 3, "11 гуп").unwrap();
        sheet.write_string(6, 8, "45,4").unwrap();
        sheet.write_string(7, 6, "+").unwrap();
        sheet.write_string(7, 10, " ").unwrap();
        book.save(&path).unwrap();
        let direct = import(&path, WorkbookKind::Signup, 0).unwrap_err();
        assert!(direct.contains("Строка 7 — выберите пол М или Ж; проверьте дату рождения"));
        assert!(direct.contains("выберите гуп или дан"));
        assert!(direct.contains("в формате «до 45 кг»"));
        assert!(direct.contains("Строка 8 — в колонке «Сила удара»"));
        assert!(direct.contains("укажите тренера"));
        let mapped = import_mapped(
            preview(&path).unwrap(),
            0,
            5,
            BTreeMap::new(),
            String::new(),
            WorkbookKind::Signup,
            0,
        )
        .unwrap_err();
        assert_eq!(mapped, direct);
    }

    #[test]
    fn legacy_team_signup_uses_saransk_profile_to_disambiguate_power() {
        let mut headers = TEAM_HEADERS;
        headers[6] = "Сила";
        let headers = headers
            .into_iter()
            .enumerate()
            .map(|(col, label)| (col as u32, label.to_owned()))
            .collect();
        let athlete = [
            "Иван Примеров",
            "М",
            "15.04.2014",
            "1 дан",
            "",
            "",
            "Да",
            "",
            "",
            "Клуб",
            "Тренер",
        ]
        .into_iter()
        .enumerate()
        .map(|(col, value)| (col as u32, value.to_owned()))
        .collect();
        let mut rows = BTreeMap::from([
            (
                2,
                BTreeMap::from([(0, "Регион".to_owned()), (1, "Мордовия".to_owned())]),
            ),
            (5, headers),
            (6, athlete),
        ]);
        let convert = |rows: &BTreeMap<u32, SheetRow>| {
            let WorkbookImport::Signup(entries) = import_team_signup(rows, today()).unwrap() else {
                panic!("expected signup");
            };
            entries[0].disciplines.clone()
        };
        assert_eq!(convert(&rows), BOARD_BREAKING);
        rows.get_mut(&2)
            .unwrap()
            .insert(3, crate::saransk_signup::PROFILE.to_owned());
        assert_eq!(convert(&rows), "Силомер");
    }

    #[test]
    #[ignore = "manual verification with the generated Excel file"]
    fn inspect_generated_team_signup_workbook() {
        let path = std::env::var_os("CHAMPTKD_TEAM_SIGNUP_XLSX").expect("set workbook path");
        let path = Path::new(&path);
        let result = import(path, WorkbookKind::Signup, 0);
        let mapped = import_mapped(
            preview(path).unwrap(),
            0,
            5,
            BTreeMap::new(),
            String::new(),
            WorkbookKind::Signup,
            0,
        );
        if let Ok(fragment) = std::env::var("CHAMPTKD_TEAM_SIGNUP_EXPECT_ERROR") {
            let error = result.unwrap_err();
            assert!(error.contains(&fragment), "{error}");
            assert_eq!(mapped.unwrap_err(), error);
            println!("{error}");
        } else {
            let WorkbookImport::Signup(rows) = result.unwrap() else {
                panic!("expected signup");
            };
            assert!(!rows.is_empty());
            assert!(matches!(mapped.unwrap(), WorkbookImport::Signup(mapped) if mapped == rows));
            println!("Imported {} valid signup rows", rows.len());
        }
    }

    #[test]
    fn exports_and_reopens_blank_and_filled_signup_forms() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Заявка.xlsx");
        export(&path, &WorkbookImport::Signup(Vec::new())).unwrap();
        assert!(matches!(import(&path, WorkbookKind::Signup, 0).unwrap(),
            WorkbookImport::Signup(rows) if rows.is_empty()));
        let entry = SignupRow {
            source_file: String::new(),
            programmes_specified: true,
            legacy_team_flags: vec![],
            tul_qual: String::new(),
            row_no: 2,
            full_name: "Алёна Ветрова".into(),
            birth_date: "15.02.2010".into(),
            sex: "Ж".into(),
            sport_qual: "КМС".into(),
            tech_qual: "4 гуп".into(),
            weight: "52,5".into(),
            weight_category: String::new(),
            disciplines: "Спарринг, Туль".into(),
            city: "Северный".into(),
            region: "Северная область".into(),
            district: "СФО".into(),
            department: "Федерация".into(),
            federation: "Учебная федерация".into(),
            club: "Молния".into(),
            coach: "Тренер Учебный".into(),
            medical: "Допущена".into(),
        };
        export(&path, &WorkbookImport::Signup(vec![entry.clone()])).unwrap();
        let WorkbookImport::Signup(rows) = import(&path, WorkbookKind::Signup, 0).unwrap() else {
            panic!("expected signup workbook")
        };
        assert_eq!(rows.as_slice(), std::slice::from_ref(&entry));
        let book = preview(&path).unwrap();
        let mapping = SIGNUP
            .iter()
            .enumerate()
            .map(|(i, label)| (label.to_string(), i as u32))
            .chain(std::iter::once(("Федерация".into(), 20)))
            .collect();
        let WorkbookImport::Signup(mapped) =
            import_mapped(book, 0, 0, mapping, String::new(), WorkbookKind::Signup, 1).unwrap()
        else {
            panic!()
        };
        assert_eq!(mapped, [entry]);
    }

    #[test]
    fn ldj_preserves_region_and_programmes_for_core_validation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ЛДЖ.xlsx");
        let entry = LdjRow {
            row_no: 4,
            document: "на оформлении".into(),
            full_name: "Даниил Ветров".into(),
            sex: "М".into(),
            birth_date: "01.11.2010".into(),
            sport_qual: "НЕТ".into(),
            tech_qual: "3 гуп".into(),
            weight: "61".into(),
            disciplines: vec![
                (Discipline::Sparring(SparringVariant::Standard), true),
                (Discipline::Tul, true),
            ],
            department: "Федерация".into(),
            club: "Рассвет".into(),
            coach: "Тренер Учебный".into(),
        };
        let file = LdjFile {
            id: LdjFileId(100),
            source_name: "иной.xlsx".into(),
            region: "Северная область".into(),
            rows: vec![entry.clone()],
        };
        export(&path, &WorkbookImport::Ldj(file)).unwrap();
        let WorkbookImport::Ldj(imported) = import(&path, WorkbookKind::Ldj, 250).unwrap() else {
            panic!("expected LDJ workbook")
        };
        assert_eq!(imported.id, LdjFileId(250));
        assert_eq!(imported.source_name, "ЛДЖ.xlsx");
        assert_eq!(imported.region, "Северная область");
        assert_eq!(imported.rows[0].document, entry.document);
        assert_eq!(
            imported.rows[0]
                .disciplines
                .iter()
                .filter(|(_, on)| *on)
                .cloned()
                .collect::<Vec<_>>(),
            entry.disciplines
        );
        assert!(validate_ldj(std::slice::from_ref(&imported)).is_empty());
        let book = preview(&path).unwrap();
        let (&header_no, header) = book.sheets[0]
            .rows
            .iter()
            .find(|(_, row)| column(row, "ФИО").is_some())
            .unwrap();
        let mapping = header
            .iter()
            .map(|(&col, label)| (label.clone(), col))
            .collect();
        let WorkbookImport::Ldj(mapped) = import_mapped(
            book,
            0,
            header_no,
            mapping,
            String::new(),
            WorkbookKind::Ldj,
            250,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(mapped.region, imported.region);
        assert_eq!(mapped.rows, imported.rows);
        let mut malformed = imported;
        malformed.rows[0].weight = "45,5".into();
        let issues = validate_ldj(&[malformed]);
        assert_eq!(issues[0].row, Some(4));
        assert_eq!(issues[0].kind, LdjIssueKind::BadWeight);
    }

    #[test]
    fn imports_native_excel_dates_and_reports_the_actual_sheet_row() {
        use rust_xlsxwriter::ExcelDateTime;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Даты.xlsx");
        let mut book = Workbook::new();
        let sheet = book.add_worksheet();
        write_header(sheet, 5, SIGNUP).unwrap();
        sheet.write_string(8, 1, "Семён Зорин").unwrap();
        let date = ExcelDateTime::from_ymd(2009, 9, 15).unwrap();
        let style = Format::new().set_num_format("dd.mm.yyyy");
        sheet
            .write_datetime_with_format(8, 2, &date, &style)
            .unwrap();
        book.save(&path).unwrap();

        let WorkbookImport::Signup(entries) = import(&path, WorkbookKind::Signup, 0).unwrap()
        else {
            panic!("expected signup workbook")
        };
        assert_eq!(entries[0].birth_date, "15.09.2009");
        assert_eq!(entries[0].row_no, 9);
        assert_eq!(entries[0].federation, "");
    }

    #[test]
    fn mandate_sheet_uses_kilograms_and_leaves_room_for_the_commission() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Комиссия.xlsx");
        export(
            &path,
            &WorkbookImport::Mandate(vec![MandateRow {
                id: 42,
                name: "Алёна Ветрова".into(),
                club: "Молния".into(),
                weight_grams: Some(52_500),
                admitted: true,
            }]),
        )
        .unwrap();
        let rows = read_sheet(&path).unwrap();
        assert_eq!(cell(&rows[&0], 4), "Вес на взвешивании, кг");
        assert_eq!(cell(&rows[&1], 0), "42");
        assert_eq!(cell(&rows[&1], 3), "52.5");
        assert_eq!(cell(&rows[&1], 4), "");
        assert_eq!(cell(&rows[&1], 5), "Да");
        assert_eq!(cell(&rows[&1], 6), "");
    }

    #[test]
    fn export_failure_preserves_a_previously_saved_workbook() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Заявка.xlsx");
        export(&path, &WorkbookImport::Signup(Vec::new())).unwrap();
        let original = std::fs::read(&path).unwrap();
        let oversized = SignupRow {
            full_name: "А".repeat(32_768),
            ..SignupRow::default()
        };
        assert!(export(&path, &WorkbookImport::Signup(vec![oversized])).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}
