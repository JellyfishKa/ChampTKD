//! Every aggregate comes back from SQLite exactly as it went in. Fixtures are invented.

#[path = "../../champ-core/tests/support/legacy_tsv.rs"]
#[allow(dead_code)]
mod legacy_tsv;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use champ_core::*;
use champ_store::{ReportOfficials, Store, StoreError, SCHEMA_VERSION};
use rusqlite::Connection;
use tempfile::TempDir;

const ALL_DISCIPLINES: [(Discipline, &str); 9] = [
    (
        Discipline::Sparring(SparringVariant::Standard),
        "sparring_standard",
    ),
    (
        Discipline::Sparring(SparringVariant::FullLight),
        "sparring_full_light",
    ),
    (
        Discipline::Sparring(SparringVariant::LightLow),
        "sparring_light_low",
    ),
    (Discipline::Tul, "tul"),
    (Discipline::Traditional, "traditional"),
    (Discipline::Breaking, "breaking"),
    (Discipline::PowerMeter, "power_meter"),
    (Discipline::ChildPower, "child_power"),
    (Discipline::SpecialTechnique, "special_technique"),
];

const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };

fn temp_db() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tournament.db");
    (dir, path)
}

fn mem() -> Store {
    Store::open_in_memory().unwrap()
}

fn count(path: &Path, table: &str) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn corrupted(path: &Path, sql: &str) {
    Connection::open(path).unwrap().execute(sql, []).unwrap();
}

fn date(y: i32, m: u8, d: u8) -> Date {
    Date::new(y, m, d).unwrap()
}

fn e(i: i64) -> DivisionEntryId {
    DivisionEntryId(i)
}

fn draw_entrants(n: i64) -> Vec<DrawEntrant> {
    draw_entrants_from(0, n)
}

/// Division entry ids are unique across divisions, so fixtures sharing a store use their own range.
fn draw_entrants_from(base: i64, n: i64) -> Vec<DrawEntrant> {
    (1..=n)
        .map(|i| DrawEntrant {
            id: e(base + i),
            key: None,
            seed: None,
        })
        .collect()
}

fn division(id: i64, discipline: Discipline, n: i64) -> Division {
    Division {
        id: DivisionId(id),
        code: None,
        name: Some(format!("Группа {id}")),
        source_category: Some(CategoryId(500 + id)),
        mode: Mode::Individual,
        discipline,
        sex: Some(Sex::Female),
        age: Some(AgeRange {
            from: 12,
            to: Some(13),
        }),
        qual: Some(QualRange {
            from: Qualification::gup(8),
            to: Qualification::dan(1),
        }),
        weight: Some(WeightClass {
            over: Some(Weight::grams(47_500)),
            upto: Some(Weight::kg(52)),
        }),
        round_rules: Some(RoundRules {
            round_seconds: 90,
            break_seconds: 30,
            rounds: 2,
            tie_break: SparringTieBreak::FirstTechniqueOnly,
        }),
        format: Division::format_for(discipline),
        reporting: Reporting::NonReporting,
        tuls_per_meeting: TulsPerMeeting::One,
        stage_format: None,
        tul_format: TulFormat::Standard,
        scored_format: None,
        third_place_match: false,
        // Out of id order on purpose: the list order belongs to the aggregate.
        entrants: (1..=n)
            .rev()
            .map(|i| DivisionEntry {
                id: e(id * 1000 + i),
                participant: Participant::Athlete(EntryId(i)),
                draw_number: None,
            })
            .collect(),
        seq: u32::try_from(id).unwrap(),
    }
}

/// A division whose entrant ids are the ones the bracket holds.
fn drawn_division(id: i64, discipline: Discipline, numbers: &[(DivisionEntryId, u16)]) -> Division {
    let mut d = division(id, discipline, 0);
    d.entrants = numbers
        .iter()
        .map(|&(entry, number)| DivisionEntry {
            id: entry,
            participant: Participant::Athlete(EntryId(entry.0)),
            draw_number: Some(number),
        })
        .collect();
    d
}

fn sparring_attempt(seq: u8, votes: [(u16, u16); 4], outcome: AttemptOutcome) -> Attempt {
    let judges: Vec<JudgeTotal> = votes
        .iter()
        .map(|&(red, blue)| JudgeTotal { red, blue })
        .collect();
    let red = SideStats {
        warnings: 1,
        remarks: 2,
    };
    let blue = SideStats::default();
    let tally = sparring_tally(
        &judges,
        red,
        blue,
        SparringVariant::Standard,
        FlRemarkDeduction::EachTime,
    );
    Attempt {
        seq,
        scores: AttemptScores::Sparring(SparringScores {
            judges,
            red,
            blue,
            tally,
        }),
        outcome,
        duration_seconds: Some(180),
    }
}

fn red_wins(seq: u8, method: WinMethod) -> Attempt {
    Attempt {
        seq,
        scores: AttemptScores::None,
        outcome: AttemptOutcome::Winner {
            side: Side::Red,
            method,
        },
        duration_seconds: None,
    }
}

/// Judges split after the red side's deduction of one point: no side has a majority.
fn tied_card(seq: u8) -> Attempt {
    sparring_attempt(
        seq,
        [(12, 10), (11, 11), (11, 10), (12, 11)],
        AttemptOutcome::Tie,
    )
}

fn played_bracket() -> (Division, Bracket) {
    let (mut b, numbers, _) = draw(&draw_entrants_from(300, 9), DrawMode::Spread, 42).unwrap();
    let keys = b.pending_bouts();
    let tied = keys[0];
    b.record_attempt(tied, tied_card(1)).unwrap();
    b.record_attempt(tied, red_wins(2, WinMethod::FirstTechnique))
        .unwrap();
    b.decide(keys[1], Side::Blue, WinMethod::OpponentNoShow)
        .unwrap();
    b.decide(keys[2], Side::Red, WinMethod::OpponentUnableToContinue)
        .unwrap();
    b.set_third_place_match(true).unwrap();
    let mut d = drawn_division(1, Discipline::Sparring(SparringVariant::Standard), &numbers);
    d.third_place_match = true;
    (d, b)
}

fn tul_pass(kind: TulPassKind, name: &str, red: u16, blue: u16) -> TulPass {
    TulPass {
        kind,
        red_tul: Some(TulName(name.to_string())),
        blue_tul: Some(TulName("Вон-Хё".to_string())),
        selection: TulSelection::Drawn { seed: u64::MAX },
        scores: (0..5)
            .map(|seat| JudgeTulScore {
                seat,
                red: TulScore::two_part(red, 25).unwrap(),
                blue: TulScore::two_part(blue, 25).unwrap(),
            })
            .collect(),
        red_seconds: Some(65),
        blue_seconds: None,
    }
}

fn voted(seq: u8, red: u8, tie: u8, blue: u8) -> TeamBout {
    TeamBout {
        seq,
        red_fighter: Some(EntryId(100 + i64::from(seq))),
        blue_fighter: None,
        result: TeamBoutResult::Voted {
            judges: Vec::new(),
            red: SideStats {
                warnings: 0,
                remarks: 1,
            },
            blue: SideStats::default(),
            tally: VoteTally { red, blue, tie },
        },
    }
}

/// Equal absences, a tied score, a tied extra bout, then a forfeit in the second extra bout.
fn team_bracket() -> (Division, Bracket) {
    team_bracket_in(2, 100)
}

