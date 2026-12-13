//! Journals and the operations that span several records. Fixtures are invented.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use champ_bout::UnixMillis;
use champ_core::*;
use champ_store::{OutboxItem, Store, StoreError, SCHEMA_VERSION};
use rusqlite::{params, Connection};
use tempfile::TempDir;

const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };
const STANDARD: Discipline = Discipline::Sparring(SparringVariant::Standard);
const PERSON: EntryId = EntryId(1);

const NEW_TABLES: [&str; 14] = [
    "weigh_in",
    "weigh_in_attempt",
    "medical_admission",
    "entry_correction",
    "entry_correction_change",
    "protest",
    "protest_athlete",
    "disqualification",
    "judge",
    "judge_discipline_role",
    "brigade",
    "brigade_member",
    "ldj_file",
    "ldj_row",
];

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

fn date(y: i32, m: u8, d: u8) -> Date {
    Date::new(y, m, d).unwrap()
}

fn ts(hour: u8, minute: u8) -> Timestamp {
    Timestamp {
        date: date(2026, 11, 6),
        time: TimeOfDay::new(hour, minute).unwrap(),
    }
}

fn delegation() -> Delegation {
    Delegation {
        id: DelegationId(1),
        name: "Сборная".to_string(),
        affiliation: Affiliation::default(),
    }
}

fn entry(i: i64) -> AthleteEntry {
    AthleteEntry {
        id: EntryId(i),
        delegation_id: DelegationId(1),
        full_name: format!("Участник Номер {i}"),
        sex: Sex::Female,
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
        disciplines: BTreeSet::from([STANDARD]),
    }
}

/// `people[n]` holds entry id `id * 100 + n + 1` in the division.
fn division(id: i64, discipline: Discipline, people: &[i64]) -> Division {
    Division {
        id: DivisionId(id),
        code: None,
        name: Some(format!("Группа {id}")),
        source_category: None,
        mode: Mode::Individual,
        discipline,
        sex: Some(Sex::Female),
        age: None,
        qual: None,
        weight: None,
        round_rules: None,
        format: Division::format_for(discipline),
        reporting: Reporting::Reporting,
        tuls_per_meeting: TulsPerMeeting::One,
        stage_format: None,
        tul_format: TulFormat::Standard,
        scored_format: None,
        third_place_match: false,
        entrants: (id * 100 + 1..)
            .zip(people)
            .map(|(entrant, person)| DivisionEntry {
                id: DivisionEntryId(entrant),
                participant: Participant::Athlete(EntryId(*person)),
                draw_number: None,
            })
            .collect(),
        seq: u32::try_from(id).unwrap(),
    }
}

/// The entrants of `d`, placed in order at the entry round, with their bouts known.
fn drawn(d: &Division) -> Bracket {
    let entrants: Vec<DrawEntrant> = d
        .entrants
        .iter()
        .map(|entry| DrawEntrant {
            id: entry.id,
            key: None,
            seed: None,
        })
        .collect();
    draw(&entrants, DrawMode::Spread, 7).unwrap().0
}

fn entrant_of(d: &Division, person: EntryId) -> DivisionEntryId {
    d.entrants
        .iter()
        .find(|entry| entry.participant == Participant::Athlete(person))
        .unwrap()
        .id
}

fn side_of(b: &Bracket, key: BoutKey, entrant: DivisionEntryId) -> Side {
    match b.bout_entrants(key).unwrap() {
        (Some(red), _) if red == entrant => Side::Red,
        _ => Side::Blue,
    }
}

fn voted_attempt(seq: u8, side: Side) -> Attempt {
    let judges = vec![
        JudgeTotal { red: 12, blue: 10 },
        JudgeTotal { red: 11, blue: 10 },
        JudgeTotal { red: 12, blue: 11 },
        JudgeTotal { red: 10, blue: 10 },
    ];
    let tally = sparring_tally(
        &judges,
        SideStats::default(),
        SideStats::default(),
        SparringVariant::Standard,
        FlRemarkDeduction::EachTime,
    );
    Attempt {
        seq,
        scores: AttemptScores::Sparring(SparringScores {
            judges,
            red: SideStats::default(),
            blue: SideStats::default(),
            tally,
        }),
        outcome: AttemptOutcome::Winner {
            side,
            method: WinMethod::JudgesVotes,
        },
        duration_seconds: Some(180),
    }
}

fn medical(id: i64, doc_type: MedicalDocType, term_months: Option<u16>) -> MedicalAdmission {
    MedicalAdmission {
        id: MedicalId(id),
        entry_id: EntryId(1),
        doc_type,
        issue_date: date(2026, 1, 31),
        term_months,
        note: "Заключение врача".to_string(),
    }
}

fn correction(id: i64, full_name_after: &str) -> Correction {
    Correction {
        id: CorrectionId(id),
        entry_id: EntryId(1),
        at: ts(9, 5),
        source: CorrectionSource::MandateCommission,
        paid: true,
        requested_by: "Тренер Пётр Тестов".to_string(),
        note: "Опечатка".to_string(),
        changes: vec![
            FieldChange {
                field: EntryField::FullName,
                before: "Семен  Придуманный".to_string(),
                after: full_name_after.to_string(),
            },
            FieldChange {
                field: EntryField::Weight,
                before: String::new(),
                after: "Weight(40500)".to_string(),
            },
        ],
        impact: vec![
            ImpactItem {
                discipline: STANDARD,
                from: Some(DivisionId(3)),
                target: ImpactTarget::Unassigned(UnassignedReason::MissingWeight),
                stage: ImpactStage::BoutsPlayed,
                needs_confirmation: true,
            },
            ImpactItem {
                discipline: Discipline::Tul,
                from: None,
                target: ImpactTarget::NewCategory(CategoryId(8)),
                stage: ImpactStage::NotDrawn,
                needs_confirmation: false,
            },
        ],
    }
}

fn protest(id: i64, division_id: i64, bout: Option<BoutKey>) -> Protest {
    Protest {
        id: ProtestId(id),
        division_id: DivisionId(division_id),
        bout,
        match_ended_at: Some(ts(14, 30)),
        filed_at: ts(14, 40),
        region_or_club: "Клуб Тестовый".to_string(),
        coach_name: "Тренер Пётр Тестов".to_string(),
        athletes: vec![
            ProtestAthlete {
                full_name: "Семён Придуманный".to_string(),
                region_or_club: "Область Ёлочная".to_string(),
            },
            ProtestAthlete {
                full_name: "Артём Вымышленный".to_string(),
                region_or_club: "Клуб Тестовый".to_string(),
            },
        ],
        category_number: "12".to_string(),
        discipline_text: "Спарринг".to_string(),
        dojang: "Додянг 2".to_string(),
        chair_name: "Главный Судья".to_string(),
        content: "Неверный подсчёт очков".to_string(),
        coach_signed: true,
        fee_paid: false,
        ruling: None,
    }
}

fn disqualification(
    id: i64,
    scope: DqScope,
    origin: Option<(DivisionId, BoutKey)>,
) -> Disqualification {
    Disqualification {
        id: DisqualificationId(id),
        participant: PERSON,
        reason: DqReason::InsultedOfficials,
        scope,
        origin,
        at: Some(ts(15, 0)),
        note: "Оскорбление судьи".to_string(),
    }
}

