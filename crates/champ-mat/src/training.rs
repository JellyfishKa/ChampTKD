//! The training tournament: a whole tournament of invented people for learning the mat, drawn by
//! `champ_core` from a seed. No name or club here belongs to anyone.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use champ_core::{
    draw_division, Affiliation, AgeRange, AthleteEntry, Delegation, DelegationId, Discipline,
    Division, DivisionEntry, DivisionEntryId, DivisionFormat, DivisionId, DrawEntrant, DrawMode,
    EntryId, Mode, Participant, Reporting, ScoredFormat, ScoredList, Sex, SparringVariant, Team,
    TeamId, TeamMember, TiedThird, TournamentSettings, TulFormat, TulsPerMeeting,
};
use champ_store::Store;

use crate::{Lang, MatError};

const MALE_SURNAMES: [&str; 12] = [
    "Выдумкин",
    "Примеров",
    "Сочинёнов",
    "Небывалов",
    "Придумов",
    "Образцов",
    "Задумкин",
    "Вымыслов",
    "Сказкин",
    "Затейкин",
    "Мечтаев",
    "Загадкин",
];
const MALE_NAMES: [&str; 8] = [
    "Арсений",
    "Глеб",
    "Тимур",
    "Илья",
    "Матвей",
    "Савва",
    "Мирон",
    "Лев",
];
const FEMALE_NAMES: [&str; 8] = ["Вера", "Нина", "Лада", "Ада", "Ева", "Мила", "Зоя", "Яна"];

/// Clubs with their regions, all invented.
const CLUBS: [(&str, &str); 6] = [
    ("Северный ветер", "Северная обл."),
    ("Южные огни", "Южный край"),
    ("Озёрный край", "Озёрная обл."),
    ("Горная тропа", "Горный край"),
    ("Лесная поляна", "Лесная обл."),
    ("Степной орёл", "Степной край"),
];

/// Members of a team of the training tournament: five fights and a reserve.
const TEAM_MEMBERS: usize = 6;
const PAIR_MEMBERS: usize = 2;
/// Strikes of the power meter and the special technique.
const SCORED_STRIKES: u8 = 3;

/// One division of the training tournament.
struct Plan {
    discipline: Discipline,
    mode: Mode,
    sex: Sex,
    age: (u16, u16),
    entrants: usize,
}

/// In the order the mat plays them: their `seq`.
const PLANS: [Plan; 8] = [
    Plan {
        discipline: Discipline::Sparring(SparringVariant::Standard),
        mode: Mode::Individual,
        sex: Sex::Male,
        age: (14, 15),
        entrants: 8,
    },
    Plan {
        discipline: Discipline::Sparring(SparringVariant::FullLight),
        mode: Mode::Individual,
        sex: Sex::Male,
        age: (12, 13),
        entrants: 5,
    },
    Plan {
        discipline: Discipline::Tul,
        mode: Mode::Individual,
        sex: Sex::Female,
        age: (14, 15),
        entrants: 6,
    },
    Plan {
        discipline: Discipline::Tul,
        mode: Mode::Team,
        sex: Sex::Male,
        age: (16, 17),
        entrants: 4,
    },
    Plan {
        discipline: Discipline::Traditional,
        mode: Mode::Pair,
        sex: Sex::Male,
        age: (16, 17),
        entrants: 4,
    },
    Plan {
        discipline: Discipline::Sparring(SparringVariant::Standard),
        mode: Mode::Team,
        sex: Sex::Male,
        age: (18, 35),
        entrants: 4,
    },
    Plan {
        discipline: Discipline::PowerMeter,
        mode: Mode::Individual,
        sex: Sex::Male,
        age: (18, 35),
        entrants: 6,
    },
    Plan {
        discipline: Discipline::SpecialTechnique,
        mode: Mode::Individual,
        sex: Sex::Male,
        age: (18, 35),
        entrants: 6,
    },
];

/// The people, clubs and teams as they are made.
#[derive(Default)]
struct People {
    entries: Vec<AthleteEntry>,
    teams: Vec<Team>,
    male: usize,
    female: usize,
}

