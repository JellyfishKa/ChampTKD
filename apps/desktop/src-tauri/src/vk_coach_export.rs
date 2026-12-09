//! Tournament roster and bracket images for the existing VK coach menu.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use champ_core::Participant;
use champ_mat::{board_category, Lang};
use champ_store::{ResultsSnapshot, Store};
use serde_json::{json, Value};

use crate::{
    secretary_bracket_png,
    secretary_protocol::{category_day, discipline_label},
};

pub(crate) fn export(source: &Path, folder: &Path) -> Result<PathBuf, String> {
    let snapshot = Store::open(source)
        .and_then(|store| store.load_results_snapshot())
        .map_err(|error| error.to_string())?;
    let (mins_per_tul, mins_per_bout) = crate::secretary::load_day_plan_minutes(source);
    let index = manifest(&snapshot, mins_per_tul, mins_per_bout);
    let staging = tempfile::tempdir_in(folder).map_err(|error| error.to_string())?;
    secretary_bracket_png::export_snapshot(&snapshot, staging.path(), |id, _| format!("{id}.png"))?;
    fs::write(
        staging.path().join("index.json"),
        serde_json::to_vec_pretty(&index).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let target = folder.join(format!(
        "VK-{}",
        index["event"]["id"].as_str().expect("event ID")
    ));
    if target.try_exists().map_err(|error| error.to_string())? {
        return Err("Пакет VK уже существует в этой папке. Выберите другую папку.".into());
    }
    fs::rename(staging.path(), &target).map_err(|error| error.to_string())?;
    Ok(target)
}

fn manifest(snapshot: &ResultsSnapshot, mins_per_tul: u32, mins_per_bout: u32) -> Value {
    let mut by_athlete: BTreeMap<_, BTreeSet<String>> = BTreeMap::new();
    let teams: BTreeMap<_, _> = snapshot.teams.iter().map(|team| (team.id, team)).collect();
    let mut mat_cursor_minutes: BTreeMap<(Option<u8>, Option<u16>), u32> = BTreeMap::new();
    let mut ordered_divisions: Vec<_> = snapshot.divisions.iter().collect();
    ordered_divisions.sort_by(|a, b| {
        (
            category_day(a.division.code.as_deref()),
            a.mat,
            a.division.seq,
            a.division.code.as_deref(),
            a.division.id.0,
        )
            .cmp(&(
                category_day(b.division.code.as_deref()),
                b.mat,
                b.division.seq,
                b.division.code.as_deref(),
                b.division.id.0,
            ))
    });
    let categories: Vec<_> = ordered_divisions
        .into_iter()
        .map(|data| {
            let division = &data.division;
            let id = division.id.0.to_string();
            for entrant in &division.entrants {
                match entrant.participant {
                    Participant::Athlete(athlete) => {
                        by_athlete.entry(athlete).or_default().insert(id.clone());
                    }
                    Participant::Team(team) => {
                        if let Some(team) = teams.get(&team) {
                            for member in &team.members {
                                by_athlete
                                    .entry(member.entry_id)
                                    .or_default()
                                    .insert(id.clone());
                            }
                        }
                    }
                }
            }
            let (total_bouts, played_bouts, status) = if let Some(b) = &data.bracket {
                let total = b.bouts.len();
                let played = b.bouts.values().filter(|bt| bt.winner.is_some()).count();
                let st = if total > 0 && played >= total {
                    "finished"
                } else if played > 0 {
                    "running"
                } else {
                    "upcoming"
                };
                (total, played, st)
            } else if let Some(s) = &data.scored {
                let board = s.leaderboard();
                let total = board.len().max(division.entrants.len());
                let played = if s.closed {
                    total
                } else {
                    board
                        .iter()
                        .filter(|row| row.finished || row.withdrawn || row.eliminated)
                        .count()
                };
                let started = played > 0 || board.iter().any(|row| row.strikes_done > 0);
                let st = if s.closed {
                    "finished"
                } else if started {
                    "running"
                } else {
                    "upcoming"
                };
                (total, played, st)
            } else {
                (0, 0, "upcoming")
            };
            let remaining_bouts = total_bouts.saturating_sub(played_bouts);
            let mins_per_unit: u32 = match division.discipline {
                champ_core::Discipline::Tul => mins_per_tul.max(1),
                _ => mins_per_bout.max(1),
            };
            let remaining_minutes = if status == "finished" {
                0
            } else {
                (remaining_bouts as u32).max(1) * mins_per_unit
            };
            let day = category_day(division.code.as_deref());
            let cursor = mat_cursor_minutes.entry((day, data.mat)).or_insert(0);
            let eta_minutes_from_now = if status == "finished" { 0 } else { *cursor };
            *cursor = cursor.saturating_add(remaining_minutes);
            let mut display = division.clone();
            display.code = None;
            json!({
                "id": id,
                "code": division.code.as_deref().unwrap_or(&id),
                "label": board_category(&display, Lang::Ru),
                "discipline": discipline_label(division.discipline),
                "day": day,
                "mat": data.mat,
                "status": status,
                "playedBouts": played_bouts,
                "totalBouts": total_bouts,
                "remainingBouts": remaining_bouts,
                "remainingMinutes": remaining_minutes,
                "etaMinutesFromNow": eta_minutes_from_now,
                "bracketFile": secretary_bracket_png::has_public_image(data).then(|| format!("{id}.png")),
            })
        })
        .collect();
    let athletes: Vec<_> = snapshot
        .entries
        .iter()
        .filter_map(|entry| {
            let category_ids = by_athlete.get(&entry.id)?;
            Some(json!({
                "id": entry.id.0.to_string(),
                "fullName": entry.full_name,
                "region": entry.affiliation.region,
                "club": entry.affiliation.club,
                "coach": entry.affiliation.coach,
                "categoryIds": category_ids,
            }))
        })
        .collect();
    let date = snapshot.settings.start_date;
    let title = &snapshot.settings.name;
    // FNV-1a makes the export ID stable across builds and different output folders.
    let fingerprint = title
        .bytes()
        .chain([0])
        .chain(snapshot.settings.place.bytes())
        .fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    json!({
        "version": 1,
        "event": {
            "id": format!("{:04}{:02}{:02}-{fingerprint:016x}", date.year, date.month, date.day),
            "title": title,
        },
        "categories": categories,
        "athletes": athletes,
    })
}