fn team_bracket_in(division_id: i64, base: i64) -> (Division, Bracket) {
    let (mut b, numbers, _) = draw(&draw_entrants_from(base, 2), DrawMode::Spread, 7).unwrap();
    b.start_team_match(FINAL, Some(Side::Red), Some(Side::Blue), 1, 1, 5)
        .unwrap();
    b.record_team_bout(FINAL, voted(1, 3, 1, 0)).unwrap();
    b.record_team_bout(
        FINAL,
        TeamBout {
            seq: 2,
            red_fighter: None,
            blue_fighter: Some(EntryId(202)),
            result: TeamBoutResult::Forfeit {
                loser: Side::Red,
                reason: ForfeitReason::Injured,
            },
        },
    )
    .unwrap();
    b.record_team_bout(FINAL, voted(3, 1, 3, 0)).unwrap();
    b.record_team_bout(FINAL, voted(4, 0, 4, 0)).unwrap();
    b.record_team_bout(FINAL, voted(5, 0, 4, 0)).unwrap();
    let tied = TeamExtraResult::Votes {
        judges: Vec::new(),
        red: SideStats::default(),
        blue: SideStats {
            warnings: 1,
            remarks: 0,
        },
        tally: VoteTally {
            red: 1,
            blue: 1,
            tie: 2,
        },
    };
    let extra = |seq, result| TeamExtraBout {
        seq,
        red_fighter: EntryId(101),
        blue_fighter: EntryId(201),
        result,
    };
    b.record_team_extra(FINAL, extra(5, tied)).unwrap();
    b.record_team_extra(
        FINAL,
        extra(
            6,
            TeamExtraResult::Forfeit {
                loser: Side::Blue,
                reason: ForfeitReason::ThreeWarnings,
            },
        ),
    )
    .unwrap();
    let mut d = drawn_division(
        division_id,
        Discipline::Sparring(SparringVariant::Standard),
        &numbers,
    );
    d.mode = Mode::Team;
    for entrant in &mut d.entrants {
        entrant.participant = Participant::Team(TeamId(entrant.id.0));
    }
    (d, b)
}

fn scored_format() -> ScoredFormat {
    ScoredFormat {
        strikes: 2,
        strike_names: vec!["Йоп-чаги".to_string(), "Долльо-чаги".to_string()],
    }
}

/// Four entrants in random order, two tied on top, Refused and Void strikes, two re-rounds.
fn scored_fixture() -> (Division, ScoredList) {
    let ids: Vec<DivisionEntryId> = (1..=4).map(e).collect();
    let mut l = ScoredList::new(scored_format(), TiedThird::Reround, &ids, 11);
    for (id, first, second) in [
        (1, StrikeResult::Points(5), StrikeResult::Points(5)),
        (2, StrikeResult::Points(10), StrikeResult::Refused),
        (3, StrikeResult::Void, StrikeResult::Points(4)),
        (4, StrikeResult::Points(1), StrikeResult::Refused),
    ] {
        l.set_strike(e(id), 1, 1, first).unwrap();
        l.set_strike(e(id), 1, 2, second).unwrap();
    }
    let round = l
        .open_reround(1, ReroundBasis::DrawnStrike(2), Some(3))
        .unwrap();
    l.set_strike(e(1), round, 1, StrikeResult::Points(2))
        .unwrap();
    l.set_strike(e(2), round, 1, StrikeResult::Points(2))
        .unwrap();
    let round = l
        .open_reround(1, ReroundBasis::ChairChoice(Limb::Foot), None)
        .unwrap();
    l.set_strike(e(1), round, 1, StrikeResult::Points(3))
        .unwrap();
    l.withdraw(e(4)).unwrap();
    let mut d = division(3, Discipline::Breaking, 0);
    d.entrants = ids
        .iter()
        .map(|&id| DivisionEntry {
            id,
            participant: Participant::Athlete(EntryId(id.0)),
            draw_number: None,
        })
        .collect();
    d.scored_format = Some(scored_format());
    d.qual = None;
    d.weight = None;
    d.round_rules = None;
    (d, l)
}

fn delegations() -> Vec<Delegation> {
    (1..=3)
        .map(|i| Delegation {
            id: DelegationId(i),
            name: format!("Сборная {i}"),
            affiliation: Affiliation {
                federation: String::new(),
                district: "ПФО".to_string(),
                region: format!("Область {i}"),
                department: String::new(),
                club: format!("Клуб {i}"),
                city: "Город".to_string(),
                coach: "Иванов И.И., Петров П.П.".to_string(),
            },
        })
        .collect()
}

fn entry(i: i64) -> AthleteEntry {
    AthleteEntry {
        id: EntryId(i),
        delegation_id: DelegationId(i % 3 + 1),
        full_name: format!("Участник Номер {i}"),
        sex: if i % 2 == 0 { Sex::Male } else { Sex::Female },
        birth_date: Some(date(2010, 2, 28)),
        sport_rank: None,
        tech_qual: Qualification::gup(5),
        tul_qual: None,
        weight: Some(Weight::kg(40)),
        weight_text: "40".to_string(),
        affiliation: Affiliation::default(),
        is_judge: false,
        document: None,
        source_file: None,
        disciplines: BTreeSet::from([Discipline::Tul]),
    }
}

fn entries() -> Vec<AthleteEntry> {
    let mut list: Vec<AthleteEntry> = (1..=20).map(entry).collect();
    let first = &mut list[0];
    first.full_name = "Ёлкина-Петрова  Анна ".to_string();
    first.weight = Some(Weight::grams(47_500));
    first.weight_text = "47,5".to_string();
    first.tul_qual = Qualification::dan(2);
    first.birth_date = None;
    first.sport_rank = Some("КМС".to_string());
    first.document = Some(AthleteDocument::Pending);
    first.source_file = Some(LdjFileId(9));
    first.is_judge = true;
    first.affiliation.coach = "Сидоров С.С.".to_string();
    list[1].document = Some(AthleteDocument::Numbered("RU-00-000000".to_string()));
    list[1].sport_rank = Some(String::new());
    list[2].tech_qual = None;
    list[2].weight = None;
    list
}

fn teams() -> Vec<Team> {
    vec![
        Team {
            id: TeamId(1),
            delegation_id: DelegationId(1),
            mode: Mode::Team,
            name: "Команда".to_string(),
            sex: Some(Sex::Male),
            age: Some(AgeRange { from: 14, to: None }),
            qual: Some(QualRange {
                from: None,
                to: None,
            }),
            disciplines: BTreeSet::from([
                Discipline::Sparring(SparringVariant::Standard),
                Discipline::Tul,
            ]),
            // Not in entry order: the captain goes first.
            members: [(4, true, false), (2, false, false), (6, false, true)]
                .map(|(id, is_captain, is_reserve)| TeamMember {
                    entry_id: EntryId(id),
                    is_captain,
                    is_reserve,
                })
                .to_vec(),
            affiliation: Affiliation {
                federation: String::new(),
                club: "Клуб 1".to_string(),
                ..Affiliation::default()
            },
        },
        Team {
            id: TeamId(2),
            delegation_id: DelegationId(2),
            mode: Mode::Pair,
            name: "Пара".to_string(),
            sex: None,
            age: None,
            qual: None,
            disciplines: BTreeSet::from([Discipline::Traditional]),
            members: vec![
                TeamMember {
                    entry_id: EntryId(5),
                    is_captain: true,
                    is_reserve: false,
                },
                TeamMember {
                    entry_id: EntryId(7),
                    is_captain: false,
                    is_reserve: false,
                },
            ],
            affiliation: Affiliation::default(),
        },
    ]
}

#[test]
fn fresh_db_is_wal_and_versioned() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    let mode: String = Connection::open(&path)
        .unwrap()
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    // foreign_keys belongs to the connection: `store::tests` reads the pragma from the store's own;
    // here enforcement shows through a child row with no parent.
    store.save_delegations(&delegations()).unwrap();
    let mut orphan = entry(1);
    orphan.delegation_id = DelegationId(99);
    assert!(store.save_entries(&[orphan]).is_err());
    assert_eq!(store.load_entries().unwrap(), vec![]);
    drop(store);

    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(reopened.load_delegations().unwrap(), delegations());
}