fn judge(id: i64, category: Option<JudgeCategory>) -> Judge {
    Judge {
        id: JudgeId(id),
        full_name: format!("Судья Ёлкин {id}"),
        category,
        category_expires: Some(date(2027, 3, 1)),
        region: "Область".to_string(),
        club: "Клуб".to_string(),
        qual: Qualification::dan(3),
        roles: vec![
            DisciplineRole {
                discipline: Discipline::Tul,
                role: JudgeRole::SideJudge,
            },
            DisciplineRole {
                discipline: STANDARD,
                role: JudgeRole::CentralReferee,
            },
        ],
        assessment: Some("Отлично".to_string()),
    }
}

fn mat(id: i64) -> Mat {
    Mat {
        id: MatId(id),
        name: format!("Татами {id}"),
        seq: u32::try_from(id).unwrap(),
    }
}

fn brigade(id: i64, mat_id: Option<i64>, members: &[(i64, JudgeRole, u8)]) -> Brigade {
    Brigade {
        id: BrigadeId(id),
        name: format!("Бригада {id}"),
        mat_id: mat_id.map(MatId),
        discipline: STANDARD,
        members: members
            .iter()
            .map(|&(judge, role, seat)| BrigadeMember {
                judge_id: JudgeId(judge),
                role,
                seat,
            })
            .collect(),
    }
}

fn ldj_row(row_no: u32, full_name: &str) -> LdjRow {
    LdjRow {
        row_no,
        document: "RU-00-000000".to_string(),
        full_name: full_name.to_string(),
        sex: " ж ".to_string(),
        birth_date: "28.02.2010".to_string(),
        sport_qual: "КМС".to_string(),
        tech_qual: "5 гуп".to_string(),
        weight: "47,5 ".to_string(),
        disciplines: vec![(STANDARD, true), (Discipline::Tul, false)],
        department: "ДЮСШ №1".to_string(),
        club: "Клуб «Ёлка»".to_string(),
        coach: "Сидоров С.С., Пётр".to_string(),
    }
}

/// `user_version` 1 with one delegation and one entry: what an older program leaves behind.
fn version_one_file(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(include_str!("../migrations/0001_initial.sql"))
        .unwrap();
    conn.pragma_update(None, "user_version", 1).unwrap();
    conn.execute(
        "INSERT INTO delegation (id, name, district, region, department, club, city, coach, pos)
         VALUES (1, 'Сборная', '', '', '', '', '', '', 0)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO athlete_entry (id, delegation_id, full_name, sex, weight_text, district,
             region, department, club, city, coach, is_judge, pos)
         VALUES (1, 1, ?1, 'female', '', '', '', '', '', '', '', 0, 0)",
        params!["Ёлкина  Анна "],
    )
    .unwrap();
}

#[test]
fn version_one_file_upgrades_in_place() {
    assert_eq!(SCHEMA_VERSION, 6);
    let (_dir, path) = temp_db();
    version_one_file(&path);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    let entries = store.load_entries().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].full_name, "Ёлкина  Анна ");
    assert_eq!(store.load_weigh_ins().unwrap(), vec![]);
    assert_eq!(store.load_medical().unwrap(), vec![]);
    assert_eq!(store.load_corrections().unwrap(), vec![]);
    assert_eq!(store.load_protests().unwrap(), vec![]);
    assert_eq!(store.load_disqualifications().unwrap(), vec![]);
    assert_eq!(store.load_judges().unwrap(), vec![]);
    assert_eq!(store.load_brigades().unwrap(), vec![]);
    assert_eq!(store.load_ldj_files().unwrap(), vec![]);
    drop(store);
    for table in NEW_TABLES {
        assert_eq!(count(&path, table), 0, "{table}");
    }

    // A second open has nothing left to run.
    let again = Store::open(&path).unwrap();
    assert_eq!(again.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(again.load_entries().unwrap().len(), 1);
}

