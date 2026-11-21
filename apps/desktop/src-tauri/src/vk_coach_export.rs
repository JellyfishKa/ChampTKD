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
    let index = manifest(&snapshot);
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

fn manifest(snapshot: &ResultsSnapshot) -> Value {
    let mut by_athlete: BTreeMap<_, BTreeSet<String>> = BTreeMap::new();
    let teams: BTreeMap<_, _> = snapshot.teams.iter().map(|team| (team.id, team)).collect();
    let categories: Vec<_> = snapshot
        .divisions
        .iter()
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
            let mut display = division.clone();
            display.code = None;
            json!({
                "id": id,
                "code": division.code.as_deref().unwrap_or(&id),
                "label": board_category(&display, Lang::Ru),
                "discipline": discipline_label(division.discipline),
                "day": category_day(division.code.as_deref()),
                "mat": data.mat,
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