#[test]
fn public_category_codes_are_text_unique_and_federations_roundtrip() {
    let mut store = mem();
    let mut affiliations = delegations();
    affiliations[0].affiliation.federation = "National federation".into();
    store.save_delegations(&affiliations).unwrap();
    let mut athlete = entry(1);
    athlete.affiliation.federation = "Regional federation".into();
    store.save_entries(&[athlete.clone()]).unwrap();
    assert_eq!(
        store.load_delegations().unwrap()[0].affiliation.federation,
        "National federation"
    );
    assert_eq!(
        store.load_entries().unwrap()[0].affiliation.federation,
        "Regional federation"
    );
    let mut first = division(1, Discipline::Tul, 0);
    first.source_category = None;
    first.code = Some("10101".into());
    store.save_division(&first, None, None).unwrap();
    assert_eq!(store.load_division(first.id).unwrap().0, first);
    let mut other = first.clone();
    other.id = DivisionId(2);
    assert!(store.save_division(&other, None, None).is_err());
    for code in ["10001", "10100", "00101", "1010", "abcde"] {
        other.code = Some(code.into());
        assert!(store.save_division(&other, None, None).is_err());
    }
    other.code = Some("20101".into());
    store.save_division(&other, None, None).unwrap();
}

#[test]
fn newer_schema_is_refused() {
    let (_dir, path) = temp_db();
    drop(Store::open(&path).unwrap());
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 999)
        .unwrap();
    assert!(matches!(
        Store::open(&path).unwrap_err(),
        StoreError::NewerSchema {
            found: 999,
            supported: SCHEMA_VERSION
        }
    ));
}

#[test]
fn settings_round_trip_with_every_rule_setting() {
    let settings = TournamentSettings {
        name: "Первенство «Ноябрь»".to_string(),
        place: "Город  Н-ск".to_string(),
        start_date: date(2026, 11, 14),
        end_date: date(2026, 11, 16),
        status: TournamentStatus::YouthChampionship,
        age_rule: AgeRule::ItfMinusOne,
        scheme_id: SchemeId(3256),
        separation: SeparationLevel::Department,
        draw_mode: DrawMode::Legacy,
        standings: StandingsSettings {
            order: StandingsOrder::Points,
            points: vec![
                PlacePoints {
                    place: 2,
                    points: 7,
                },
                PlacePoints {
                    place: 1,
                    points: 10,
                },
            ],
            medal_min_entrants: 3,
            level: SeparationLevel::Coach,
            count_festival_medals: true,
        },
        team_absent_penalty: 7,
        weigh_in_tolerance: Weight::grams(300),
        weight_transfer: WeightTransferRule::Forbidden,
        fl_remark_deduction: FlRemarkDeduction::Once,
        tied_third: TiedThird::Reround,
        power_events: vec![Discipline::Breaking, Discipline::ChildPower],
        power_format: ScoredFormat::five_strikes(),
    };
    let mut store = mem();
    assert!(matches!(
        store.load_settings().unwrap_err(),
        StoreError::NotFound(_)
    ));
    store.save_settings(&settings).unwrap();
    assert_eq!(store.load_settings().unwrap(), settings);

    let changed = TournamentSettings {
        power_events: vec![Discipline::ChildPower, Discipline::Breaking],
        ..TournamentSettings::default()
    };
    store.save_settings(&changed).unwrap();
    assert_eq!(store.load_settings().unwrap(), changed);
}

#[test]
fn report_officials_survive_reopening_without_a_schema_upgrade() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    store.save_settings(&TournamentSettings::default()).unwrap();
    let old = Store::open_read_only(&path).unwrap();
    assert_eq!(
        old.load_report_officials().unwrap(),
        ReportOfficials::default()
    );
    assert!(!old.load_results_snapshot().unwrap().officials.is_complete());
    drop(old);

    let previous = ReportOfficials {
        chief_judge: "Иванов Иван Иванович".into(),
        chief_secretary: "Петров Пётр Петрович".into(),
    };
    store.save_report_officials(&previous).unwrap();
    store
        .save_report_officials(&ReportOfficials {
            chief_judge: "  Сидоров Сергей Сергеевич  ".into(),
            chief_secretary: previous.chief_secretary.clone(),
        })
        .unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    drop(store);

    let reopened = Store::open_read_only(&path).unwrap();
    let expected = ReportOfficials {
        chief_judge: "Сидоров Сергей Сергеевич".into(),
        chief_secretary: previous.chief_secretary,
    };
    assert!(expected.is_complete());
    assert_eq!(reopened.load_report_officials().unwrap(), expected);
    assert_eq!(
        reopened.load_results_snapshot().unwrap().officials,
        expected
    );
}

#[test]
fn settings_that_do_not_validate_are_refused_in_words() {
    let mut store = mem();
    let good = TournamentSettings::default();
    store.save_settings(&good).unwrap();

    let twice = TournamentSettings {
        power_events: vec![Discipline::Breaking, Discipline::Breaking],
        ..good.clone()
    };
    assert!(matches!(
        store.save_settings(&twice),
        Err(StoreError::Tournament(
            TournamentError::DuplicatePowerEvent(Discipline::Breaking)
        ))
    ));

    let mut points = good.clone();
    let row = |place, points| PlacePoints { place, points };
    points.standings.points = vec![row(1, 5), row(1, 3)];
    assert!(matches!(
        store.save_settings(&points),
        Err(StoreError::Tournament(
            TournamentError::DuplicatePointsPlace(1)
        ))
    ));
    assert_eq!(store.load_settings().unwrap(), good);
}

#[test]
fn settings_scheme_entries_teams_round_trip() {
    let tsv = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../legacy/reference-data/twdages.tsv");
    let text = legacy_tsv::read_cp1251_or_utf8(&tsv).unwrap();
    let scheme = legacy_tsv::scheme_from_nodes(&legacy_tsv::parse_nodes(&text), 3256);
    assert_eq!(scheme.age_groups.len(), 30);

    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    store.save_settings(&TournamentSettings::default()).unwrap();
    store.save_scheme(&scheme).unwrap();
    store.save_delegations(&delegations()).unwrap();
    store.save_entries(&entries()).unwrap();
    store.save_teams(&teams()).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.load_settings().unwrap(),
        TournamentSettings::default()
    );
    assert_eq!(store.load_scheme(SchemeId(3256)).unwrap(), scheme);
    assert_eq!(store.load_delegations().unwrap(), delegations());
    assert_eq!(store.load_entries().unwrap(), entries());
    assert_eq!(store.load_teams().unwrap(), teams());
    assert_eq!(
        store.load_entries().unwrap()[0].full_name.as_bytes(),
        "Ёлкина-Петрова  Анна ".as_bytes()
    );
    assert!(matches!(
        store.load_scheme(SchemeId(1)).unwrap_err(),
        StoreError::NotFound(_)
    ));
}