impl People {
    /// The next invented person of `sex` in `club`. Every name is different.
    fn person(&mut self, sex: Sex, club: usize) -> EntryId {
        let id = EntryId(i64::try_from(self.entries.len()).unwrap_or(i64::MAX) + 1);
        let (surname, name) = match sex {
            Sex::Male => {
                let at = self.male;
                self.male += 1;
                (
                    MALE_SURNAMES[at % MALE_SURNAMES.len()].to_string(),
                    MALE_NAMES[(at / MALE_SURNAMES.len()) % MALE_NAMES.len()],
                )
            }
            Sex::Female => {
                let at = self.female;
                self.female += 1;
                (
                    format!("{}а", MALE_SURNAMES[at % MALE_SURNAMES.len()]),
                    FEMALE_NAMES[(at / MALE_SURNAMES.len()) % FEMALE_NAMES.len()],
                )
            }
        };
        self.entries.push(AthleteEntry {
            id,
            delegation_id: delegation_of(club),
            full_name: format!("{surname} {name}"),
            sex,
            birth_date: None,
            sport_rank: None,
            tech_qual: None,
            tul_qual: None,
            weight: None,
            weight_text: String::new(),
            affiliation: Affiliation::default(),
            is_judge: false,
            document: None,
            source_file: None,
            disciplines: Default::default(),
        });
        id
    }

    /// A team or a pair of new people, named by its club and its number `at` in the division.
    fn team(&mut self, plan: &Plan, at: usize, lang: Lang) -> TeamId {
        let id = TeamId(i64::try_from(self.teams.len()).unwrap_or(i64::MAX) + 1);
        let club = self.teams.len() % CLUBS.len();
        let size = if plan.mode == Mode::Pair {
            PAIR_MEMBERS
        } else {
            TEAM_MEMBERS
        };
        let members = (0..size)
            .map(|at| TeamMember {
                entry_id: self.person(plan.sex, club),
                is_captain: at == 0,
                is_reserve: at >= 5,
            })
            .collect();
        let word = match (plan.mode, lang) {
            (Mode::Pair, Lang::Ru) => "пара",
            (Mode::Pair, Lang::En) => "pair",
            (_, Lang::Ru) => "команда",
            (_, Lang::En) => "team",
        };
        self.teams.push(Team {
            id,
            delegation_id: delegation_of(club),
            mode: plan.mode,
            name: format!("«{}», {word} {at}", CLUBS[club].0),
            sex: Some(plan.sex),
            age: Some(age_of(plan)),
            qual: None,
            disciplines: BTreeSet::from([plan.discipline]),
            members,
            affiliation: Affiliation::default(),
        });
        id
    }
}

fn delegation_of(club: usize) -> DelegationId {
    DelegationId(i64::try_from(club).unwrap_or(0) + 1)
}

fn age_of(plan: &Plan) -> AgeRange {
    AgeRange {
        from: plan.age.0,
        to: Some(plan.age.1),
    }
}

/// A new tournament file at `path` for learning the mat: eight divisions, one of each kind the mat
/// plays (personal sparring of 8, full-light of 5, personal tul of 6 with two tuls a meeting, team
/// tul of 4, traditional sparring of 4 pairs, team sparring of 4, power meter and special technique
/// of 6), invented people in six invented clubs, every bracket and order drawn with `seed`. An
/// existing file is never touched: a tournament may be in it. The file is made under a name of its
/// own beside `path` and renamed when whole, so that a half-made tournament never stands at `path`.
pub fn create_training_tournament(path: &Path, lang: Lang, seed: u64) -> Result<Store, MatError> {
    if path.exists() {
        return Err(MatError::FileExists(path.to_path_buf()));
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    remove_with_sidecars(&part);
    let made = Store::open(&part)
        .map_err(MatError::from)
        .and_then(|mut store| fill(&mut store, lang, seed));
    if let Err(e) = made.and_then(|()| std::fs::rename(&part, path).map_err(MatError::TrainingFile))
    {
        remove_with_sidecars(&part);
        return Err(e);
    }
    Ok(Store::open(path)?)
}

/// SQLite's `-wal` and `-shm` files go with the database.
fn remove_with_sidecars(db: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(name));
    }
}