#[test]
fn version_three_adds_empty_federation_and_category_codes_without_losing_entries() {
    let (_dir, path) = temp_db();
    version_one_file(&path);
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(include_str!("../migrations/0002_mandate_and_judging.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!("../migrations/0003_mat.sql"))
        .unwrap();
    connection.pragma_update(None, "user_version", 3).unwrap();
    drop(connection);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    let entries = store.load_entries().unwrap();
    assert_eq!(entries[0].full_name, "Ёлкина  Анна ");
    assert!(entries[0].affiliation.federation.is_empty());
    let connection = Connection::open(&path).unwrap();
    let count: i64 = connection
        .query_row(
            "SELECT count(*) FROM pragma_table_info('division') WHERE name='code'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn weigh_in_and_medical_round_trip() {
    let mut store = mem();
    store.save_delegations(&[delegation()]).unwrap();
    store.save_entries(&[entry(1), entry(2)]).unwrap();
    store
        .save_division(&division(1, STANDARD, &[1, 2]), None, None)
        .unwrap();

    let mut first = WeighIn {
        id: WeighInId(1),
        entry_id: EntryId(1),
        division_id: DivisionId(1),
        attempts: vec![
            WeighInAttempt {
                no: 1,
                at: ts(8, 0),
                weight: Weight::grams(52_300),
            },
            WeighInAttempt {
                no: 2,
                at: ts(9, 59),
                weight: Weight::grams(52_050),
            },
        ],
        removed: false,
    };
    let second = WeighIn {
        id: WeighInId(2),
        entry_id: EntryId(2),
        division_id: DivisionId(1),
        attempts: Vec::new(),
        removed: true,
    };
    store.save_weigh_in(&first).unwrap();
    store.save_weigh_in(&second).unwrap();
    assert_eq!(
        store.load_weigh_ins().unwrap(),
        vec![first.clone(), second.clone()]
    );

    // Saving again replaces the attempts and the flag.
    first.attempts.truncate(1);
    first.removed = true;
    store.save_weigh_in(&first).unwrap();
    assert_eq!(
        store.load_weigh_ins().unwrap(),
        vec![first.clone(), second.clone()]
    );

    // The entries list can be saved again without losing the weigh-ins.
    store.save_entries(&[entry(1), entry(2)]).unwrap();
    assert_eq!(store.load_weigh_ins().unwrap().len(), 2);
    // A weigh-in of an entry that does not exist is refused.
    let mut unknown = second.clone();
    unknown.id = WeighInId(3);
    unknown.entry_id = EntryId(99);
    assert!(store.save_weigh_in(&unknown).is_err());
    assert_eq!(store.load_weigh_ins().unwrap().len(), 2);

    let list = vec![
        medical(1, MedicalDocType::EntryVisa, None),
        medical(2, MedicalDocType::Conclusion1144n, Some(12)),
        medical(3, MedicalDocType::Form73Certificate, Some(0)),
    ];
    for item in &list {
        store.save_medical(item).unwrap();
    }
    assert_eq!(store.load_medical().unwrap(), list);

    let mut edited = list[1].clone();
    edited.note = "Продлено".to_string();
    edited.term_months = None;
    store.save_medical(&edited).unwrap();
    assert_eq!(store.load_medical().unwrap()[1], edited);
    assert_eq!(store.load_medical().unwrap().len(), 3);
}

#[test]
fn corrections_are_an_append_only_journal() {
    let mut store = mem();
    let first = correction(1, "Семён  Придуманный ");
    let mut second = correction(2, "Ёлкин Пётр");
    second.source = CorrectionSource::Email;
    second.paid = false;
    second.changes = Vec::new();
    second.impact = Vec::new();
    store.append_correction(&first).unwrap();
    store.append_correction(&second).unwrap();
    let loaded = store.load_corrections().unwrap();
    assert_eq!(loaded, vec![first.clone(), second.clone()]);
    assert_eq!(loaded[0].changes[0].after, "Семён  Придуманный ");

    let duplicate = correction(1, "Другой Человек");
    assert!(store.append_correction(&duplicate).is_err());
    assert_eq!(store.load_corrections().unwrap(), vec![first, second]);
}

#[test]
fn protest_round_trip_with_every_field() {
    let mut store = mem();
    let unruled = protest(1, 5, Some(FINAL));
    let mut scored = protest(2, 6, None);
    scored.match_ended_at = None;
    scored.athletes = Vec::new();
    scored.coach_signed = false;
    scored.fee_paid = true;
    let mut ruled = protest(3, 5, Some(BoutKey::ThirdPlace));
    ruled.ruling = Some(ProtestRuling {
        decision: ProtestDecision::AmendResult {
            attempt: voted_attempt(2, Side::Blue),
        },
        decided_by: "Главный Судья".to_string(),
        decider_signed: true,
        decided_at: ts(16, 15),
        reverted: vec![FINAL, BoutKey::ThirdPlace],
    });
    for item in [&unruled, &scored, &ruled] {
        store.save_protest(item).unwrap();
    }
    assert_eq!(
        store.load_protests().unwrap(),
        vec![unruled.clone(), scored.clone(), ruled.clone()]
    );
    assert_eq!(
        store.protest_division(ruled.id).unwrap(),
        Some(DivisionId(5))
    );
    assert_eq!(store.protest_division(ProtestId(4)).unwrap(), None);
    assert_eq!(
        store.protest_corrected_divisions().unwrap(),
        [DivisionId(5)]
    );

    // Saving again replaces the row and the athletes.
    let mut edited = unruled.clone();
    edited.content = "Уточнено".to_string();
    edited.athletes.truncate(1);
    store.save_protest(&edited).unwrap();
    assert_eq!(store.load_protests().unwrap(), vec![edited, scored, ruled]);
}

#[test]
fn decide_protest_reverts_and_persists_atomically() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    let d = division(1, STANDARD, &[1, 2]);
    let mut b = drawn(&d);
    b.record_attempt(FINAL, voted_attempt(1, Side::Red))
        .unwrap();
    store.save_division(&d, Some(&b), None).unwrap();
    store.save_protest(&protest(1, 1, Some(FINAL))).unwrap();

    let effect = store
        .decide_protest(
            ProtestId(1),
            ProtestDecision::RepeatBout,
            "Главный Судья".to_string(),
            true,
            ts(16, 0),
        )
        .unwrap();
    assert_eq!(effect.reverted, vec![FINAL]);
    assert!(effect.fee_refund);
    drop(store);

    let mut store = Store::open(&path).unwrap();
    let (_, loaded, _) = store.load_division(DivisionId(1)).unwrap();
    let loaded = loaded.unwrap();
    assert_eq!(loaded.pending_bouts(), vec![FINAL]);
    let bout = loaded.bout(FINAL).unwrap();
    assert_eq!(bout.winner, None);
    assert!(bout.attempts.is_empty());
    assert_eq!(bout.reverted.len(), 1);
    assert_eq!(bout.reverted[0].winner, Some(Side::Red));
    assert_eq!(bout.reverted[0].attempts, vec![voted_attempt(1, Side::Red)]);
    assert_eq!(bout.reverted[0].cause, RevertCause::Protest(ProtestId(1)));

    let protests = store.load_protests().unwrap();
    let ruling = protests[0].ruling.clone().unwrap();
    assert_eq!(ruling.decision, ProtestDecision::RepeatBout);
    assert_eq!(ruling.decided_by, "Главный Судья");
    assert!(ruling.decider_signed);
    assert_eq!(ruling.decided_at, ts(16, 0));
    assert_eq!(ruling.reverted, vec![FINAL]);

    let second = store.decide_protest(
        ProtestId(1),
        ProtestDecision::Rejected,
        "Другой Судья".to_string(),
        false,
        ts(17, 0),
    );
    assert!(matches!(
        second,
        Err(StoreError::Protest(ProtestError::AlreadyDecided(
            ProtestId(1)
        )))
    ));
    assert_eq!(store.load_protests().unwrap(), protests);
    assert_eq!(
        store.load_division(DivisionId(1)).unwrap().1.unwrap(),
        loaded
    );
}

#[test]
fn a_refused_protest_decision_changes_nothing() {
    let mut store = mem();
    let d = division(1, STANDARD, &[1, 2]);
    let b = drawn(&d);
    store.save_division(&d, Some(&b), None).unwrap();
    store.save_protest(&protest(1, 1, Some(FINAL))).unwrap();
    // Nothing was played, so there is nothing to repeat.
    let refused = store.decide_protest(
        ProtestId(1),
        ProtestDecision::RepeatBout,
        "Главный Судья".to_string(),
        true,
        ts(16, 0),
    );
    assert!(
        matches!(refused, Err(StoreError::Protest(_))),
        "{refused:?}"
    );
    assert_eq!(store.load_protests().unwrap()[0].ruling, None);
    assert_eq!(store.load_division(DivisionId(1)).unwrap().1.unwrap(), b);

    let missing = store.decide_protest(
        ProtestId(9),
        ProtestDecision::Rejected,
        "Главный Судья".to_string(),
        true,
        ts(16, 0),
    );
    assert!(matches!(missing, Err(StoreError::NotFound(_))));
}

#[test]
fn a_protest_on_a_scored_event_takes_a_ruling_without_a_bracket() {
    let mut store = mem();
    store.save_protest(&protest(1, 6, None)).unwrap();
    let refused = store.decide_protest(
        ProtestId(1),
        ProtestDecision::RepeatBout,
        "Главный Судья".to_string(),
        true,
        ts(16, 0),
    );
    assert!(matches!(
        refused,
        Err(StoreError::Protest(ProtestError::NotABout(ProtestId(1))))
    ));

    let effect = store
        .decide_protest(
            ProtestId(1),
            ProtestDecision::Rejected,
            "Главный Судья".to_string(),
            true,
            ts(16, 5),
        )
        .unwrap();
    assert_eq!(effect.reverted, vec![]);
    assert!(!effect.fee_refund);
    assert_eq!(
        store.load_protests().unwrap()[0]
            .ruling
            .as_ref()
            .unwrap()
            .decision,
        ProtestDecision::Rejected
    );
}

/// Division 1 and 3 still to be fought, division 2 finished with the person as champion.
fn three_divisions(store: &mut Store) -> [(Division, Bracket); 3] {
    let open = |id| {
        let d = division(id, STANDARD, &[1, 10 + id, 20 + id, 30 + id]);
        let b = drawn(&d);
        (d, b)
    };
    let (first, third) = (open(1), open(3));
    let finished = division(2, Discipline::Tul, &[1, 40]);
    let mut finished_bracket = drawn(&finished);
    let winner = side_of(&finished_bracket, FINAL, entrant_of(&finished, PERSON));
    finished_bracket
        .decide(FINAL, winner, WinMethod::JudgesVotes)
        .unwrap();
    let all = [first, (finished, finished_bracket), third];
    for (d, b) in &all {
        store.save_division(d, Some(b), None).unwrap();
    }
    all
}

#[test]
fn disqualification_spans_divisions_in_one_transaction() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    let [first, finished, third] = three_divisions(&mut store);
    let dq = disqualification(1, DqScope::Tournament, None);

    let effect = store.apply_disqualification(&dq).unwrap();
    let withdrawn: Vec<DivisionId> = effect.withdrawn.iter().map(|w| w.division).collect();
    assert_eq!(withdrawn, vec![DivisionId(1), DivisionId(3)]);
    assert_eq!(effect.kept, vec![(DivisionId(2), Place::Exact(1))]);
    assert_eq!(effect.not_drawn, vec![]);
    drop(store);

    let store = Store::open(&path).unwrap();
    for (d, _) in [&first, &third] {
        let loaded = store.load_division(d.id).unwrap().1.unwrap();
        let place = places(&loaded).get(&entrant_of(d, PERSON)).copied();
        assert_eq!(place, Some(Place::Withdrawn));
    }
    let loaded = store.load_division(DivisionId(2)).unwrap().1.unwrap();
    assert_eq!(loaded, finished.1);
    let place = places(&loaded)[&entrant_of(&finished.0, PERSON)];
    assert_eq!(place.medal(), Some(Medal::Gold));
    assert_eq!(store.load_disqualifications().unwrap(), vec![dq]);
}

#[test]
fn a_draft_division_stays_untouched_and_is_reported() {
    let mut store = mem();
    let drafted_bracket = division(1, STANDARD, &[1, 2]);
    let drafted_list = division(2, Discipline::Breaking, &[3, 1]);
    let not_theirs = division(3, STANDARD, &[4, 5]);
    for d in [&drafted_bracket, &drafted_list, &not_theirs] {
        store.save_division(d, None, None).unwrap();
    }
    let effect = store
        .apply_disqualification(&disqualification(1, DqScope::Tournament, None))
        .unwrap();
    assert_eq!(
        effect.not_drawn,
        vec![
            (DivisionId(1), entrant_of(&drafted_bracket, PERSON)),
            (DivisionId(2), entrant_of(&drafted_list, PERSON)),
        ]
    );
    assert_eq!(effect.withdrawn, vec![]);
    for d in [&drafted_bracket, &drafted_list, &not_theirs] {
        assert_eq!(
            store.load_division(d.id).unwrap(),
            (d.clone(), None, None),
            "{:?}",
            d.id
        );
    }
    assert_eq!(store.load_disqualifications().unwrap().len(), 1);
}

#[test]
fn disqualification_withdraws_from_a_scored_list() {
    let mut store = mem();
    let d = division(1, Discipline::Breaking, &[1, 2, 3]);
    let ids: Vec<DivisionEntryId> = d.entrants.iter().map(|entry| entry.id).collect();
    let format = ScoredFormat {
        strikes: 1,
        strike_names: vec!["Йоп-чаги".to_string()],
    };
    let list = ScoredList::new(format, TiedThird::ShareTwoBronzes, &ids, 3);
    store.save_division(&d, None, Some(&list)).unwrap();

    let effect = store
        .apply_disqualification(&disqualification(1, DqScope::Tournament, None))
        .unwrap();
    assert_eq!(effect.withdrawn.len(), 1);
    assert_eq!(effect.not_drawn, vec![]);
    let (_, bracket, loaded) = store.load_division(DivisionId(1)).unwrap();
    assert_eq!(bracket, None);
    let loaded = loaded.unwrap();
    let person = entrant_of(&d, PERSON);
    assert!(loaded
        .entrants
        .iter()
        .any(|e| e.id == person && e.withdrawn));
    assert_eq!(loaded.entrants.iter().filter(|e| e.withdrawn).count(), 1);
}

#[test]
fn a_failed_disqualification_changes_nothing() {
    let mut store = mem();
    let [first, finished, _] = three_divisions(&mut store);
    let journal = disqualification(1, DqScope::Tournament, None);
    let refused = store.apply_disqualification(&disqualification(9, DqScope::Bout, None));
    assert!(matches!(
        refused,
        Err(StoreError::Domain(BracketError::MissingOrigin))
    ));
    assert_eq!(store.load_disqualifications().unwrap(), vec![]);

    // A journal id taken by another disqualification is refused before anything changes.
    store.apply_disqualification(&journal).unwrap();
    let after_first = store.load_division(DivisionId(1)).unwrap().1.unwrap();
    assert_ne!(after_first, first.1);
    assert_eq!(
        store.load_division(DivisionId(2)).unwrap().1.unwrap(),
        finished.1
    );

    let third_before = store.load_division(DivisionId(3)).unwrap().1.unwrap();
    // Entry 13 holds a place in division 3 only.
    let mut other_person = journal.clone();
    other_person.participant = EntryId(13);
    assert!(matches!(
        store.apply_disqualification(&other_person),
        Err(StoreError::DuplicateJournalId(1))
    ));
    assert_eq!(store.load_disqualifications().unwrap(), vec![journal]);
    assert_eq!(
        store.load_division(DivisionId(3)).unwrap().1.unwrap(),
        third_before
    );
}

/// A division of four with `PERSON` through to the final, and the bout won on the way.
fn person_won_the_semifinal(store: &mut Store) -> (Division, BoutKey) {
    let d = division(1, STANDARD, &[1, 2, 3, 4]);
    let mut b = drawn(&d);
    let person = entrant_of(&d, PERSON);
    let semifinal = *b
        .pending_bouts()
        .iter()
        .find(|&&key| {
            let (red, blue) = b.bout_entrants(key).unwrap();
            red == Some(person) || blue == Some(person)
        })
        .unwrap();
    let side = side_of(&b, semifinal, person);
    b.decide(semifinal, side, WinMethod::JudgesVotes).unwrap();
    store.save_division(&d, Some(&b), None).unwrap();
    (d, semifinal)
}

#[test]
fn secretary_protest_preview_names_each_reverted_bout_and_the_new_winner() {
    let mut store = mem();
    let (division, semifinal) = person_won_the_semifinal(&mut store);
    let mut bracket = store.load_division(division.id).unwrap().1.unwrap();
    let other = bracket.pending_bouts()[0];
    bracket
        .decide(other, Side::Red, WinMethod::ManualEntry)
        .unwrap();
    bracket
        .decide(FINAL, Side::Red, WinMethod::ManualEntry)
        .unwrap();
    store
        .save_division(&division, Some(&bracket), None)
        .unwrap();
    let id = store
        .file_secretary_protest(protest(0, division.id.0, Some(semifinal)), 1)
        .unwrap();
    let decision = ProtestDecision::AwardWinToLoser;
    let preview = store
        .preview_secretary_protest(id, decision.clone())
        .unwrap();

    let mut affected_bouts = vec![
        bracket.bout(semifinal).unwrap().number,
        bracket.bout(FINAL).unwrap().number,
    ];
    affected_bouts.sort_unstable();
    assert_eq!(preview.affected_bouts, affected_bouts);
    assert_eq!(
        preview.winner,
        bracket.bout(semifinal).unwrap().winner.map(Side::other)
    );
    assert_eq!(store.load_division(division.id).unwrap().1, Some(bracket));
    assert!(store.load_outbox().unwrap().is_empty());
    assert!(store.load_secretary_protests().unwrap()[0]
        .protest
        .ruling
        .is_none());

    store
        .rule_secretary_protest_reviewed(
            id,
            decision,
            "Referee".into(),
            ts(16, 0),
            UnixMillis(2),
            "Test ruling",
            &preview,
        )
        .unwrap();
    let result = store.load_division(division.id).unwrap().1.unwrap();
    assert_eq!(result.bout(semifinal).unwrap().winner, preview.winner);
    assert_eq!(result.bout(FINAL).unwrap().winner, None);
    let records = store.load_secretary_protests().unwrap();
    assert_eq!(
        records[0].protest.ruling.as_ref().unwrap().reverted,
        vec![semifinal, FINAL]
    );
}

#[test]
fn reviewed_protest_does_not_take_back_a_final_played_since_the_preview() {
    let mut store = mem();
    let (division, semifinal) = person_won_the_semifinal(&mut store);
    let mut bracket = store.load_division(division.id).unwrap().1.unwrap();
    let other = bracket.pending_bouts()[0];
    bracket
        .decide(other, Side::Red, WinMethod::ManualEntry)
        .unwrap();
    store
        .save_division(&division, Some(&bracket), None)
        .unwrap();
    let id = store
        .file_secretary_protest(protest(0, division.id.0, Some(semifinal)), 1)
        .unwrap();
    let decision = ProtestDecision::RepeatBout;
    let preview = store
        .preview_secretary_protest(id, decision.clone())
        .unwrap();
    assert_eq!(
        preview.affected_bouts,
        vec![bracket.bout(semifinal).unwrap().number]
    );
    assert_eq!(preview.winner, None);

    let revision = store.bracket_revision(division.id).unwrap();
    bracket
        .decide(FINAL, Side::Blue, WinMethod::ManualEntry)
        .unwrap();
    let row = OutboxItem {
        id: "final-played-after-review".into(),
        at: UnixMillis(2),
        division: division.id,
        bout: FINAL,
        attempt_seq: 1,
        journal: "final.jnl".into(),
        payload_json: r#"{"kind":"decided","side":"Blue","method":"ManualEntry"}"#.into(),
    };
    store
        .save_bout_result(&division, &bracket, std::slice::from_ref(&row))
        .unwrap();
    assert_eq!(store.bracket_revision(division.id).unwrap(), revision);

    assert!(matches!(
        store.rule_secretary_protest_reviewed(
            id,
            decision,
            "Referee".into(),
            ts(16, 0),
            UnixMillis(3),
            "Test ruling",
            &preview,
        ),
        Err(StoreError::SecretaryProtest("secretary.protestChanged"))
    ));
    assert_eq!(store.load_division(division.id).unwrap().1, Some(bracket));
    assert_eq!(store.load_outbox().unwrap(), vec![row]);
    assert_eq!(store.bracket_revision(division.id).unwrap(), revision);
    assert!(store.load_secretary_protests().unwrap()[0]
        .protest
        .ruling
        .is_none());
}

fn repeat_bout(store: &mut Store) -> ProtestEffect {
    store
        .decide_protest(
            ProtestId(1),
            ProtestDecision::RepeatBout,
            "Главный Судья".to_string(),
            true,
            ts(16, 0),
        )
        .unwrap()
}

#[test]
fn a_protest_does_not_revive_a_person_disqualified_from_the_tournament() {
    let mut store = mem();
    let (d, semifinal) = person_won_the_semifinal(&mut store);
    let person = entrant_of(&d, PERSON);
    let dq = disqualification(1, DqScope::Tournament, None);
    store.apply_disqualification(&dq).unwrap();
    store.save_protest(&protest(1, 1, Some(semifinal))).unwrap();

    let effect = repeat_bout(&mut store);
    assert_eq!(effect.reverted, vec![semifinal]);
    assert_eq!(effect.still_disqualified, vec![person]);

    let b = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(places(&b).get(&person), Some(&Place::Withdrawn));
    let bout = b.bout(semifinal).unwrap();
    let winner = side_of(&b, semifinal, person).other();
    assert_eq!(bout.winner, Some(winner));
    assert_eq!(
        bout.attempts.last().unwrap().outcome,
        AttemptOutcome::Winner {
            side: winner,
            method: WinMethod::OpponentDisqualified
        }
    );
    assert_eq!(bout.reverted.len(), 1, "the first result stays on record");
    assert_eq!(store.load_disqualifications().unwrap(), vec![dq]);
}

#[test]
fn a_rejected_protest_changes_nothing_and_still_names_the_person() {
    let mut store = mem();
    let (d, semifinal) = person_won_the_semifinal(&mut store);
    store
        .apply_disqualification(&disqualification(1, DqScope::Tournament, None))
        .unwrap();
    let before = store.load_division(d.id).unwrap().1.unwrap();
    store.save_protest(&protest(1, 1, Some(semifinal))).unwrap();
    let effect = store
        .decide_protest(
            ProtestId(1),
            ProtestDecision::Rejected,
            "Главный Судья".to_string(),
            true,
            ts(16, 0),
        )
        .unwrap();
    assert_eq!(effect.still_disqualified, vec![entrant_of(&d, PERSON)]);
    assert_eq!(store.load_division(d.id).unwrap().1.unwrap(), before);
    assert!(store.protest_corrected_divisions().unwrap().is_empty());
}

#[test]
fn a_discipline_disqualification_from_another_division_is_run_again() {
    let mut store = mem();
    let (d, semifinal) = person_won_the_semifinal(&mut store);
    let elsewhere = division(2, STANDARD, &[1, 5]);
    store
        .save_division(&elsewhere, Some(&drawn(&elsewhere)), None)
        .unwrap();
    let dq = disqualification(1, DqScope::Discipline, Some((DivisionId(2), FINAL)));
    store.apply_disqualification(&dq).unwrap();
    store.save_protest(&protest(1, 1, Some(semifinal))).unwrap();

    let effect = repeat_bout(&mut store);
    let person = entrant_of(&d, PERSON);
    assert_eq!(effect.still_disqualified, vec![person]);
    let b = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(places(&b).get(&person), Some(&Place::Withdrawn));
}

#[test]
fn only_what_covers_the_division_is_run_again() {
    // Another discipline: out of scope.
    let mut store = mem();
    let (_, semifinal) = person_won_the_semifinal(&mut store);
    let tul = division(2, Discipline::Tul, &[1, 5]);
    store.save_division(&tul, Some(&drawn(&tul)), None).unwrap();
    store
        .apply_disqualification(&disqualification(
            1,
            DqScope::Discipline,
            Some((DivisionId(2), FINAL)),
        ))
        .unwrap();
    store.save_protest(&protest(1, 1, Some(semifinal))).unwrap();
    let effect = repeat_bout(&mut store);
    assert_eq!(effect.still_disqualified, vec![]);
    let b = store.load_division(DivisionId(1)).unwrap().1.unwrap();
    assert!(b.pending_bouts().contains(&semifinal));

    // Bout scope: the protest is about that bout.
    let mut store = mem();
    let d = division(1, STANDARD, &[1, 2]);
    store.save_division(&d, Some(&drawn(&d)), None).unwrap();
    store
        .apply_disqualification(&disqualification(
            1,
            DqScope::Bout,
            Some((DivisionId(1), FINAL)),
        ))
        .unwrap();
    store.save_protest(&protest(1, 1, Some(FINAL))).unwrap();
    let effect = repeat_bout(&mut store);
    assert_eq!(effect.still_disqualified, vec![]);
    let b = store.load_division(DivisionId(1)).unwrap().1.unwrap();
    assert_eq!(b.pending_bouts(), vec![FINAL]);

    // A person the division does not hold is none of its business.
    let mut store = mem();
    let (_, semifinal) = person_won_the_semifinal(&mut store);
    let mut stranger = disqualification(1, DqScope::Tournament, None);
    stranger.participant = EntryId(99);
    store.apply_disqualification(&stranger).unwrap();
    store.save_protest(&protest(1, 1, Some(semifinal))).unwrap();
    assert_eq!(repeat_bout(&mut store).still_disqualified, vec![]);
}

#[test]
fn the_same_disqualification_again_applies_and_keeps_one_row() {
    let mut store = mem();
    let (d, semifinal) = person_won_the_semifinal(&mut store);
    let person = entrant_of(&d, PERSON);
    let dq = disqualification(1, DqScope::Tournament, None);
    store.apply_disqualification(&dq).unwrap();

    // A revert outside `decide_protest` brings the person back; applying the row again corrects it.
    let mut b = store.load_division(d.id).unwrap().1.unwrap();
    b.reopen_bout(semifinal, RevertCause::Protest(ProtestId(1)))
        .unwrap();
    assert_eq!(places(&b).get(&person), None);
    store.save_division(&d, Some(&b), None).unwrap();

    let effect = store.apply_disqualification(&dq).unwrap();
    assert_eq!(effect.withdrawn.len(), 1);
    let b = store.load_division(d.id).unwrap().1.unwrap();
    assert_eq!(places(&b).get(&person), Some(&Place::Withdrawn));
    assert_eq!(store.load_disqualifications().unwrap(), vec![dq.clone()]);

    let mut other = dq.clone();
    other.note = "Другая запись".to_string();
    let refused = store.apply_disqualification(&other);
    assert!(matches!(refused, Err(StoreError::DuplicateJournalId(1))));
    assert_eq!(store.load_disqualifications().unwrap(), vec![dq]);
}

#[test]
fn disqualification_row_keeps_scope_origin_and_time() {
    let mut store = mem();
    let d = division(1, STANDARD, &[1, 2]);
    store.save_division(&d, Some(&drawn(&d)), None).unwrap();
    let mut bout = disqualification(1, DqScope::Bout, Some((DivisionId(1), FINAL)));
    bout.reason = DqReason::AccumulatedPenalties;
    bout.at = None;
    store.apply_disqualification(&bout).unwrap();
    let mut third = disqualification(
        2,
        DqScope::Discipline,
        Some((DivisionId(1), BoutKey::ThirdPlace)),
    );
    third.reason = DqReason::NoShow;
    store.apply_disqualification(&third).unwrap();
    assert_eq!(store.load_disqualifications().unwrap(), vec![bout, third]);
}

#[test]
fn judges_brigades_and_mats_round_trip() {
    let mut store = mem();
    let mut bare = judge(7, None);
    bare.category_expires = None;
    bare.qual = None;
    bare.roles = Vec::new();
    bare.assessment = None;
    let judges = vec![
        judge(1, Some(JudgeCategory::ItfA)),
        judge(2, Some(JudgeCategory::ItfB)),
        judge(3, Some(JudgeCategory::ItfIt)),
        judge(4, Some(JudgeCategory::AllRussian)),
        judge(5, Some(JudgeCategory::First)),
        judge(6, Some(JudgeCategory::Other("x".to_string()))),
        bare,
        // Text that looks like the column's own form stays what it was.
        judge(8, Some(JudgeCategory::Other("other:itf_a ё ".to_string()))),
        judge(9, Some(JudgeCategory::Other(String::new()))),
    ];
    store.save_judges(&judges).unwrap();
    assert_eq!(store.load_judges().unwrap(), judges);

    let mats = vec![mat(1), mat(2)];
    store.save_mats(&mats).unwrap();
    assert_eq!(store.load_mats().unwrap(), mats);

    let brigades = vec![
        brigade(
            1,
            Some(1),
            &[(3, JudgeRole::Chair, 0), (1, JudgeRole::SideJudge, 2)],
        ),
        brigade(2, Some(2), &[(2, JudgeRole::SideJudge, 1)]),
        brigade(3, None, &[]),
    ];
    store.save_brigades(&brigades).unwrap();
    assert_eq!(store.load_brigades().unwrap(), brigades);

    // Saving judges again keeps the brigades and their members.
    store.save_judges(&judges).unwrap();
    assert_eq!(store.load_brigades().unwrap(), brigades);
    // A judge still sitting in a brigade cannot go, and the failed write changes nothing.
    assert!(store.save_judges(&judges[1..]).is_err());
    assert_eq!(store.load_judges().unwrap(), judges);

    // Deleting one mat clears only its brigades; the other mat keeps its own.
    store.save_mats(&[mat(2)]).unwrap();
    assert_eq!(store.load_mats().unwrap(), vec![mat(2)]);
    let loaded = store.load_brigades().unwrap();
    assert_eq!(loaded[0].mat_id, None);
    assert_eq!(loaded[0].members, brigades[0].members);
    assert_eq!(loaded[1].mat_id, Some(MatId(2)));
}

#[test]
fn saving_mats_keeps_what_points_at_them() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    store.save_mats(&[mat(1)]).unwrap();
    let d = division(1, STANDARD, &[1, 2]);
    store.save_division(&d, None, None).unwrap();
    drop(store);
    Connection::open(&path)
        .unwrap()
        .execute("UPDATE division SET mat_id = 1 WHERE id = 1", [])
        .unwrap();

    let mut store = Store::open(&path).unwrap();
    let mut renamed = mat(1);
    renamed.name = "Татами Ё".to_string();
    store.save_mats(std::slice::from_ref(&renamed)).unwrap();
    assert_eq!(store.load_mats().unwrap(), vec![renamed]);
    drop(store);
    let mat_id: Option<i64> = Connection::open(&path)
        .unwrap()
        .query_row("SELECT mat_id FROM division WHERE id = 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mat_id, Some(1));
}

#[test]
fn ldj_files_round_trip() {
    let mut store = mem();
    let files = vec![
        LdjFile {
            id: LdjFileId(1),
            source_name: "Клуб «Ёлка».xlsx".to_string(),
            region: "Область Ёлочная".to_string(),
            rows: vec![ldj_row(1, "  Ёлкина   Анна "), ldj_row(2, "ПЁТР семёнов")],
        },
        LdjFile {
            id: LdjFileId(2),
            source_name: "Второй клуб.xlsx".to_string(),
            region: "Область Ёлочная".to_string(),
            rows: vec![LdjRow {
                disciplines: Vec::new(),
                document: "на оформлении".to_string(),
                ..ldj_row(3, "")
            }],
        },
    ];
    store.save_ldj_files(&files).unwrap();
    assert_eq!(store.load_ldj_files().unwrap(), files);

    store.save_ldj_files(&files[1..]).unwrap();
    assert_eq!(store.load_ldj_files().unwrap(), files[1..].to_vec());
}

#[test]
fn journals_survive_division_delete() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    store.save_delegations(&[delegation()]).unwrap();
    store.save_entries(&[entry(1), entry(2)]).unwrap();
    let d = division(1, STANDARD, &[1, 2]);
    store.save_division(&d, Some(&drawn(&d)), None).unwrap();
    let p = protest(1, 1, Some(FINAL));
    store.save_protest(&p).unwrap();
    let dq = disqualification(1, DqScope::Tournament, None);
    store.apply_disqualification(&dq).unwrap();
    store
        .save_weigh_in(&WeighIn {
            id: WeighInId(1),
            entry_id: EntryId(1),
            division_id: DivisionId(1),
            attempts: vec![WeighInAttempt {
                no: 1,
                at: ts(8, 0),
                weight: Weight::kg(40),
            }],
            removed: false,
        })
        .unwrap();

    store.delete_division(DivisionId(1)).unwrap();

    assert_eq!(store.load_protests().unwrap(), vec![p]);
    assert_eq!(store.load_disqualifications().unwrap(), vec![dq]);
    assert_eq!(store.load_weigh_ins().unwrap(), vec![]);
    drop(store);
    assert_eq!(count(&path, "weigh_in_attempt"), 0);
    assert_eq!(count(&path, "protest_athlete"), 2);
}