#[test]
fn every_discipline_round_trips() {
    let categories: Vec<Category> = (1i64..)
        .zip(ALL_DISCIPLINES)
        .map(|(id, (discipline, _))| {
            let mut c = Category::new(
                CategoryId(id),
                discipline,
                QualRange {
                    from: Qualification::from_index(0),
                    to: None,
                },
                None,
                u32::try_from(10 - id).unwrap(),
            );
            if discipline == Discipline::Tul {
                c.tul_format = TulFormat::Festival;
            }
            c.tuls_per_meeting = TulsPerMeeting::Two;
            c.reporting = Reporting::NonReporting;
            c.scored_format = discipline.is_scored().then(scored_format);
            c.power_event = discipline.is_power().then_some(id % 2 == 0);
            c
        })
        .collect();
    let scheme = CategoryScheme {
        id: SchemeId(5),
        name: "Схема".to_string(),
        age_groups: vec![AgeGroup {
            id: AgeGroupId(2),
            mode: Mode::Pair,
            name: "12-13".to_string(),
            sex: Sex::Female,
            age: AgeRange {
                from: 12,
                to: Some(13),
            },
            round_rules: None,
            seq: 1,
            categories,
        }],
    };
    let mut athlete = entry(1);
    athlete.disciplines = ALL_DISCIPLINES.iter().map(|(d, _)| *d).collect();

    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    store.save_scheme(&scheme).unwrap();
    store.save_delegations(&delegations()).unwrap();
    store.save_entries(std::slice::from_ref(&athlete)).unwrap();
    assert_eq!(store.load_scheme(SchemeId(5)).unwrap(), scheme);
    assert_eq!(store.load_entries().unwrap(), vec![athlete]);

    let other = Connection::open(&path).unwrap();
    for (_, text) in ALL_DISCIPLINES {
        let found: i64 = other
            .query_row(
                "SELECT count(*) FROM entry_discipline WHERE discipline = ?1",
                [text],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(found, 1, "{text}");
    }
}

#[test]
fn store_never_mentions_match_key() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in std::fs::read_dir(src).unwrap() {
        let path = file.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("MatchKey"), "{}", path.display());
    }
}

#[test]
fn division_bracket_round_trip_after_results() {
    let (d, b) = played_bracket();
    assert!(b.third_place.is_some());
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    let (loaded_d, loaded_b, loaded_s) = store.load_division(d.id).unwrap();
    assert_eq!(loaded_d, d);
    let loaded_b = loaded_b.unwrap();
    assert_eq!(loaded_b, b);
    assert_eq!(places(&loaded_b), places(&b));
    assert_eq!(loaded_s, None);
    assert!(loaded_b.bouts.iter().all(|(k, v)| *k == v.key));
    assert_eq!(store.list_divisions().unwrap(), vec![d.id]);
    assert!(matches!(
        store.load_division(DivisionId(77)).unwrap_err(),
        StoreError::NotFound(_)
    ));
}

#[test]
fn bout_numbers_are_stored_as_they_are() {
    let (d, mut b) = played_bracket();
    let key = *b.bouts.keys().next().unwrap();
    b.bouts.get_mut(&key).unwrap().number = 77;
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    let loaded = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(loaded.bouts[&key].number, 77);
    assert_eq!(loaded, b);
}

#[test]
fn v5_division_is_readable_without_migration_and_upgrades_with_no_stage_rule() {
    let (_dir, path) = temp_db();
    let (b, numbers, _) = draw(&draw_entrants(4), DrawMode::Spread, 3).unwrap();
    let d = drawn_division(4, Discipline::Tul, &numbers);
    Store::open(&path)
        .unwrap()
        .save_division(&d, Some(&b), None)
        .unwrap();
    // Reconstruct the previous schema with an existing draw and roster.
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "ALTER TABLE division DROP COLUMN stage_format_json; PRAGMA user_version = 5;",
        )
        .unwrap();
    let preview = Store::open_read_only(&path).unwrap();
    assert_eq!(
        preview.load_division(d.id).unwrap(),
        (d.clone(), Some(b.clone()), None)
    );
    assert_eq!(preview.schema_version().unwrap(), 5);
    drop(preview);
    let upgraded = Store::open(&path).unwrap();
    assert_eq!(upgraded.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(upgraded.load_division(d.id).unwrap(), (d, Some(b), None));
}

#[test]
fn power_meter_count_preserves_order_and_rejects_started_lists() {
    let (_dir, path) = temp_db();
    let (mut d, _) = scored_fixture();
    d.discipline = Discipline::PowerMeter;
    d.format = DivisionFormat::ScoredList;
    let mut list = ScoredList::from_order(
        scored_format(),
        TiedThird::Reround,
        &[e(4), e(2), e(1), e(3)],
    );
    let mut store = Store::open(&path).unwrap();
    store.save_division(&d, None, Some(&list)).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE secretary_document (id INTEGER PRIMARY KEY, json TEXT);
             INSERT INTO secretary_document VALUES (1, '{}');",
        )
        .unwrap();
    let one = ScoredFormat {
        strikes: 1,
        strike_names: vec![],
    };
    d.scored_format = Some(one.clone());
    store
        .save_bout_formats_with_secretary_document(std::slice::from_ref(&d), "[1]")
        .unwrap();
    list.format = one;
    assert_eq!(
        store.load_division(d.id).unwrap(),
        (d.clone(), None, Some(list.clone()))
    );
    list.set_strike(e(4), 1, 1, StrikeResult::Points(0))
        .unwrap();
    store.save_division(&d, None, Some(&list)).unwrap();
    let mut changed = d.clone();
    changed.scored_format = Some(scored_format());
    assert!(matches!(
        store.save_bout_formats_with_secretary_document(&[changed], "[2]"),
        Err(StoreError::DivisionAlreadyStarted)
    ));
    assert_eq!(store.load_division(d.id).unwrap(), (d, None, Some(list)));
    let json: String = Connection::open(&path)
        .unwrap()
        .query_row("SELECT json FROM secretary_document", [], |row| row.get(0))
        .unwrap();
    assert_eq!(json, "[1]");
}

#[test]
fn stage_format_survives_both_write_paths_and_can_be_cleared() {
    let (_dir, path) = temp_db();
    let (b, numbers, _) = draw(&draw_entrants(4), DrawMode::Spread, 3).unwrap();
    let mut d = drawn_division(4, Discipline::Sparring(SparringVariant::Standard), &numbers);
    let rule = StageFormat::Sparring {
        from: StageFrom::AfterRounds,
        count: 1,
        rounds: 2,
        round_seconds: 90,
    };
    let final_rule = StageFormat::Sparring {
        from: StageFrom::AfterRounds,
        count: 2,
        rounds: 2,
        round_seconds: 120,
    };
    let single = StageSchedule::new(vec![rule]).unwrap();
    let multiple = StageSchedule::new(vec![rule, final_rule]).unwrap();
    let mut store = Store::open(&path).unwrap();
    store.save_division(&d, Some(&b), None).unwrap();
    drop(store);
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE secretary_document (id INTEGER PRIMARY KEY, json TEXT);
         INSERT INTO secretary_document VALUES (1, '{}');",
        )
        .unwrap();
    for (partial, stage) in [
        (true, Some(single.clone())),
        (false, Some(multiple.clone())),
        (true, Some(single)),
        (false, None),
        (true, Some(multiple)),
        (true, None),
    ] {
        d.stage_format = stage;
        let mut store = Store::open(&path).unwrap();
        if partial {
            store
                .save_bout_formats_with_secretary_document(std::slice::from_ref(&d), "{}")
                .unwrap();
        } else {
            store.save_division(&d, Some(&b), None).unwrap();
        }
        drop(store);
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.schema_version().unwrap(), 6);
        let json: Option<String> = Connection::open(&path)
            .unwrap()
            .query_row(
                "SELECT stage_format_json FROM division WHERE id = ?1",
                [d.id.0],
                |row| row.get(0),
            )
            .unwrap();
        match d.stage_format.as_ref() {
            Some(schedule) if schedule.is_multiple() => {
                assert_eq!(
                    serde_json::from_str::<Vec<StageFormat>>(&json.unwrap()).unwrap(),
                    vec![rule, final_rule]
                );
            }
            Some(_) => assert_eq!(
                serde_json::from_str::<StageFormat>(&json.unwrap()).unwrap(),
                rule
            ),
            None => assert_eq!(json, None),
        }
        assert_eq!(
            reopened.load_division(d.id).unwrap(),
            (d.clone(), Some(b.clone()), None)
        );
    }
    corrupted(&path, "UPDATE division SET stage_format_json = 'bogus'");
    assert!(matches!(
        Store::open(&path).unwrap().load_division(d.id),
        Err(StoreError::Corrupt(_))
    ));
}