/// The settings, clubs, people, teams and drawn divisions, into an empty store.
fn fill(store: &mut Store, lang: Lang, seed: u64) -> Result<(), MatError> {
    let (name, place) = match lang {
        Lang::Ru => ("Учебный турнир", "Учебный зал"),
        Lang::En => ("Training tournament", "Training hall"),
    };
    store.save_settings(&TournamentSettings {
        name: name.into(),
        place: place.into(),
        ..TournamentSettings::default()
    })?;
    let delegations: Vec<Delegation> = CLUBS
        .iter()
        .enumerate()
        .map(|(at, (club, region))| Delegation {
            id: delegation_of(at),
            name: (*club).into(),
            affiliation: Affiliation {
                federation: String::new(),
                club: (*club).into(),
                region: (*region).into(),
                ..Affiliation::default()
            },
        })
        .collect();
    store.save_delegations(&delegations)?;

    let mut people = People::default();
    let mut divisions = Vec::new();
    for (plan, seq) in PLANS.iter().zip(1u32..) {
        let id = DivisionId(i64::from(seq));
        let entrants: Vec<DivisionEntry> = (1..=plan.entrants)
            .map(|at| DivisionEntry {
                id: DivisionEntryId(id.0 * 100 + i64::try_from(at).unwrap_or(0)),
                participant: match plan.mode {
                    Mode::Individual => {
                        Participant::Athlete(people.person(plan.sex, at % CLUBS.len()))
                    }
                    Mode::Team | Mode::Pair => Participant::Team(people.team(plan, at, lang)),
                },
                draw_number: None,
            })
            .collect();
        let scored = plan.discipline.is_scored();
        divisions.push(Division {
            id,
            code: None,
            name: None,
            source_category: None,
            mode: plan.mode,
            discipline: plan.discipline,
            sex: Some(plan.sex),
            age: Some(age_of(plan)),
            qual: None,
            weight: None,
            round_rules: None,
            format: if scored {
                DivisionFormat::ScoredList
            } else {
                DivisionFormat::Bracket
            },
            reporting: Reporting::NonReporting,
            stage_format: None,
            tuls_per_meeting: if plan.discipline == Discipline::Tul && plan.mode == Mode::Individual
            {
                TulsPerMeeting::Two
            } else {
                TulsPerMeeting::One
            },
            tul_format: TulFormat::Standard,
            scored_format: scored.then(|| ScoredFormat {
                strikes: SCORED_STRIKES,
                strike_names: Vec::new(),
            }),
            third_place_match: false,
            entrants,
            seq,
        });
    }
    store.save_entries(&people.entries)?;
    store.save_teams(&people.teams)?;

    for (mut d, at) in divisions.into_iter().zip(0u64..) {
        let seed = seed.wrapping_add(at);
        let ids: Vec<DivisionEntryId> = d.entrants.iter().map(|e| e.id).collect();
        if let Some(format) = d.scored_format.clone() {
            let list = ScoredList::new(format, TiedThird::ShareTwoBronzes, &ids, seed);
            store.save_division(&d, None, Some(&list))?;
            continue;
        }
        let entrants: Vec<DrawEntrant> = ids
            .iter()
            .map(|&id| DrawEntrant {
                id,
                key: None,
                seed: None,
            })
            .collect();
        let drawn = draw_division(&d, &entrants, DrawMode::Spread, seed, None)?;
        for entrant in &mut d.entrants {
            entrant.draw_number = drawn
                .numbers
                .iter()
                .find(|(id, _)| *id == entrant.id)
                .map(|(_, number)| *number);
        }
        store.save_division(&d, Some(&drawn.bracket), None)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_invented_and_different() {
        let dir = tempfile::tempdir().unwrap();
        let store = create_training_tournament(&dir.path().join("t.db"), Lang::Ru, 7).unwrap();
        assert!(
            !dir.path().join("t.db.part").exists(),
            "made aside, then renamed"
        );
        let entries = store.load_entries().unwrap();
        let names: BTreeSet<&str> = entries.iter().map(|e| e.full_name.as_str()).collect();
        assert_eq!(names.len(), entries.len());
        let counts: Vec<usize> = store
            .list_divisions()
            .unwrap()
            .into_iter()
            .map(|id| store.load_division(id).unwrap().0.entrants.len())
            .collect();
        assert_eq!(counts, vec![8, 5, 6, 4, 4, 4, 6, 6]);
    }

    #[test]
    fn the_same_seed_draws_the_same_tournament() {
        let dir = tempfile::tempdir().unwrap();
        let brackets = |name: &str, seed: u64| {
            let store = create_training_tournament(&dir.path().join(name), Lang::En, seed).unwrap();
            store
                .list_divisions()
                .unwrap()
                .into_iter()
                .map(|id| {
                    let (_, b, s) = store.load_division(id).unwrap();
                    format!("{b:?}{s:?}")
                })
                .collect::<Vec<_>>()
        };
        let first = brackets("a.db", 3);
        assert_eq!(first, brackets("b.db", 3));
        assert_ne!(first, brackets("c.db", 4));
    }

    #[test]
    fn an_existing_file_is_never_touched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("real.db");
        std::fs::write(&path, b"a tournament").unwrap();
        assert!(matches!(
            create_training_tournament(&path, Lang::Ru, 1),
            Err(MatError::FileExists(_))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"a tournament");
    }
}
