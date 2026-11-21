//! Lossless public bracket images rendered from one consistent tournament snapshot.
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufWriter},
    path::{Path, PathBuf},
};

use champ_core::{BoutKey, Bracket, DivisionEntryId, Participant, Side};
use champ_mat::{board_category, Lang};
use champ_store::{ResultsSnapshot, Store};
use fontdue::{Font, FontSettings};

use crate::secretary_protocol::discipline_label;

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

fn error(problem: impl std::fmt::Display) -> String {
    problem.to_string()
}

/// Exports one PNG per drawn bracket. A preflight collision rejects the batch.
pub fn export(source: &Path, folder: &Path) -> Result<usize, String> {
    let snapshot = Store::open(source)
        .and_then(|store| store.load_results_snapshot())
        .map_err(error)?;
    export_snapshot(&snapshot, folder, |id, title| {
        format!("{} [{id}].png", file_stem(title))
    })
}

pub(crate) fn export_snapshot(
    snapshot: &ResultsSnapshot,
    folder: &Path,
    file_name: impl Fn(i64, &str) -> String,
) -> Result<usize, String> {
    let jobs: Vec<_> = snapshot
        .divisions
        .iter()
        .filter_map(|data| {
            let bracket = data.bracket.as_ref()?;
            let title = board_category(&data.division, Lang::Ru);
            let discipline = discipline_label(data.division.discipline);
            let name = file_title(&title, data.division.code.as_deref(), discipline);
            let path = folder.join(file_name(data.division.id.0, &name));
            Some((data, bracket, title, discipline, path))
        })
        .collect();
    for (_, _, _, _, path) in &jobs {
        if path.try_exists().map_err(error)? {
            return Err(format!("Файл уже существует: {}", path.display()));
        }
    }
    if jobs.is_empty() {
        return Ok(0);
    }
    let font = system_font()?;
    let mut staged = Vec::with_capacity(jobs.len());
    for (data, bracket, title, discipline, path) in jobs {
        let participants = data
            .division
            .entrants
            .iter()
            .map(|entry| (entry.id, person(snapshot, entry.participant)))
            .collect();
        let image = draw(
            &font,
            bracket,
            &participants,
            &snapshot.settings.name,
            &title,
            discipline,
            data.mat,
        )?;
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
            return Err(error(problem));
        }
        created.push(path);
    }
    Ok(created.len())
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
    canvas.rect(0, 0, width, HEADER_HEIGHT, INK);
    let header_width = width - PAD * 2;
    canvas.text(tournament, PAD, 32, header_width, 19., HEADER_ACCENT);
    let session = mat.map_or_else(
        || discipline.to_uppercase(),
        |mat| format!("{} · ДОЯНГ {mat}", discipline.to_uppercase()),
    );
    canvas.text(&session, PAD, 66, header_width, 24., HEADER_ACCENT);
    canvas.text(title, PAD, 108, header_width, 30., WHITE);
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
                .chunks_exact_mut(3)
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
            .chunks_exact(3)
            .any(|p| p == WHITE));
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