#[test]
fn stage_tul_count_is_the_default_but_local_bout_changes_win() {
    for local_override in [false, true] {
        let (mut b, numbers, _) = draw(&draw_entrants(2), DrawMode::Spread, 3).unwrap();
        let mut d = drawn_division(4, Discipline::Tul, &numbers);
        d.stage_format = Some(
            StageSchedule::new(vec![StageFormat::Tul {
                from: StageFrom::LastRounds,
                count: 1,
                tuls: TulsPerMeeting::Two,
            }])
            .unwrap(),
        );
        if local_override {
            b.change_tul_count(
                TulCountScope::Bout(FINAL),
                TulsPerMeeting::One,
                Timestamp {
                    date: date(2026, 11, 14),
                    time: TimeOfDay::new(9, 5).unwrap(),
                },
                "Secretary".into(),
                "Short final".into(),
            )
            .unwrap();
        }
        let mut store = mem();
        store.save_division(&d, Some(&b), None).unwrap();
        let first = tul_pass(TulPassKind::Regular, "Чон-Джи", 50, 20);
        let status = store.record_tul_pass(d.id, FINAL, 1, first).unwrap();
        if local_override {
            assert!(matches!(
                status,
                TulMeetingStatus::Decided {
                    side: Side::Red,
                    ..
                }
            ));
        } else {
            assert_eq!(
                status,
                TulMeetingStatus::InProgress {
                    performed: 1,
                    required: 2
                }
            );
        }
    }
}

#[test]
fn tul_passes_round_trip_with_names_and_parts() {
    let (b, numbers, _) = draw(&draw_entrants(2), DrawMode::Spread, 3).unwrap();
    let mut d = drawn_division(4, Discipline::Tul, &numbers);
    d.tuls_per_meeting = TulsPerMeeting::Two;
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();

    let first = tul_pass(TulPassKind::Regular, "Чон-Джи", 40, 40);
    let status = store
        .record_tul_pass(d.id, FINAL, 1, first.clone())
        .unwrap();
    assert_eq!(
        status,
        TulMeetingStatus::InProgress {
            performed: 1,
            required: 2
        }
    );
    let second = tul_pass(TulPassKind::Regular, "Дан-Гун", 30, 30);
    let status = store
        .record_tul_pass(d.id, FINAL, 2, second.clone())
        .unwrap();
    assert!(matches!(status, TulMeetingStatus::Tied { .. }));
    let tie = tul_pass(TulPassKind::TieBreak, "До-Сан", 50, 20);
    let status = store.record_tul_pass(d.id, FINAL, 3, tie.clone()).unwrap();
    assert!(matches!(
        status,
        TulMeetingStatus::Decided {
            side: Side::Red,
            ..
        }
    ));

    let mut expected = b.clone();
    for (seq, pass) in [(1, first), (2, second), (3, tie)] {
        expected
            .record_tul_pass(FINAL, seq, pass, TulsPerMeeting::Two)
            .unwrap();
    }
    let loaded = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(loaded, expected);
    assert_eq!(
        loaded.bout(FINAL).unwrap().tuls_required,
        Some(TulsPerMeeting::Two)
    );
}

#[test]
fn store_refuses_a_tul_pass_as_a_plain_attempt() {
    let (b, numbers, _) = draw(&draw_entrants(2), DrawMode::Spread, 3).unwrap();
    let d = drawn_division(4, Discipline::Tul, &numbers);
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    let attempt = Attempt {
        seq: 1,
        scores: AttemptScores::Tul(tul_pass(TulPassKind::Regular, "Чон-Джи", 40, 40)),
        outcome: AttemptOutcome::Continues,
        duration_seconds: None,
    };
    assert!(matches!(
        store.record_attempt(d.id, FINAL, attempt).unwrap_err(),
        StoreError::Domain(BracketError::TulPassNeedsMeeting(FINAL))
    ));
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);
}

#[test]
fn tul_changes_and_plans_round_trip() {
    let (mut b, numbers, _) = draw(&draw_entrants(4), DrawMode::Spread, 3).unwrap();
    let at = Timestamp {
        date: date(2026, 11, 14),
        time: TimeOfDay::new(9, 5).unwrap(),
    };
    let semi = BoutKey::Main { round: 2, pair: 1 };
    for (scope, count) in [
        (TulCountScope::Division, TulsPerMeeting::Two),
        (TulCountScope::Round(2), TulsPerMeeting::One),
        (TulCountScope::Bout(semi), TulsPerMeeting::Two),
    ] {
        b.change_tul_count(
            scope,
            count,
            at,
            "Главный  секретарь".to_string(),
            "по решению ГСК ".to_string(),
        )
        .unwrap();
    }
    for (pass_no, selection) in [
        (2, TulSelection::Manual),
        (1, TulSelection::Drawn { seed: u64::MAX }),
    ] {
        b.plan_tul(
            semi,
            PlannedTul {
                pass_no,
                tul: TulName("Юл-Гок".to_string()),
                selection,
            },
        )
        .unwrap();
    }
    assert_eq!(b.tul_changes.len(), 3);
    assert_eq!(b.bout(semi).unwrap().planned_tuls.len(), 2);
    let d = drawn_division(4, Discipline::Tul, &numbers);
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);
}

#[test]
fn festival_round_trip_keeps_the_stored_roots() {
    let (mut b, numbers, _) = draw_festival(&draw_entrants(10), 5).unwrap();
    let layout = b.festival.as_mut().unwrap();
    layout.roots.reverse();
    let roots = layout.roots.clone();
    let mut d = drawn_division(6, Discipline::Tul, &numbers);
    d.tul_format = TulFormat::Festival;
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    let (loaded_d, loaded_b, _) = store.load_division(d.id).unwrap();
    assert_eq!(loaded_d.tul_format, TulFormat::Festival);
    let loaded_b = loaded_b.unwrap();
    assert_eq!(loaded_b.festival.as_ref().unwrap().roots, roots);
    assert_eq!(loaded_b, b);
}

#[test]
fn withdraw_methods_round_trip_on_main_and_third_place_slots() {
    let (mut b, numbers, _) = draw(&draw_entrants(8), DrawMode::Spread, 1).unwrap();
    b.set_third_place_match(true).unwrap();
    // A round-3 winner withdraws before the other pair of its semifinal is played.
    b.decide(
        BoutKey::Main { round: 3, pair: 0 },
        Side::Red,
        WinMethod::FirstTechnique,
    )
    .unwrap();
    let semifinalist = b
        .slot(SlotRef {
            round: 2,
            position: 0,
        })
        .unwrap()
        .entrant
        .unwrap();
    b.withdraw_entrant(semifinalist, WinMethod::OpponentDisqualified)
        .unwrap();
    assert_eq!(
        b.withdraw_methods.get(&semifinalist),
        Some(&WinMethod::OpponentDisqualified)
    );
    let mut d = drawn_division(7, Discipline::Tul, &numbers);
    d.third_place_match = true;
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);

    let (mut b, numbers, _) = draw(&draw_entrants(4), DrawMode::Spread, 1).unwrap();
    b.set_third_place_match(true).unwrap();
    let semi = BoutKey::Main { round: 2, pair: 0 };
    b.decide(semi, Side::Red, WinMethod::FirstTechnique)
        .unwrap();
    let loser = b.bout_entrants(semi).unwrap().1.unwrap();
    b.withdraw_entrant(loser, WinMethod::OpponentRemovedAtWeighIn)
        .unwrap();
    assert_eq!(
        b.third_place.as_ref().unwrap()[0].outcome,
        Outcome::Withdrawn
    );
    assert_eq!(
        b.withdraw_methods.get(&loser),
        Some(&WinMethod::OpponentRemovedAtWeighIn)
    );
    let d = drawn_division(8, Discipline::Tul, &numbers);
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);
}

