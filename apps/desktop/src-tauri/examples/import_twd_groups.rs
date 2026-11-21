use std::env;
use std::fs;
use std::path::Path;

use champ_store::Store;
use champtkd_desktop::secretary::{prepare, SecretaryInput};

fn main() -> Result<(), String> {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let (input, output, draw) = match arguments.as_slice() {
        [input, output] => (input, output, false),
        [input, output, flag] if flag == "--draw" => (input, output, true),
        _ => return Err("Использование: import_twd_groups вход.json новый.champ [--draw]".into()),
    };
    let mut input: SecretaryInput =
        serde_json::from_slice(&fs::read(input).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if input.legacy_groups.is_none() {
        return Err("Во входном снимке отсутствуют legacyGroups.".into());
    }
    input.legacy_draw = draw;
    let output = Path::new(output);
    let preview = prepare(output, input)?;
    let snapshot = Store::open(output)
        .and_then(|store| store.load_results_snapshot())
        .map_err(|e| e.to_string())?;
    println!(
        "Спортсмены: {}; категории: {}; старты: {}; сетки: {}; списки выступлений: {}",
        preview.athlete_count,
        preview.division_count,
        snapshot
            .divisions
            .iter()
            .map(|division| division.division.entrants.len())
            .sum::<usize>(),
        snapshot
            .divisions
            .iter()
            .filter(|division| division.bracket.is_some())
            .count(),
        snapshot
            .divisions
            .iter()
            .filter(|division| division.scored.is_some())
            .count(),
    );
    Ok(())
}