#[test]
fn next_id_serves_the_new_tables() {
    let mut store = mem();
    for table in [
        "weigh_in",
        "medical_admission",
        "entry_correction",
        "protest",
        "disqualification",
        "judge",
        "brigade",
        "ldj_file",
    ] {
        assert_eq!(store.next_id(table).unwrap(), 1, "{table}");
    }
    store
        .save_medical(&medical(4, MedicalDocType::EntryVisa, None))
        .unwrap();
    assert_eq!(store.next_id("medical_admission").unwrap(), 5);
}

#[test]
fn corrupt_journal_values_name_the_column() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    store
        .save_judges(&[judge(1, Some(JudgeCategory::ItfA))])
        .unwrap();
    store
        .save_medical(&medical(1, MedicalDocType::EntryVisa, None))
        .unwrap();
    store.append_correction(&correction(1, "Ёлкин")).unwrap();
    store
        .apply_disqualification(&disqualification(1, DqScope::Tournament, None))
        .unwrap();
    store.save_protest(&protest(1, 1, Some(FINAL))).unwrap();
    drop(store);

    let corrupted = |sql: &str| Connection::open(&path).unwrap().execute(sql, []).unwrap();
    let corrupt_column = |result: StoreError, column: &str| match result {
        StoreError::Corrupt(text) => assert!(text.contains(column), "{text}"),
        other => panic!("{other:?}"),
    };

    corrupted("UPDATE judge SET category = 'секретное значение'");
    let store = Store::open(&path).unwrap();
    let err = store.load_judges().unwrap_err();
    assert!(!err.to_string().contains("секретное"));
    corrupt_column(err, "category");

    corrupted("UPDATE medical_admission SET issue_date = '2026-02-30'");
    corrupt_column(store.load_medical().unwrap_err(), "issue_date");

    corrupted("UPDATE entry_correction_change SET field = 'nope'");
    corrupt_column(store.load_corrections().unwrap_err(), "field");

    corrupted("UPDATE disqualification SET origin_division_id = 1");
    corrupt_column(store.load_disqualifications().unwrap_err(), "origin");

    corrupted("UPDATE protest SET bout_key = 'nope'");
    corrupt_column(store.load_protests().unwrap_err(), "bout_key");

    corrupted("UPDATE protest SET bout_key = NULL, ruling_json = 'nope'");
    corrupt_column(store.load_protests().unwrap_err(), "ruling_json");

    // Well-formed JSON of the wrong shape: the parser would quote the value.
    corrupted(r#"UPDATE protest SET ruling_json = '{"decision":"секретное значение"}'"#);
    let err = store.load_protests().unwrap_err();
    assert!(!format!("{err} {err:?}").contains("секретное"));
    corrupt_column(err, "ruling_json");

    corrupted("UPDATE protest SET ruling_json = NULL");
    corrupted(r#"UPDATE entry_correction SET impact_json = '"секретное значение"'"#);
    corrupted("UPDATE entry_correction_change SET field = 'full_name'");
    let err = store.load_corrections().unwrap_err();
    assert!(!format!("{err} {err:?}").contains("секретное"));
    corrupt_column(err, "impact_json");
}

#[test]
fn corrupt_json_read_outside_the_row_helpers_names_the_column() {
    let (_dir, path) = temp_db();
    let mut store = Store::open(&path).unwrap();
    let d = division(1, STANDARD, &[1, 2]);
    store.save_division(&d, Some(&drawn(&d)), None).unwrap();
    let listed = division(2, Discipline::Breaking, &[1, 2]);
    let ids: Vec<DivisionEntryId> = listed.entrants.iter().map(|entry| entry.id).collect();
    let format = ScoredFormat {
        strikes: 1,
        strike_names: vec!["Йоп-чаги".to_string()],
    };
    let list = ScoredList::new(format, TiedThird::ShareTwoBronzes, &ids, 3);
    store.save_division(&listed, None, Some(&list)).unwrap();
    drop(store);

    let corrupted = |sql: &str| Connection::open(&path).unwrap().execute(sql, []).unwrap();
    corrupted(r#"UPDATE bracket SET festival_json = '"секретное значение"'"#);
    corrupted(r#"UPDATE scored_list SET strike_names_json = '"секретное значение"'"#);
    let store = Store::open(&path).unwrap();
    for (id, column) in [(1, "festival_json"), (2, "strike_names_json")] {
        let err = store.load_division(DivisionId(id)).unwrap_err();
        assert!(!format!("{err} {err:?}").contains("секретное"));
        match err {
            StoreError::Corrupt(text) => assert!(text.contains(column), "{text}"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_ruled_protest_refuses_any_change_on_save() {
    let mut store = mem();
    let d = division(1, STANDARD, &[1, 2]);
    let mut b = drawn(&d);
    b.record_attempt(FINAL, voted_attempt(1, Side::Red))
        .unwrap();
    store.save_division(&d, Some(&b), None).unwrap();
    let unruled = protest(1, 1, Some(FINAL));
    store.save_protest(&unruled).unwrap();
    store
        .decide_protest(
            ProtestId(1),
            ProtestDecision::RepeatBout,
            "Главный Судья".to_string(),
            true,
            ts(16, 0),
        )
        .unwrap();
    let ruled = store.load_protests().unwrap().remove(0);
    let bracket = store.load_division(DivisionId(1)).unwrap().1;
    let refused = |result: Result<(), StoreError>| {
        assert!(matches!(
            result,
            Err(StoreError::Protest(ProtestError::AlreadyDecided(
                ProtestId(1)
            )))
        ));
    };

    // A stale copy from before the decision.
    refused(store.save_protest(&unruled));
    assert_eq!(store.load_protests().unwrap(), vec![ruled.clone()]);

    // A change outside the ruling, inside it, and in the athletes.
    let mut content = ruled.clone();
    content.content = "Уточнено".to_string();
    refused(store.save_protest(&content));
    let mut decision = ruled.clone();
    decision.ruling.as_mut().unwrap().decided_by = "Другой Судья".to_string();
    refused(store.save_protest(&decision));
    let mut athletes = ruled.clone();
    athletes.athletes.pop();
    refused(store.save_protest(&athletes));
    assert_eq!(store.load_protests().unwrap(), vec![ruled.clone()]);
    assert_eq!(store.load_division(DivisionId(1)).unwrap().1, bracket);

    // An equal save does nothing and succeeds.
    store.save_protest(&ruled).unwrap();
    assert_eq!(store.load_protests().unwrap(), vec![ruled]);

    // A protest with no ruling stays editable.
    let mut open = protest(2, 1, None);
    store.save_protest(&open).unwrap();
    open.content = "Уточнено".to_string();
    store.save_protest(&open).unwrap();
    assert_eq!(store.load_protests().unwrap()[1], open);
}

#[test]
fn next_id_does_not_reissue_a_division_a_journal_points_at() {
    let mut store = mem();
    for id in [1, 5] {
        store
            .save_division(&division(id, STANDARD, &[1, 2]), None, None)
            .unwrap();
    }
    store.save_protest(&protest(1, 5, Some(FINAL))).unwrap();
    store.delete_division(DivisionId(5)).unwrap();
    assert_eq!(store.next_id("division").unwrap(), 6);

    let mut other = mem();
    for id in [1, 5] {
        let d = division(id, STANDARD, &[1, 2]);
        other.save_division(&d, Some(&drawn(&d)), None).unwrap();
    }
    other
        .apply_disqualification(&disqualification(
            1,
            DqScope::Discipline,
            Some((DivisionId(5), FINAL)),
        ))
        .unwrap();
    other.delete_division(DivisionId(5)).unwrap();
    assert_eq!(other.next_id("division").unwrap(), 6);

    // A live row above every journal row still decides.
    other
        .save_division(&division(9, STANDARD, &[]), None, None)
        .unwrap();
    assert_eq!(other.next_id("division").unwrap(), 10);
}

#[test]
fn next_id_does_not_reissue_an_entry_a_journal_points_at() {
    let with_entries = || {
        let mut store = mem();
        store.save_delegations(&[delegation()]).unwrap();
        store.save_entries(&[entry(1), entry(2), entry(3)]).unwrap();
        store
    };
    let forget_last = |store: &mut Store| {
        store.save_entries(&[entry(1), entry(2)]).unwrap();
        assert_eq!(store.next_id("athlete_entry").unwrap(), 4);
    };

    let mut store = with_entries();
    let mut admission = medical(1, MedicalDocType::EntryVisa, None);
    admission.entry_id = EntryId(3);
    store.save_medical(&admission).unwrap();
    forget_last(&mut store);

    let mut store = with_entries();
    let mut change = correction(1, "Ёлкин");
    change.entry_id = EntryId(3);
    store.append_correction(&change).unwrap();
    forget_last(&mut store);

    let mut store = with_entries();
    let mut dq = disqualification(1, DqScope::Tournament, None);
    dq.participant = EntryId(3);
    store.apply_disqualification(&dq).unwrap();
    forget_last(&mut store);
}

#[test]
fn next_id_does_not_reissue_a_participant_a_division_still_holds() {
    let mut store = mem();
    store.save_delegations(&[delegation()]).unwrap();
    store.save_entries(&[entry(1), entry(2), entry(3)]).unwrap();
    store
        .save_division(&division(1, STANDARD, &[3]), None, None)
        .unwrap();
    store.save_entries(&[entry(1), entry(2)]).unwrap();
    assert_eq!(store.next_id("athlete_entry").unwrap(), 4);
    assert_eq!(store.next_id("team").unwrap(), 1);

    let mut d = division(2, STANDARD, &[]);
    d.entrants.push(DivisionEntry {
        id: DivisionEntryId(201),
        participant: Participant::Team(TeamId(7)),
        draw_number: None,
    });
    store.save_division(&d, None, None).unwrap();
    assert_eq!(store.next_id("team").unwrap(), 8);
    assert_eq!(store.next_id("athlete_entry").unwrap(), 4);
}

fn auto_placements() -> Vec<AutoPlacement> {
    vec![
        AutoPlacement {
            participant: Participant::Athlete(EntryId(5)),
            mode: Mode::Individual,
            discipline: STANDARD,
            chosen: CategoryId(4),
            candidates: vec![CategoryId(3), CategoryId(4)],
        },
        AutoPlacement {
            participant: Participant::Team(TeamId(2)),
            mode: Mode::Pair,
            discipline: Discipline::Traditional,
            chosen: CategoryId(9),
            candidates: vec![CategoryId(9), CategoryId(7), CategoryId(8)],
        },
    ]
}

#[test]
fn auto_placements_round_trip_and_a_save_replaces_the_list() {
    let mut store = mem();
    assert!(store.load_auto_placements().unwrap().is_empty());
    let list = auto_placements();
    store.save_auto_placements(&list).unwrap();
    assert_eq!(store.load_auto_placements().unwrap(), list);
    store.save_auto_placements(&list[1..]).unwrap();
    assert_eq!(store.load_auto_placements().unwrap(), &list[1..]);
    store.save_auto_placements(&[]).unwrap();
    assert!(store.load_auto_placements().unwrap().is_empty());
}

#[test]
fn next_id_does_not_reissue_a_participant_or_category_an_auto_placement_names() {
    let mut store = mem();
    store.save_auto_placements(&auto_placements()).unwrap();
    assert_eq!(store.next_id("athlete_entry").unwrap(), 6);
    assert_eq!(store.next_id("team").unwrap(), 3);
    assert_eq!(store.next_id("category").unwrap(), 10);
}

#[test]
fn a_second_entry_file_groups_above_the_first_in_the_store() {
    let settings = TournamentSettings {
        start_date: date(2025, 11, 16),
        end_date: date(2025, 11, 17),
        age_rule: AgeRule::ByYear,
        ..TournamentSettings::default()
    };
    let scheme = CategoryScheme {
        id: SchemeId(1),
        name: "Схема".to_string(),
        age_groups: vec![AgeGroup {
            id: AgeGroupId(1),
            mode: Mode::Individual,
            name: "Девушки".to_string(),
            sex: Sex::Female,
            age: AgeRange {
                from: 10,
                to: Some(20),
            },
            round_rules: None,
            seq: 1,
            categories: vec![Category::new(
                CategoryId(1),
                STANDARD,
                QualRange {
                    from: Qualification::gup(10),
                    to: Qualification::gup(1),
                },
                None,
                1,
            )],
        }],
    };
    let mut store = mem();
    for file in [[entry(1), entry(2)], [entry(3), entry(4)]] {
        let grouping = assign(
            &GroupingInput {
                settings: &settings,
                scheme: &scheme,
                entries: &file,
                teams: &[],
            },
            store.next_id("division").unwrap(),
            store.next_id("division_entry").unwrap(),
        );
        assert_eq!(grouping.divisions.len(), 1);
        store
            .save_division(&grouping.divisions[0], None, None)
            .unwrap();
    }
    let saved = store.list_divisions().unwrap();
    assert_eq!(saved.len(), 2);
    let second = store.load_division(saved[1]).unwrap().0;
    let ids: Vec<i64> = second.entrants.iter().map(|x| x.id.0).collect();
    assert_eq!(ids, vec![3, 4]);
}

#[test]
fn next_id_does_not_reissue_an_ldj_file_an_entry_came_from() {
    let mut store = mem();
    store.save_delegations(&[delegation()]).unwrap();
    let file = LdjFile {
        id: LdjFileId(1),
        source_name: "Клуб.xlsx".to_string(),
        region: "Область".to_string(),
        rows: Vec::new(),
    };
    let mut second = file.clone();
    second.id = LdjFileId(2);
    store.save_ldj_files(&[file.clone(), second]).unwrap();
    let mut from_file = entry(1);
    from_file.source_file = Some(LdjFileId(2));
    store.save_entries(&[from_file]).unwrap();
    store.save_ldj_files(&[file]).unwrap();
    assert_eq!(store.next_id("ldj_file").unwrap(), 3);
}