#[test]
fn a_withdraw_method_with_no_withdrawn_slot_is_refused() {
    let (mut b, numbers, _) = draw(&draw_entrants(4), DrawMode::Spread, 1).unwrap();
    b.withdraw_methods
        .insert(e(1), WinMethod::OpponentDisqualified);
    let d = drawn_division(9, Discipline::Tul, &numbers);
    let mut store = mem();
    assert!(matches!(
        store.save_division(&d, Some(&b), None).unwrap_err(),
        StoreError::Corrupt(_)
    ));
    assert_eq!(store.list_divisions().unwrap(), vec![]);
}

#[test]
fn a_late_entrant_beats_a_withdrawn_bye_holder_and_the_division_saves() {
    // Entrant 2 holds the bye of this draw; its walkover copy is withdrawn with the method kept.
    let (mut b, numbers, _) = draw(&draw_entrants(3), DrawMode::Spread, 3785).unwrap();
    let mut d = drawn_division(13, Discipline::Tul, &numbers);
    let semi = BoutKey::Main { round: 2, pair: 1 };
    b.withdraw_entrant(e(2), WinMethod::OpponentRemovedAtWeighIn)
        .unwrap();
    assert!(b.withdraw_methods.contains_key(&e(2)));
    let late = Participant::Athlete(EntryId(4));
    assert_eq!(
        add_late_entrant(&mut d, &mut b, late, e(4)).unwrap().round,
        2
    );

    assert!(!b.pending_bouts().contains(&semi));
    let bout = b.bout(semi).unwrap();
    let late_side = if b.bout_entrants(semi).unwrap().0 == Some(e(4)) {
        Side::Red
    } else {
        Side::Blue
    };
    assert_eq!(bout.winner, Some(late_side));
    assert_eq!(
        bout.attempts.last().unwrap().outcome,
        AttemptOutcome::Winner {
            side: late_side,
            method: WinMethod::OpponentRemovedAtWeighIn
        }
    );
    assert!(b.withdraw_methods.is_empty());
    assert_eq!(places(&b).get(&e(2)), Some(&Place::Withdrawn));

    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);

    // The rest of the bracket plays on through the store.
    let other_semi = b.pending_bouts()[0];
    b.record_attempt(other_semi, red_wins(1, WinMethod::FirstTechnique))
        .unwrap();
    store
        .record_attempt(d.id, other_semi, red_wins(1, WinMethod::FirstTechnique))
        .unwrap();
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);
}

#[test]
fn a_bracket_grown_by_a_late_entrant_round_trips_and_plays_on() {
    let (mut b, numbers, _) = draw(&draw_entrants(8), DrawMode::Spread, 3).unwrap();
    let mut d = drawn_division(15, Discipline::Tul, &numbers);
    let first = BoutKey::Main { round: 3, pair: 0 };
    b.record_attempt(first, red_wins(1, WinMethod::FirstTechnique))
        .unwrap();
    let late = Participant::Athlete(EntryId(9));
    let slot = add_late_entrant(&mut d, &mut b, late, e(9)).unwrap();
    assert_eq!(slot.round, 4);
    assert_eq!(b.depth, 4);

    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);

    let preliminary = BoutKey::Main {
        round: 4,
        pair: slot.position / 2,
    };
    b.record_attempt(preliminary, red_wins(1, WinMethod::FirstTechnique))
        .unwrap();
    store
        .record_attempt(d.id, preliminary, red_wins(1, WinMethod::FirstTechnique))
        .unwrap();
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);
}

#[test]
fn a_festival_with_a_part_of_five_round_trips() {
    let (mut b, numbers, _) = draw_festival(&draw_entrants(4), 3).unwrap();
    let mut d = drawn_division(16, Discipline::Tul, &numbers);
    let first = b.pending_bouts()[0];
    b.record_attempt(first, red_wins(1, WinMethod::FirstTechnique))
        .unwrap();
    add_late_entrant(&mut d, &mut b, Participant::Athlete(EntryId(5)), e(5)).unwrap();
    assert_eq!(b.festival_parts()[0].entrants.len(), 5);

    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    let back = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(back, b);
    assert_eq!(back.festival_parts(), b.festival_parts());
}

#[test]
fn a_slot_entrant_the_division_does_not_hold_is_refused() {
    let (mut b, numbers, _) = draw(&draw_entrants(3), DrawMode::Spread, 1).unwrap();
    let d = drawn_division(14, Discipline::Tul, &numbers);
    b.add_entrant(e(4)).unwrap();
    let mut store = mem();
    let refused = store.save_division(&d, Some(&b), None).unwrap_err();
    assert!(matches!(&refused, StoreError::Corrupt(_)), "{refused:?}");
    let text = refused.to_string();
    assert!(text.contains("bracket_slot.division_entry_id"), "{text}");
    assert!(!text.contains('4'), "{text}");
    assert_eq!(store.list_divisions().unwrap(), vec![]);

    // The other way round is fine: a removed slot leaves a bracket the division still covers.
    let mut b = draw(&draw_entrants(3), DrawMode::Spread, 1).unwrap().0;
    b.remove_entrant(e(3), false).unwrap();
    store.save_division(&d, Some(&b), None).unwrap();
}

#[test]
fn a_corrected_team_match_keeps_its_snapshot() {
    let (d, mut b) = team_bracket();
    let before = b.bout(FINAL).unwrap().team.clone();
    assert!(before.is_some());
    b.reset_team_match(FINAL).unwrap();
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    let loaded = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(loaded, b);
    let bout = loaded.bout(FINAL).unwrap();
    assert_eq!(bout.team, None);
    assert_eq!(bout.reverted.last().unwrap().cause, RevertCause::Correction);
    assert_eq!(bout.reverted.last().unwrap().team, before);
}

#[test]
fn team_match_round_trip() {
    let (d, b) = team_bracket();
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    let loaded = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(loaded, b);
    let team = loaded.bout(FINAL).unwrap().team.as_ref().unwrap();
    assert_eq!(
        team.score(),
        b.bout(FINAL).unwrap().team.as_ref().unwrap().score()
    );
    assert_eq!(team.extra.len(), 2);
    assert_eq!(team.bouts.len(), 5);
    assert_eq!(team.coin_winner, Some(Side::Red));
    assert_eq!(team.first_out, Some(Side::Blue));
    assert_eq!(
        (team.red_absent, team.blue_absent, team.absent_penalty),
        (1, 1, 5)
    );
    // Ruling P16: the decided match carries its winner attempt.
    assert_eq!(loaded.bout(FINAL).unwrap().attempts.len(), 1);
}

