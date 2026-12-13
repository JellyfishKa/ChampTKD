//! Assemble only generated data, never a tournament from the user's profile.
use champ_store::Store;
use champtkd_desktop::{
    secretary::{self, SecretaryDiscipline, SecretaryInput},
    secretary_excel::SignupRow,
};
use serde_json::json;
use std::{collections::BTreeMap, path::Path};

fn one_mat(path: &Path) -> Result<(), String> {
    let mut signups = Vec::new();
    let mut teams = Vec::new();
    for club in ["Гранит", "Сокол", "Спектр", "Зенит"] {
        let start = signups.len() + 1;
        let ids = (start..start + 5).collect::<Vec<_>>();
        for row in &ids {
            signups.push(format!("Учебный-{row:02} Алексей\t{club}\t2010\tМ\t60"));
        }
        for discipline in ["sparring", "tul"] {
            teams.push(json!({"name":club,"memberIds":ids,"discipline":discipline}));
        }
    }
    let mut input: SecretaryInput = serde_json::from_value(json!({
        "name":"Учебные встречи · один ковёр",
        "date":{"year":2026,"month":12,"day":13},
        "signups":signups.join("\n"), "teams":teams, "discipline":"both"
    }))
    .unwrap();
    let preview = secretary::preview(input.clone())?;
    for (index, group) in preview.divisions.iter().enumerate() {
        input.mat_by_division.insert(group.id.clone(), 1);
        input
            .category_codes
            .insert(group.id.clone(), format!("101{:02}", index + 1));
    }
    secretary::prepare(path, input)?;
    let document = secretary::load(path)?;
    assert_eq!(document.preview.divisions.len(), 4);
    let store = Store::open(path).unwrap();
    assert_eq!(store.list_divisions_on_mat(1).unwrap().len(), 4);
    assert_eq!(store.load_teams().unwrap().len(), 8);
    assert!(store.load_outbox().unwrap().is_empty());
    Ok(())
}

fn three_mats(path: &Path) -> Result<(), String> {
    let mut input: SecretaryInput = serde_json::from_value(json!({
        "name": "Учебный кубок · три ковра",
        "date": {"year": 2026, "month": 12, "day": 13},
        "signups": "",
        "discipline": "both"
    }))
    .unwrap();
    let mut rules = Vec::new();
    let clubs = ["Восход", "Комета", "Север", "Маяк", "Радуга", "Волна"];
    for (sex, age, size) in [("М", 16, 48), ("Ж", 16, 16), ("М", 13, 8), ("Ж", 13, 8)] {
        let group = if sex == "М" {
            "Юноши"
        } else {
            "Девушки"
        };
        for discipline in ["Туль", "Спарринг", "Силомер"] {
            rules.push(format!(
                "{group} {age} лет\tindividual\t{sex}\t{age}\t{age}\t\t\t{discipline}\t"
            ));
        }
        for number in 0..size {
            let row = input.signup_rows.len() + 1;
            let club = clubs[number % clubs.len()];
            let name = if sex == "М" { "Иван" } else { "Анна" };
            input.signup_rows.push(SignupRow {
                row_no: row as u32,
                full_name: format!("Пример-{row:03} {name}"),
                club: club.into(),
                coach: format!("Тренер {club}"),
                birth_date: format!("{}-02-01", 2026 - age),
                sex: sex.into(),
                weight: if age == 16 { "57" } else { "42" }.into(),
                tech_qual: "1 дан".into(),
                disciplines: "Туль, Спарринг, Силомер".into(),
                ..SignupRow::default()
            });
        }
    }
    input.category_rules = rules.join("\n");
    let preview = secretary::preview(input.clone())?;
    assert_eq!(preview.divisions.len(), 12);
    let mut formats = BTreeMap::new();
    let mut counters = [0; 4];
    for group in preview.divisions {
        let (mat, format) = match group.discipline {
            SecretaryDiscipline::Tul => (
                1,
                Some(json!({
                    "kind":"tul","tuls":1,
                    "later":{"from":"lastRounds","count":2,"tuls":2}
                })),
            ),
            SecretaryDiscipline::Sparring => (
                2,
                Some(json!({
                    "kind":"sparring","rounds":1,"roundSeconds":60,"later":[
                        {"from":"lastRounds","count":3,"rounds":2,"roundSeconds":60},
                        {"from":"lastRounds","count":1,"rounds":2,"roundSeconds":120}
                    ]
                })),
            ),
            SecretaryDiscipline::Scored => (3, None),
            SecretaryDiscipline::Both => unreachable!(),
        };
        counters[mat as usize] += 1;
        input.mat_by_division.insert(group.id.clone(), mat);
        input.category_codes.insert(
            group.id.clone(),
            format!("1{mat:02}{:02}", counters[mat as usize]),
        );
        if let Some(value) = format {
            formats.insert(group.id, serde_json::from_value(value).unwrap());
        }
    }
    secretary::prepare(path, input)?;
    secretary::save_requested_formats(path, formats)?;
    let reopened = secretary::load(path)?;
    assert_eq!(reopened.input.bout_formats.len(), 8);
    assert!(reopened.preview.unassigned.is_empty());
    let store = Store::open(path).unwrap();
    assert_eq!(store.load_entries().unwrap().len(), 80);
    assert!(store.load_outbox().unwrap().is_empty());
    for mat in 1..=3 {
        let ids = store.list_divisions_on_mat(mat).unwrap();
        let mut sizes: Vec<_> = ids
            .iter()
            .map(|&id| store.load_division(id).unwrap().0.entrants.len())
            .collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [8, 8, 16, 48]);
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let out = std::env::args_os()
        .nth(1)
        .expect("Pass a new output directory");
    let out = Path::new(&out);
    std::fs::create_dir(out).map_err(|e| e.to_string())?;
    one_mat(&out.join("01-training.champ"))?;
    three_mats(&out.join("02-three-mats.champ"))?;
    println!("Verified both individual and team draws and 12 assigned divisions");
    Ok(())
}