#[test]
fn reverted_history_round_trip() {
    let (mut b, numbers, _) = draw(&draw_entrants(4), DrawMode::Spread, 1).unwrap();
    let semi = BoutKey::Main { round: 2, pair: 0 };
    b.record_attempt(semi, tied_card(1)).unwrap();
    b.record_attempt(semi, red_wins(2, WinMethod::FirstTechnique))
        .unwrap();
    b.decide(
        BoutKey::Main { round: 2, pair: 1 },
        Side::Blue,
        WinMethod::OpponentNoShow,
    )
    .unwrap();
    b.decide(FINAL, Side::Red, WinMethod::ManualEntry).unwrap();
    let reverted = b
        .reopen_bout(semi, RevertCause::Protest(ProtestId(7)))
        .unwrap();
    assert_eq!(reverted.len(), 2);
    let d = drawn_division(10, Discipline::Tul, &numbers);
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    let loaded = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(loaded, b);
    let bout = loaded.bout(semi).unwrap();
    assert_eq!(bout.reverted[0].cause, RevertCause::Protest(ProtestId(7)));
    assert_eq!(bout.reverted[0].attempts.len(), 2);
    assert_eq!(bout.reverted[0].winner, Some(Side::Red));
    assert_eq!(
        loaded.bout(FINAL).unwrap().reverted[0].cause,
        RevertCause::Cascade { from: semi }
    );

    let (d, mut b) = team_bracket();
    b.reopen_bout(FINAL, RevertCause::Protest(ProtestId(8)))
        .unwrap();
    store.save_division(&d, Some(&b), None).unwrap();
    let loaded = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(loaded, b);
    assert!(loaded.bout(FINAL).unwrap().reverted[0].team.is_some());
}

#[test]
fn scored_list_round_trip() {
    let (d, l) = scored_fixture();
    assert_eq!(l.rounds.len(), 3);
    let mut store = mem();
    store.save_division(&d, None, Some(&l)).unwrap();
    let (loaded_d, loaded_b, loaded_l) = store.load_division(d.id).unwrap();
    assert_eq!(loaded_d, d);
    assert_eq!(loaded_b, None);
    let loaded_l = loaded_l.unwrap();
    assert_eq!(loaded_l, l);
    assert_eq!(loaded_l.placings(), l.placings());
    assert_eq!(loaded_l.leaderboard(), l.leaderboard());
    assert_eq!(
        loaded_l.rounds[2].basis,
        Some(ReroundBasis::ChairChoice(Limb::Foot))
    );
    assert_eq!(loaded_l.rounds[1].target_boards, Some(3));
    assert_eq!(loaded_l.rounds[1].contested_place, Some(1));
}

#[test]
fn set_strike_is_transactional() {
    let (d, mut l) = scored_fixture();
    let mut store = mem();
    store.save_division(&d, None, Some(&l)).unwrap();
    store
        .set_strike(d.id, e(2), 1, 1, StrikeResult::Void, None)
        .unwrap();
    l.set_strike(e(2), 1, 1, StrikeResult::Void).unwrap();
    assert_eq!(store.load_division(d.id).unwrap().2.unwrap(), l);
    assert!(matches!(
        store
            .set_strike(d.id, e(4), 1, 1, StrikeResult::Points(1), None)
            .unwrap_err(),
        StoreError::Scored(ScoredError::Withdrawn(_))
    ));
    assert_eq!(store.load_division(d.id).unwrap().2.unwrap(), l);
    assert!(matches!(
        store
            .set_strike(DivisionId(77), e(1), 1, 1, StrikeResult::Void, None)
            .unwrap_err(),
        StoreError::NotFound(_)
    ));
}

#[test]
fn record_attempt_is_transactional() {
    let (d, b) = played_bracket();
    let decided = b
        .bouts
        .iter()
        .find(|(_, bout)| bout.winner.is_some())
        .map(|(k, _)| *k)
        .unwrap();
    let pending = b.pending_bouts()[0];
    let mut store = mem();
    store.save_division(&d, Some(&b), None).unwrap();
    assert!(matches!(
        store
            .record_attempt(d.id, decided, red_wins(9, WinMethod::ManualEntry))
            .unwrap_err(),
        StoreError::Domain(BracketError::AlreadyDecided(_))
    ));
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);

    let mut expected = b.clone();
    expected
        .record_attempt(pending, red_wins(1, WinMethod::FirstTechnique))
        .unwrap();
    assert_eq!(
        store
            .record_attempt(d.id, pending, red_wins(1, WinMethod::FirstTechnique))
            .unwrap(),
        Some(Side::Red)
    );
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), expected);
}

#[test]
fn delete_division_cascades() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    let (d1, b1) = played_bracket();
    let (d2, b2) = team_bracket();
    let (d3, l3) = scored_fixture();
    let (d4, mut b4) = team_bracket_in(4, 500);
    b4.reopen_bout(FINAL, RevertCause::Protest(ProtestId(1)))
        .unwrap();
    b4.change_tul_count(
        TulCountScope::Division,
        TulsPerMeeting::Two,
        Timestamp {
            date: date(2026, 1, 1),
            time: TimeOfDay::new(0, 0).unwrap(),
        },
        String::new(),
        String::new(),
    )
    .unwrap();
    store.save_division(&d1, Some(&b1), None).unwrap();
    store.save_division(&d2, Some(&b2), None).unwrap();
    store.save_division(&d3, None, Some(&l3)).unwrap();
    store.save_division(&d4, Some(&b4), None).unwrap();
    let tables = [
        "division_entry",
        "bracket",
        "bracket_slot",
        "bracket_tul_change",
        "bout",
        "bout_attempt",
        "team_match",
        "team_bout",
        "team_extra_bout",
        "bout_reverted",
        "scored_list",
        "scored_entrant",
        "scored_round",
        "scored_row",
        "scored_strike",
    ];
    for table in tables {
        assert!(count(&path, table) > 0, "{table}");
    }
    for d in [d1.id, d2.id, d3.id, d4.id] {
        store.delete_division(d).unwrap();
    }
    assert_eq!(store.list_divisions().unwrap(), vec![]);
    for table in tables {
        assert_eq!(count(&path, table), 0, "{table}");
    }
    assert!(matches!(
        store.delete_division(d1.id).unwrap_err(),
        StoreError::NotFound(_)
    ));
}

#[test]
fn works_in_cyrillic_path() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("Турнир Ноябрь");
    std::fs::create_dir(&nested).unwrap();
    let path = nested.join("база.db");
    let mut store = Store::open(&path).unwrap();
    store.save_delegations(&delegations()).unwrap();
    drop(store);
    assert!(path.exists());
    assert_eq!(
        Store::open(&path).unwrap().load_delegations().unwrap(),
        delegations()
    );
}

#[test]
fn absent_and_open_ranges_stay_apart() {
    let open_qual = QualRange {
        from: None,
        to: None,
    };
    let open_weight = WeightClass {
        over: None,
        upto: None,
    };
    let mut d = division(11, Discipline::Tul, 3);
    d.qual = Some(open_qual);
    d.weight = Some(open_weight);
    d.age = Some(AgeRange { from: 0, to: None });
    d.name = None;
    d.sex = None;
    d.source_category = None;
    let mut bare = division(12, Discipline::Tul, 0);
    bare.qual = None;
    bare.weight = None;
    bare.age = None;
    bare.round_rules = None;
    let mut store = mem();
    store.save_division(&d, None, None).unwrap();
    store.save_division(&bare, None, None).unwrap();
    assert_eq!(store.load_division(d.id).unwrap().0, d);
    assert_eq!(store.load_division(bare.id).unwrap().0, bare);

    let scheme = CategoryScheme {
        id: SchemeId(1),
        name: String::new(),
        age_groups: vec![AgeGroup {
            id: AgeGroupId(1),
            mode: Mode::Individual,
            name: String::new(),
            sex: Sex::Male,
            age: AgeRange { from: 1, to: None },
            round_rules: None,
            seq: 0,
            categories: vec![
                Category::new(
                    CategoryId(1),
                    Discipline::Tul,
                    open_qual,
                    Some(open_weight),
                    1,
                ),
                Category::new(CategoryId(2), Discipline::Tul, open_qual, None, 2),
            ],
        }],
    };
    store.save_scheme(&scheme).unwrap();
    assert_eq!(store.load_scheme(scheme.id).unwrap(), scheme);
}

#[test]
fn lists_keep_their_order_and_mirror_the_input() {
    let mut store = mem();
    let mut reversed = delegations();
    reversed.reverse();
    store.save_delegations(&reversed).unwrap();
    assert_eq!(store.load_delegations().unwrap(), reversed);

    let mut list = entries();
    list.reverse();
    store.save_entries(&list).unwrap();
    assert_eq!(store.load_entries().unwrap(), list);
    store.save_teams(&teams()).unwrap();

    // Rows absent from the input go, children with them.
    let mut kept_teams = teams();
    kept_teams.remove(1);
    store.save_teams(&kept_teams).unwrap();
    assert_eq!(store.load_teams().unwrap(), kept_teams);
    let kept: Vec<AthleteEntry> = list.into_iter().filter(|x| x.id.0 < 10).collect();
    store.save_entries(&kept).unwrap();
    assert_eq!(store.load_entries().unwrap(), kept);
}

#[test]
fn removing_a_row_others_point_at_is_refused_and_changes_nothing() {
    let mut store = mem();
    store.save_delegations(&delegations()).unwrap();
    store.save_entries(&entries()).unwrap();
    store.save_teams(&teams()).unwrap();

    let without_captain: Vec<AthleteEntry> =
        entries().into_iter().filter(|x| x.id.0 != 4).collect();
    assert!(store.save_entries(&without_captain).is_err());
    assert_eq!(store.load_entries().unwrap(), entries());
    assert_eq!(store.load_teams().unwrap(), teams());

    assert!(store.save_delegations(&delegations()[..1]).is_err());
    assert_eq!(store.load_delegations().unwrap(), delegations());
    assert_eq!(store.load_entries().unwrap(), entries());
}

#[test]
fn save_division_replaces_and_keeps_the_mat() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    let (d, b) = played_bracket();
    store.save_division(&d, Some(&b), None).unwrap();
    let other = Connection::open(&path).unwrap();
    other
        .execute(
            "INSERT INTO mat (id, name, seq) VALUES (3, 'Ковёр 3', 1)",
            [],
        )
        .unwrap();
    other
        .execute("UPDATE division SET mat_id = 3 WHERE id = ?1", [d.id.0])
        .unwrap();
    other.pragma_update(None, "foreign_keys", true).unwrap();
    let mat = |c: &Connection| -> Option<i64> {
        c.query_row("SELECT mat_id FROM division WHERE id = ?1", [d.id.0], |r| {
            r.get(0)
        })
        .unwrap()
    };

    let mut renamed = d.clone();
    renamed.name = Some("Новое имя".to_string());
    renamed.entrants.truncate(2);
    store.save_division(&renamed, None, None).unwrap();
    assert_eq!(mat(&other), Some(3));
    assert_eq!(store.load_division(d.id).unwrap(), (renamed, None, None));
    assert_eq!(count(&path, "bracket_slot"), 0);
    assert_eq!(count(&path, "division_entry"), 2);

    other.execute("DELETE FROM mat WHERE id = 3", []).unwrap();
    assert_eq!(mat(&other), None);
    assert_eq!(store.list_divisions().unwrap(), vec![d.id]);
}

#[test]
fn next_id_checks_the_table_name() {
    let mut store = mem();
    assert_eq!(store.next_id("delegation").unwrap(), 1);
    store.save_delegations(&delegations()).unwrap();
    assert_eq!(store.next_id("delegation").unwrap(), 4);
    for bad in [
        "nope",
        "bout",
        "tournament",
        "delegation; DROP TABLE team",
        "",
    ] {
        assert!(
            matches!(store.next_id(bad).unwrap_err(), StoreError::NotFound(_)),
            "{bad}"
        );
    }
    for table in [
        "category_scheme",
        "age_group",
        "category",
        "mat",
        "athlete_entry",
        "team",
        "division",
        "division_entry",
    ] {
        assert_eq!(store.next_id(table).unwrap(), 1, "{table}");
    }
}

#[test]
fn corrupt_values_give_a_store_error() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    store.save_delegations(&delegations()).unwrap();
    store.save_entries(&entries()).unwrap();
    for bad in ["2025-02-30", "2025-13-01", "yesterday", "2025-1-1", ""] {
        corrupted(
            &path,
            &format!("UPDATE athlete_entry SET birth_date = '{bad}' WHERE id = 2"),
        );
        assert!(
            matches!(store.load_entries().unwrap_err(), StoreError::Corrupt(_)),
            "{bad}"
        );
    }
    corrupted(
        &path,
        "UPDATE athlete_entry SET birth_date = NULL, sex = 'other' WHERE id = 2",
    );
    assert!(matches!(
        store.load_entries().unwrap_err(),
        StoreError::Corrupt(_)
    ));
    corrupted(
        &path,
        "UPDATE athlete_entry SET sex = 'male', tech_qual = 19 WHERE id = 2",
    );
    assert!(matches!(
        store.load_entries().unwrap_err(),
        StoreError::Corrupt(_)
    ));
    corrupted(
        &path,
        "UPDATE athlete_entry SET tech_qual = 1, weight_g = -5 WHERE id = 2",
    );
    assert!(store.load_entries().is_err());

    let (d, b) = played_bracket();
    store.save_division(&d, Some(&b), None).unwrap();
    corrupted(
        &path,
        "UPDATE bout SET \"key\" = '9:x' WHERE \"key\" = (SELECT min(\"key\") FROM bout)",
    );
    assert!(matches!(
        store.load_division(d.id).unwrap_err(),
        StoreError::Corrupt(_)
    ));

    store.save_division(&d, Some(&b), None).unwrap();
    corrupted(&path, "UPDATE bracket SET depth = 200");
    assert!(matches!(
        store.load_division(d.id).unwrap_err(),
        StoreError::Corrupt(_)
    ));

    store.save_division(&d, Some(&b), None).unwrap();
    corrupted(
        &path,
        "UPDATE bracket_slot SET position = 100000 WHERE round = 4 AND position = \
         (SELECT min(position) FROM bracket_slot WHERE round = 4)",
    );
    assert!(matches!(
        store.load_division(d.id).unwrap_err(),
        StoreError::Corrupt(_)
    ));

    store.save_division(&d, Some(&b), None).unwrap();
    corrupted(&path, "UPDATE bout_attempt SET scores_json = '{'");
    assert!(matches!(
        store.load_division(d.id).unwrap_err(),
        StoreError::Corrupt(_)
    ));

    let (mut b, numbers, _) = draw(&draw_entrants(2), DrawMode::Spread, 3).unwrap();
    b.change_tul_count(
        TulCountScope::Division,
        TulsPerMeeting::Two,
        Timestamp {
            date: date(2026, 1, 1),
            time: TimeOfDay::new(23, 59).unwrap(),
        },
        String::new(),
        String::new(),
    )
    .unwrap();
    let d = drawn_division(5, Discipline::Tul, &numbers);
    store.save_division(&d, Some(&b), None).unwrap();
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), b);
    corrupted(
        &path,
        "UPDATE bracket_tul_change SET \"at\" = '2026-01-01T24:00'",
    );
    assert!(matches!(
        store.load_division(d.id).unwrap_err(),
        StoreError::Corrupt(_)
    ));

    store.save_settings(&TournamentSettings::default()).unwrap();
    corrupted(&path, "UPDATE tournament SET start_date = '2026-02-29'");
    assert!(matches!(
        store.load_settings().unwrap_err(),
        StoreError::Corrupt(_)
    ));
}
