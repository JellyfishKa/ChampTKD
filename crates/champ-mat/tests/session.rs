//! The mat session from the selected bout to the saved result, with a scripted device or the
//! emulator, an in-memory store and a journal folder of its own. Names are invented.

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use champ_bout::{
    BoutSetup, BoutState, Capabilities, ClockTime, DeviceCommand, DeviceError, DeviceEvent,
    DeviceInfo, DeviceKind, Edit, Emulator, Input, Journal, JudgeButton, JudgeId, JudgingDevice,
    LinkEvent, OperatorAction, RecordBody, RemarkDeduction, Side, TkButton, UnixMillis, WinBy,
    ROUND_PRESETS,
};
use champ_core::{
    draw, Affiliation, AthleteEntry, AttemptOutcome, BoutKey, Bracket, BracketError, Delegation,
    DelegationId, Discipline, Division, DivisionEntry, DivisionEntryId, DivisionFormat, DivisionId,
    DrawEntrant, DrawMode, EntryId, FlRemarkDeduction, Mode, Participant, Reporting, RoundRules,
    Sex, SparringTieBreak, SparringVariant, Team, TeamId, TeamMember, TournamentSettings,
    TulFormat, TulsPerMeeting, WinMethod,
};
use champ_mat::recovery::DamagedJournal;
use champ_mat::{
    Banner, BoardView, DeviceSlot, HardwareDevice, Hint, JudgeSource, LinkLine, MatCommand,
    MatError, MatSession, PrimaryAction,
};
use champ_store::bout_journal;
use champ_store::{MatState, Store};
use tempfile::TempDir;

const T0: i64 = 1_762_300_000_000;
const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };
const SEMI_0: BoutKey = BoutKey::Main { round: 2, pair: 0 };
const SEMI_1: BoutKey = BoutKey::Main { round: 2, pair: 1 };

fn at(ms: i64) -> UnixMillis {
    UnixMillis(T0 + ms)
}

// ---- a scripted box ----

#[derive(Clone, Default)]
struct Fake {
    queue: Arc<Mutex<VecDeque<DeviceEvent>>>,
    commands: Arc<Mutex<Vec<DeviceCommand>>>,
    refuse: Option<DeviceError>,
    /// `Capabilities::accepts_restore`.
    restores: bool,
}

impl Fake {
    fn push(&self, state: BoutState) {
        self.push_event(DeviceEvent::State(state));
    }

    fn push_event(&self, event: DeviceEvent) {
        self.queue.lock().unwrap().push_back(event);
    }

    fn setups(&self) -> usize {
        self.commands
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, DeviceCommand::SetupBout(_)))
            .count()
    }
}

impl JudgingDevice for Fake {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Hardware,
            description: "scripted box".into(),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: self.restores,
        }
    }
    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
        self.commands.lock().unwrap().push(cmd);
        self.refuse.map_or(Ok(()), Err)
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        self.queue.lock().unwrap().pop_front()
    }
}

impl HardwareDevice for Fake {
    fn link_line(&self) -> LinkLine {
        LinkLine::Connected {
            port: "COM3".into(),
        }
    }
}

fn no_hardware() -> champ_mat::HardwareFactory {
    Box::new(|_: Option<&Journal>| Box::new(Fake::default()) as Box<dyn HardwareDevice>)
}

/// The same scripted box each time the session opens it.
fn this_box(fake: &Fake) -> champ_mat::HardwareFactory {
    let fake = fake.clone();
    Box::new(move |_: Option<&Journal>| Box::new(fake.clone()) as Box<dyn HardwareDevice>)
}

/// A sparring board: red and blue cards of judges 1 to 4.
fn board(red: [u8; 4], blue: [u8; 4], running: bool) -> BoutState {
    let mut s = BoutState::blank(champ_bout::Mode::Sparring);
    s.timer = ClockTime::from_seconds(if running { 100 } else { 0 });
    s.round = 1;
    s.red.points[..4].copy_from_slice(&red);
    s.blue.points[..4].copy_from_slice(&blue);
    s.flags.main_timer_running = running;
    s
}

fn idle() -> BoutState {
    let mut s = board([0; 4], [0; 4], false);
    s.timer = ClockTime::from_seconds(120);
    s.round = 2;
    s
}

// ---- the tournament ----

fn division(id: i64, seq: u32, discipline: Discipline, entrants: &[DivisionEntryId]) -> Division {
    Division {
        id: DivisionId(id),
        code: None,
        name: Some(format!("Группа {id}")),
        source_category: None,
        mode: champ_core::Mode::Individual,
        discipline,
        sex: Some(Sex::Male),
        age: None,
        qual: None,
        weight: None,
        round_rules: None,
        format: DivisionFormat::Bracket,
        reporting: Reporting::NonReporting,
        stage_format: None,
        tuls_per_meeting: TulsPerMeeting::One,
        tul_format: TulFormat::Standard,
        scored_format: None,
        third_place_match: false,
        entrants: entrants
            .iter()
            .map(|&id| DivisionEntry {
                id,
                participant: Participant::Athlete(EntryId(id.0)),
                draw_number: None,
            })
            .collect(),
        seq,
    }
}

fn drawn(ids: &[DivisionEntryId]) -> Bracket {
    let entrants: Vec<DrawEntrant> = ids
        .iter()
        .map(|&id| DrawEntrant {
            id,
            key: None,
            seed: None,
        })
        .collect();
    draw(&entrants, DrawMode::Spread, 1).unwrap().0
}

fn ids(base: i64, n: i64) -> Vec<DivisionEntryId> {
    (1..=n).map(|i| DivisionEntryId(base + i)).collect()
}

fn save(store: &mut Store, d: &Division, b: &Bracket) {
    store.save_division(d, Some(b), None).unwrap();
}

/// Division 1 is finished; division 2 has four entrants, two semifinals and a final.
fn two_divisions() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    fill_two_divisions(&mut store);
    store
}

fn fill_two_divisions(store: &mut Store) {
    let standard = Discipline::Sparring(SparringVariant::Standard);
    let first = ids(100, 2);
    let mut done = drawn(&first);
    done.decide(FINAL, champ_core::Side::Red, WinMethod::ManualEntry)
        .unwrap();
    save(store, &division(1, 1, standard, &first), &done);
    let second = ids(200, 4);
    save(store, &division(2, 2, standard, &second), &drawn(&second));
}

fn bracket_of(session: &MatSession, id: i64) -> Bracket {
    session
        .store()
        .load_division(DivisionId(id))
        .unwrap()
        .1
        .unwrap()
}

fn first_pending(b: &Bracket) -> BoutKey {
    b.pending_bouts()
        .into_iter()
        .min_by_key(|&k| b.bout(k).unwrap().number)
        .unwrap()
}

struct Mat {
    session: MatSession,
    fake: Fake,
    dir: TempDir,
}

fn open_with(store: Store, fake: Fake) -> Mat {
    let dir = tempfile::tempdir().unwrap();
    let session = MatSession::open(
        store,
        dir.path().to_path_buf(),
        DeviceSlot::Hardware(Box::new(fake.clone())),
        no_hardware(),
        at(0),
    )
    .unwrap();
    Mat { session, fake, dir }
}

fn open(store: Store) -> Mat {
    open_with(store, Fake::default())
}

fn open_emulator(store: Store, setup: BoutSetup) -> (MatSession, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut emulator = Emulator::new(setup).unwrap();
    emulator.power_on(champ_bout::Ticks(0));
    let session = MatSession::open(
        store,
        dir.path().to_path_buf(),
        DeviceSlot::Emulator(emulator),
        no_hardware(),
        at(0),
    )
    .unwrap();
    (session, dir)
}

impl Mat {
    fn cmd(&mut self, cmd: MatCommand) -> Result<(), MatError> {
        self.session.handle(cmd, at(10))
    }

    fn frame(&mut self, state: BoutState) {
        self.fake.push(state);
        self.session.pump(at(20));
    }

    fn journal_dir(&self) -> PathBuf {
        self.dir.path().join("2")
    }
}

fn journal_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| entries.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default()
}

fn records(path: &Path) -> Vec<RecordBody> {
    bout_journal::read(path)
        .unwrap()
        .records
        .into_iter()
        .map(|r| r.body)
        .collect()
}

fn snapshots(session: &MatSession) -> Vec<BoutState> {
    session.journal().unwrap().snapshots()
}

fn confirm(winner: Side, by: WinBy) -> MatCommand {
    MatCommand::ConfirmResult {
        winner,
        by,
        target: None,
    }
}

/// Division 2's first semifinal on the board, the stale gate passed, and red 3 votes to 1.
fn red_won_on_the_board() -> Mat {
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    mat.frame(board([1, 1, 0, 0], [0, 0, 0, 0], true));
    mat.frame(board([1, 1, 1, 0], [0, 0, 0, 1], false));
    mat
}

// ---- the tests ----

fn prep_finals(next: Discipline, overlap: bool) -> Mat {
    let mut store = Store::open_in_memory().unwrap();
    for (id, seq, discipline, base) in [
        (1, 1, Discipline::Sparring(SparringVariant::Standard), 100),
        (2, 2, Discipline::Tul, 200),
        (3, 3, next, 300),
    ] {
        let entrants = ids(base, 4);
        let mut d = division(id, seq, discipline, &entrants);
        if id == 3 && overlap {
            for entry in &mut d.entrants {
                entry.participant = Participant::Athlete(EntryId(entry.id.0 - 100));
            }
        }
        d.code = Some(format!("101{id:02}"));
        save(&mut store, &d, &drawn(&entrants));
    }
    let mut mat = open(store);
    assert_eq!(mat.session.selected().unwrap().0, DivisionId(2));
    for _ in 0..2 {
        mat.cmd(MatCommand::AwardVictory {
            winner: Side::Red,
            by: WinBy::NoShow,
            target: None,
        })
        .unwrap();
    }
    mat
}

fn festival_store(size: i64) -> Store {
    let mut store = Store::open_in_memory().unwrap();
    let entries = ids(400, size);
    let entrants: Vec<_> = entries
        .iter()
        .map(|&id| DrawEntrant {
            id,
            key: None,
            seed: None,
        })
        .collect();
    let bracket = champ_core::draw_festival(&entrants, 7).unwrap().0;
    let mut d = division(1, 1, Discipline::Tul, &entries);
    d.tul_format = TulFormat::Festival;
    save(&mut store, &d, &bracket);
    store
}

#[test]
fn queue_rest_for_a_festival_part_is_specific_to_its_pair() {
    let mut mat = open(festival_store(8));
    let select = |key| MatCommand::SelectBout {
        division: DivisionId(1),
        key,
        confirmed: false,
    };
    for pair in 0..2 {
        mat.cmd(select(BoutKey::Main { round: 3, pair })).unwrap();
        mat.cmd(MatCommand::AwardVictory {
            winner: Side::Red,
            by: WinBy::NoShow,
            target: None,
        })
        .unwrap();
    }
    let part_final = BoutKey::Main { round: 2, pair: 0 };
    // The next ready pair belongs to a different subgroup in this draw.
    let other = BoutKey::Main { round: 3, pair: 2 };
    assert_eq!(mat.session.selected(), Some((DivisionId(1), Some(other))));
    assert!(mat.session.operator_view().final_recovery.is_none());
    mat.cmd(select(part_final)).unwrap();
    let rest = mat.session.operator_view().final_recovery.unwrap();
    assert_eq!(rest.until_ms, at(120_010).0);
    assert_eq!(rest.interlude, None);
    mat.cmd(select(BoutKey::Main { round: 3, pair: 2 }))
        .unwrap();
    assert!(mat.session.operator_view().final_recovery.is_none());
    mat.cmd(select(part_final)).unwrap();
    assert_eq!(mat.session.operator_view().final_recovery, Some(rest));
    award_key(&mut mat, BoutKey::Main { round: 3, pair: 2 });
    assert_eq!(
        mat.session.selected(),
        Some((DivisionId(1), Some(part_final)))
    );
    assert!(mat.session.operator_view().final_recovery.is_none());
}

fn award_key(mat: &mut Mat, key: BoutKey) {
    mat.cmd(MatCommand::SelectBout {
        division: DivisionId(1),
        key,
        confirmed: false,
    })
    .unwrap();
    mat.cmd(MatCommand::AwardVictory {
        winner: Side::Red,
        by: WinBy::NoShow,
        target: None,
    })
    .unwrap();
}

#[test]
fn queue_rest_does_not_block_the_other_final_in_the_same_festival() {
    let mut mat = open(festival_store(6));
    let semis = bracket_of(&mat.session, 1).pending_bouts();
    assert_eq!(semis.len(), 2);
    for key in semis {
        award_key(&mut mat, key);
    }
    assert_eq!(mat.session.selected(), Some((DivisionId(1), Some(SEMI_0))));
    assert!(mat.session.operator_view().final_recovery.is_none());
    mat.cmd(MatCommand::SelectBout {
        division: DivisionId(1),
        key: SEMI_1,
        confirmed: false,
    })
    .unwrap();
    let rest = mat.session.operator_view().final_recovery.unwrap();
    assert_eq!(rest.until_ms, at(120_010).0);
    assert_eq!(rest.interlude, None);
}

#[test]
fn queue_recognizes_a_part_winner_advancing_through_a_bye() {
    let mut mat = open(festival_store(12));
    for pair in [0, 1, 2] {
        for side in 0..2 {
            award_key(
                &mut mat,
                BoutKey::Main {
                    round: 4,
                    pair: 2 * pair + side,
                },
            );
        }
        award_key(&mut mat, BoutKey::Main { round: 3, pair });
        if pair == 1 {
            award_key(&mut mat, SEMI_0);
        }
    }
    assert_eq!(mat.session.selected(), Some((DivisionId(1), Some(FINAL))));
    assert_eq!(
        mat.session.operator_view().final_recovery.unwrap().until_ms,
        at(120_010).0
    );
}

#[test]
fn queue_bronze_is_an_interlude_and_does_not_restart_the_finals_clock() {
    let mut store = Store::open_in_memory().unwrap();
    let entries = ids(400, 4);
    let mut b = drawn(&entries);
    b.set_third_place_match(true).unwrap();
    save(&mut store, &division(1, 1, Discipline::Tul, &entries), &b);
    let mut mat = open(store);
    for key in [SEMI_0, SEMI_1, BoutKey::ThirdPlace] {
        award_key(&mut mat, key);
    }
    assert_eq!(mat.session.selected(), Some((DivisionId(1), Some(FINAL))));
    assert!(mat.session.operator_view().final_recovery.is_none());
}

#[test]
fn queue_recognizes_each_festival_part_and_the_final_between_part_winners() {
    let mut store = festival_store(8);
    let later = ids(500, 4);
    save(
        &mut store,
        &division(2, 2, Discipline::Tul, &later),
        &drawn(&later),
    );
    let mut mat = open(store);
    let award = MatCommand::AwardVictory {
        winner: Side::Red,
        by: WinBy::NoShow,
        target: None,
    };
    for pair in 0..2 {
        for side in 0..2 {
            let key = BoutKey::Main {
                round: 3,
                pair: 2 * pair + side,
            };
            mat.cmd(MatCommand::SelectBout {
                division: DivisionId(1),
                key,
                confirmed: false,
            })
            .unwrap();
            mat.cmd(award.clone()).unwrap();
        }
        let final_key = BoutKey::Main { round: 2, pair };
        assert_eq!(mat.session.selected().unwrap().0, DivisionId(2));
        assert_eq!(
            mat.session.operator_view().final_recovery.unwrap().division,
            DivisionId(1)
        );
        mat.cmd(award.clone()).unwrap();
        assert_eq!(
            mat.session.selected(),
            Some((DivisionId(1), Some(final_key)))
        );
        mat.cmd(award.clone()).unwrap();
    }
    // Both intervening semis of division 2 have finished. Its own final
    // is the next available bout before the overall festival final.
    assert_eq!(mat.session.selected(), Some((DivisionId(2), Some(FINAL))));
    mat.cmd(award).unwrap();
    assert_eq!(mat.session.selected(), Some((DivisionId(1), Some(FINAL))));
    assert!(mat.session.operator_view().final_recovery.is_none());
}

#[test]
fn queue_interleaves_just_one_bout_then_returns_to_the_final() {
    let mut mat = prep_finals(Discipline::Tul, false);
    assert_eq!(mat.session.selected().unwrap().0, DivisionId(3));
    let plan = mat.session.operator_view().final_recovery.unwrap();
    assert_eq!(plan.division, DivisionId(2));
    assert_eq!(plan.interlude, Some(DivisionId(3)));
    mat.cmd(MatCommand::AwardVictory {
        winner: Side::Blue,
        by: WinBy::NoShow,
        target: None,
    })
    .unwrap();
    assert_eq!(mat.session.selected(), Some((DivisionId(2), Some(FINAL))));
    assert!(mat.session.operator_view().final_recovery.is_none());
    assert_eq!(mat.session.store().load_outbox().unwrap().len(), 3);
}

#[test]
fn queue_short_interlude_can_call_one_more_pair_and_return_to_original_final() {
    let mut mat = prep_finals(Discipline::Tul, false);
    let award = MatCommand::AwardVictory {
        winner: Side::Red,
        by: WinBy::NoShow,
        target: None,
    };
    mat.session.handle(award.clone(), at(35_010)).unwrap();
    assert_eq!(mat.session.selected(), Some((DivisionId(2), Some(FINAL))));
    let extra = mat.session.operator_view().extra_pair.unwrap();
    assert_eq!(
        (extra.division, extra.key, extra.until_ms),
        (DivisionId(3), SEMI_1, at(120_010).0)
    );
    mat.session
        .handle(
            MatCommand::SelectBout {
                division: extra.division,
                key: extra.key,
                confirmed: false,
            },
            at(36_010),
        )
        .unwrap();
    assert!(mat.session.operator_view().extra_pair.is_none());
    mat.session.handle(award, at(73_010)).unwrap();
    assert_eq!(mat.session.selected(), Some((DivisionId(2), Some(FINAL))));
    assert!(mat.session.operator_view().extra_pair.is_none());
    mat.session.handle(MatCommand::Refresh, at(73_100)).unwrap();
    assert_eq!(mat.session.selected(), Some((DivisionId(2), Some(FINAL))));
}

#[test]
fn queue_extra_pair_skips_a_new_final_and_rests_both_sets_of_finalists() {
    let award = MatCommand::AwardVictory {
        winner: Side::Red,
        by: WinBy::NoShow,
        target: None,
    };
    for overlapping in [false, true] {
        let mut store = Store::open_in_memory().unwrap();
        let first = ids(100, 4);
        save(
            &mut store,
            &division(1, 1, Discipline::Tul, &first),
            &drawn(&first),
        );
        // A single short semifinal leaves a new final first in the search.
        let second = ids(200, 3);
        let b = drawn(&second);
        let winner = b.bout_entrants(first_pending(&b)).unwrap().0.unwrap();
        save(&mut store, &division(2, 2, Discipline::Tul, &second), &b);
        let third = ids(300, 4);
        let b = drawn(&third);
        let mut d = division(3, 3, Discipline::Tul, &third);
        if overlapping {
            // The first candidate also contains the winner from division 2.
            let red = b.bout_entrants(SEMI_0).unwrap().0.unwrap();
            d.entrants
                .iter_mut()
                .find(|row| row.id == red)
                .unwrap()
                .participant = Participant::Athlete(EntryId(winner.0));
        }
        save(&mut store, &d, &b);
        let mut mat = open(store);
        mat.cmd(award.clone()).unwrap();
        mat.cmd(award.clone()).unwrap();
        assert_eq!(mat.session.selected().unwrap().0, DivisionId(2));
        mat.session.handle(award.clone(), at(15_000)).unwrap();
        assert_eq!(mat.session.selected(), Some((DivisionId(1), Some(FINAL))));
        let extra = mat.session.operator_view().extra_pair.unwrap();
        assert_eq!(extra.division, DivisionId(3));
        assert_eq!(extra.key, if overlapping { SEMI_1 } else { SEMI_0 });
        mat.session
            .handle(
                MatCommand::SelectBout {
                    division: extra.division,
                    key: extra.key,
                    confirmed: false,
                },
                at(16_000),
            )
            .unwrap();
        mat.session.handle(award.clone(), at(30_000)).unwrap();
        assert_eq!(mat.session.selected(), Some((DivisionId(1), Some(FINAL))));
        assert!(mat.session.operator_view().extra_pair.is_none());
        mat.session.handle(MatCommand::Refresh, at(31_000)).unwrap();
        assert_eq!(mat.session.selected(), Some((DivisionId(1), Some(FINAL))));
    }
}

#[test]
fn queue_extra_pair_stays_on_the_same_mat_day_and_discipline() {
    let mut store = Store::open_in_memory().unwrap();
    for (id, mat, code, size, discipline) in [
        (1, 1, "10101", 4, Discipline::Tul),
        (2, 1, "10102", 3, Discipline::Tul),
        (3, 2, "10203", 4, Discipline::Tul),
        (4, 1, "20104", 4, Discipline::Tul),
        (
            5,
            1,
            "10105",
            4,
            Discipline::Sparring(SparringVariant::Standard),
        ),
    ] {
        let entries = ids(id * 100, size);
        let mut d = division(id, id as u32, discipline, &entries);
        d.code = Some(code.into());
        store
            .receive_assignments(
                mat,
                &[],
                &[(d, Some(drawn(&entries)), None, Default::default())],
                &[],
                &[],
                (&[], &[], &[]),
                &[],
            )
            .unwrap();
    }
    let mut mat = open(store);
    for _ in 0..3 {
        mat.cmd(MatCommand::AwardVictory {
            winner: Side::Red,
            by: WinBy::NoShow,
            target: None,
        })
        .unwrap();
    }
    assert_eq!(mat.session.selected(), Some((DivisionId(1), Some(FINAL))));
    assert!(mat.session.operator_view().extra_pair.is_none());
}

#[test]
fn queue_two_pending_finals_cannot_use_the_same_athlete_as_an_interlude() {
    let mut mat = prep_finals(Discipline::Tul, true);
    // The operator selected both semis manually. Like a newly received draw,
    // they bypassed the automatic choice of an independent replacement.
    for key in [SEMI_0, SEMI_1] {
        mat.cmd(MatCommand::SelectBout {
            division: DivisionId(3),
            key,
            confirmed: false,
        })
        .unwrap();
        mat.session
            .handle(
                MatCommand::AwardVictory {
                    winner: Side::Red,
                    by: WinBy::NoShow,
                    target: None,
                },
                at(15_000),
            )
            .unwrap();
    }
    mat.session.handle(MatCommand::Refresh, at(15_001)).unwrap();
    assert_eq!(mat.session.selected(), Some((DivisionId(3), Some(FINAL))));
    let rest = mat.session.operator_view().final_recovery.unwrap();
    assert_eq!(
        (rest.division, rest.until_ms),
        (DivisionId(3), at(135_000).0)
    );
    assert!(rest.interlude.is_none());
    assert!(mat.session.operator_view().extra_pair.is_none());
    // On a receiving mat the previous final may still be selected when
    // the latest semifinal reaches the local history.
    mat.cmd(MatCommand::SelectBout {
        division: DivisionId(2),
        key: FINAL,
        confirmed: false,
    })
    .unwrap();
    mat.session.handle(MatCommand::Refresh, at(15_002)).unwrap();
    let updated = mat.session.operator_view().final_recovery.unwrap();
    assert_eq!(updated.division, DivisionId(2));
    assert_eq!(updated.until_ms, rest.until_ms);
    assert!(updated.interlude.is_none());
}

#[test]
fn queue_no_extra_pair_after_a_normal_length_interlude() {
    let mut mat = prep_finals(Discipline::Tul, false);
    mat.session
        .handle(
            MatCommand::AwardVictory {
                winner: Side::Blue,
                by: WinBy::NoShow,
                target: None,
            },
            at(120_010),
        )
        .unwrap();
    assert_eq!(mat.session.selected(), Some((DivisionId(2), Some(FINAL))));
    assert!(mat.session.operator_view().extra_pair.is_none());
}

#[test]
fn queue_cancellation_restores_the_original_clock_and_invalidates_the_old_suggestion() {
    let mut mat = prep_finals(Discipline::Tul, false);
    let plan = mat.session.operator_view().final_recovery.unwrap();
    mat.cmd(MatCommand::SelectBout {
        division: DivisionId(3),
        key: SEMI_1,
        confirmed: false,
    })
    .unwrap();
    assert!(mat.session.operator_view().final_recovery.is_none());
    mat.cmd(MatCommand::AwardVictory {
        winner: Side::Red,
        by: WinBy::NoShow,
        target: None,
    })
    .unwrap();
    mat.cmd(MatCommand::UndoResult {
        confirmed: true,
        scope: None,
        target: None,
    })
    .unwrap();
    mat.session.handle(MatCommand::Refresh, at(55_000)).unwrap();
    mat.cmd(MatCommand::SelectBout {
        division: DivisionId(2),
        key: FINAL,
        confirmed: false,
    })
    .unwrap();
    assert_eq!(
        mat.session.operator_view().final_recovery.unwrap().until_ms,
        plan.until_ms
    );
    mat.cmd(MatCommand::ReopenBout {
        key: SEMI_1,
        confirmed: true,
    })
    .unwrap();
    mat.cmd(MatCommand::SelectBout {
        division: DivisionId(3),
        key: SEMI_0,
        confirmed: false,
    })
    .unwrap();
    assert!(mat.session.operator_view().final_recovery.is_none());
}

#[test]
fn queue_importing_an_older_result_cannot_consume_the_local_finalists_rest() {
    let mut mat = prep_finals(Discipline::Tul, false);
    let local_clock = mat.session.operator_view().final_recovery.unwrap().until_ms;
    // The local outbox received the other mat's earlier result after our semis.
    mat.session
        .handle(
            MatCommand::AwardVictory {
                winner: Side::Red,
                by: WinBy::NoShow,
                target: None,
            },
            at(-180_000),
        )
        .unwrap();
    mat.session.handle(MatCommand::Refresh, at(20_000)).unwrap();
    mat.session
        .handle(
            MatCommand::SelectBout {
                division: DivisionId(2),
                key: FINAL,
                confirmed: false,
            },
            at(20_000),
        )
        .unwrap();
    assert_eq!(
        mat.session.operator_view().final_recovery.unwrap().until_ms,
        local_clock
    );
}

#[test]
fn queue_expired_rest_does_not_restart_on_refresh() {
    let mut mat = prep_finals(Discipline::Sparring(SparringVariant::Standard), false);
    assert!(mat.session.operator_view().final_recovery.is_some());
    mat.session
        .handle(MatCommand::Refresh, at(120_010))
        .unwrap();
    assert!(mat.session.operator_view().final_recovery.is_none());
    assert_eq!(mat.session.selected(), Some((DivisionId(2), Some(FINAL))));
}

#[test]
fn queue_reserves_two_minutes_and_does_not_send_sparring_ahead_of_tul() {
    let mat = prep_finals(Discipline::Sparring(SparringVariant::Standard), false);
    assert_eq!(mat.session.selected(), Some((DivisionId(2), Some(FINAL))));
    let plan = mat.session.operator_view().final_recovery.unwrap();
    assert!(plan.interlude.is_none());
    assert_eq!(plan.until_ms, at(120_010).0);
}

#[test]
fn queue_never_calls_a_finalist_as_a_replacement() {
    let mat = prep_finals(Discipline::Tul, true);
    assert_eq!(mat.session.selected(), Some((DivisionId(2), Some(FINAL))));
    assert!(mat
        .session
        .operator_view()
        .final_recovery
        .unwrap()
        .interlude
        .is_none());
}

#[test]
fn next_bout_is_selected_on_open() {
    let mat = open(two_divisions());
    let expected = first_pending(&bracket_of(&mat.session, 2));
    assert_eq!(
        mat.session.selected(),
        Some((DivisionId(2), Some(expected)))
    );
    // Selected, not on the board: no journal yet.
    assert_eq!(mat.session.on_board(), None);
    assert!(mat.session.journal().is_none());
    assert!(journal_files(&mat.journal_dir()).is_empty());
}

#[test]
fn configured_hardware_sparring_waits_for_the_correct_preset() {
    let mut store = two_divisions();
    let (mut division, bracket, scored) = store.load_division(DivisionId(2)).unwrap();
    division.round_rules = Some(champ_core::RoundRules {
        rounds: 1,
        round_seconds: 90,
        break_seconds: 60,
        tie_break: SparringTieBreak::default(),
    });
    store
        .save_division(&division, bracket.as_ref(), scored.as_ref())
        .unwrap();
    let mut mat = open(store);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();

    let wrong = idle();
    mat.frame(wrong.clone());
    let mismatch = mat
        .session
        .hints()
        .iter()
        .find(|hint| matches!(hint, Hint::SetUpTheBox(_)))
        .cloned()
        .unwrap();
    assert!(snapshots(&mat.session).is_empty());
    mat.frame(board([1, 1, 0, 0], [0; 4], true));
    assert!(snapshots(&mat.session).is_empty());
    assert!(mat.session.hints().contains(&mismatch));
    assert!(matches!(
        mat.cmd(confirm(Side::Red, WinBy::Votes)),
        Err(MatError::BoardNotCleared)
    ));

    let mut correct = idle();
    correct.timer = ClockTime::from_seconds(90);
    correct.round = 1;
    let mut wrong_mode = correct.clone();
    wrong_mode.mode = champ_bout::Mode::TeamSparring;
    mat.frame(wrong_mode.clone());
    assert!(snapshots(&mat.session).is_empty());
    assert!(matches!(
        mat.session.hints().iter().find(|hint| matches!(hint, Hint::SetUpTheBox(_))),
        Some(Hint::SetUpTheBox(differences)) if matches!(differences.as_slice(),
            [champ_bout::SetupDifference::Mode { shown: champ_bout::Mode::TeamSparring, .. }])
    ));

    mat.frame(correct.clone());
    assert_eq!(snapshots(&mat.session), [correct.clone()]);
    assert!(!mat.session.hints().contains(&mismatch));

    // A mode change after a matching idle frame closes the gate again.
    mat.frame(wrong_mode);
    mat.frame(board([1, 1, 0, 0], [0; 4], true));
    assert_eq!(snapshots(&mat.session), [correct.clone()]);
    assert!(mat.session.hints().contains(&Hint::StaleBoard));

    mat.frame(wrong);
    mat.frame(board([1, 1, 0, 0], [0; 4], true));
    assert_eq!(snapshots(&mat.session), [correct.clone()]);
    assert!(mat.session.hints().contains(&mismatch));

    mat.frame(correct);
    let mut running = board([0; 4], [0; 4], true);
    running.timer = ClockTime::from_seconds(85);
    mat.frame(running.clone());
    let mut paused = running;
    paused.flags.main_timer_running = false;
    mat.frame(paused.clone());
    mat.frame(paused);
    assert!(!mat.session.hints().contains(&Hint::StaleBoard));
    assert!(!mat
        .session
        .hints()
        .iter()
        .any(|hint| matches!(hint, Hint::SetUpTheBox(_))));

    mat.frame(board([1, 1, 1, 0], [0, 0, 0, 1], false));
    assert!(mat.cmd(confirm(Side::Red, WinBy::Votes)).is_ok());
}

#[test]
fn show_on_board_writes_setup_first() {
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    let files = journal_files(&mat.journal_dir());
    assert_eq!(files.len(), 1);
    let name = files[0].file_name().unwrap().to_str().unwrap().to_string();
    assert!(name.starts_with("bout-") && name.ends_with(&format!("-{}.jnl", T0 + 10)));
    let body = records(&files[0]);
    let RecordBody::Setup(setup) = &body[0] else {
        panic!("the first record is the setup, got {:?}", body[0]);
    };
    assert_eq!(setup.category, "Спарринг · Группа 2");
    assert_eq!(mat.fake.setups(), 1);
    let state = mat.session.store().load_mat_state().unwrap().unwrap();
    assert!(state.on_board);
    assert_eq!(state.division, DivisionId(2));
    // Relative to the journals folder, which moves with the tournament.
    assert_eq!(
        state.journal_path,
        files[0].strip_prefix(mat.dir.path()).unwrap()
    );
    assert_eq!(mat.session.journal_path(), Some(files[0].as_path()));
}

#[test]
fn hybrid_ready_before_show_does_not_need_a_duplicate_panel_frame() {
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::SetJudgeSource {
        judge: JudgeId::ALL[0],
        source: JudgeSource::Phone,
    })
    .unwrap();
    mat.frame(idle());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    // The tracker emits only changed frames. Start is the next one.
    mat.frame(board([0, 1, 0, 0], [0; 4], true));
    assert!(!mat.session.hints().contains(&Hint::StaleBoard));
    assert_eq!(snapshots(&mat.session).last().unwrap().red.points[1], 1);
}

#[test]
fn stale_board_is_not_the_new_bout() {
    let mut mat = open(two_divisions());
    // The box still shows the last bout when the new one goes on the board.
    mat.frame(board([3, 2, 2, 1], [0, 1, 0, 0], false));
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(board([3, 2, 2, 1], [0, 1, 0, 0], false));
    assert!(snapshots(&mat.session).is_empty());
    assert!(mat.session.hints().contains(&Hint::StaleBoard));
    // Shown to the operator all the same.
    assert_eq!(mat.session.frame().unwrap().red.points[0], 3);
    // СТОП clears it: from the idle frame on, the frames are the new bout's.
    mat.frame(idle());
    mat.frame(board([1, 0, 0, 0], [0, 0, 0, 0], true));
    assert_eq!(
        snapshots(&mat.session),
        vec![idle(), board([1, 0, 0, 0], [0, 0, 0, 0], true)]
    );
    assert!(!mat.session.hints().contains(&Hint::StaleBoard));
}

#[test]
fn select_refused_while_running() {
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    // Nothing played: the operator may switch, and back.
    let (_, Some(first)) = mat.session.selected().unwrap() else {
        panic!("a bout is selected");
    };
    let other_semi = if first == SEMI_0 { SEMI_1 } else { SEMI_0 };
    let select = |key| MatCommand::SelectBout {
        division: DivisionId(2),
        key,
        confirmed: false,
    };
    let (other, back) = (select(other_semi), select(first));
    mat.cmd(other.clone()).unwrap();
    assert_eq!(mat.session.on_board(), None);
    mat.cmd(back).unwrap();
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());

    // The timer runs: asked first.
    let mut running = idle();
    running.flags.main_timer_running = true;
    mat.frame(running);
    assert!(matches!(
        mat.cmd(other.clone()),
        Err(MatError::NeedsConfirmation)
    ));
    assert!(matches!(
        mat.cmd(MatCommand::SelectDivision {
            division: DivisionId(1),
            confirmed: false,
        }),
        Err(MatError::NeedsConfirmation)
    ));
    // Stopped with points: still asked.
    mat.frame(board([1, 0, 0, 0], [0, 0, 0, 0], false));
    assert!(matches!(
        mat.cmd(other.clone()),
        Err(MatError::NeedsConfirmation)
    ));
    assert!(mat.session.on_board().is_some());
    // Cancelled, the operator may go.
    mat.cmd(MatCommand::UndoResult {
        confirmed: true,
        scope: None,
        target: None,
    })
    .unwrap();
    mat.cmd(other).unwrap();
    assert_eq!(
        mat.session.selected(),
        Some((DivisionId(2), Some(other_semi)))
    );
}

/// Two personal tul divisions of two entrants: 3 first, then 7.
fn tul_store() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    for (id, seq) in [(3, 1), (7, 2)] {
        let entrants = ids(id * 100, 2);
        save(
            &mut store,
            &division(id, seq, Discipline::Tul, &entrants),
            &drawn(&entrants),
        );
    }
    store
}

fn tk(session: &mut MatSession, button: TkButton, ms: i64) {
    session
        .handle(MatCommand::Press(Input::Timekeeper(button)), at(ms))
        .unwrap();
    session.pump(at(ms));
}

#[test]
fn an_unresolved_tul_tie_counts_as_a_bout_in_progress() {
    let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(champ_bout::Mode::Tul);
    let (mut session, _dir) = open_emulator(tul_store(), setup);
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    session.pump(at(10));
    // Two untouched boards: the tul ties and another is due; the cards show 100 everywhere.
    tk(&mut session, TkButton::Start, 1_000);
    tk(&mut session, TkButton::Stop, 2_000);
    let journal = session.journal().unwrap();
    assert!(journal.derived_tul().unwrap().another_tul_due);
    assert!(!journal.last_state().unwrap().flags.main_timer_running);
    assert!(matches!(
        session.handle(
            MatCommand::SelectDivision {
                division: DivisionId(7),
                confirmed: false,
            },
            at(3_000)
        ),
        Err(MatError::NeedsConfirmation)
    ));
}

#[test]
fn double_confirm_is_one_result() {
    let mut mat = red_won_on_the_board();
    let (division, key) = mat.session.on_board().unwrap();
    mat.cmd(confirm(Side::Red, WinBy::Votes)).unwrap();
    mat.cmd(confirm(Side::Red, WinBy::Votes)).unwrap();
    let b = bracket_of(&mat.session, division.0);
    assert_eq!(b.bout(key).unwrap().attempts.len(), 1);
    let outbox = mat.session.store().load_outbox().unwrap();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].attempt_seq, 1);
    let BoutKey::Main { round, pair } = key else {
        panic!("a main bout");
    };
    assert_eq!(outbox[0].id, format!("2-{round}-{pair}-1"));
    // Another winner for the same bout is not a repeat.
    assert!(matches!(
        mat.cmd(confirm(Side::Blue, WinBy::Votes)),
        Err(MatError::NothingToConfirm)
    ));
}

#[test]
fn confirm_advances_the_winner_and_selects_next() {
    let mut mat = red_won_on_the_board();
    let (_, key) = mat.session.on_board().unwrap();
    let path = mat.session.journal_path().unwrap().to_path_buf();
    let before = bracket_of(&mat.session, 2);
    let (red, _) = before.bout_entrants(key).unwrap();
    mat.cmd(confirm(Side::Red, WinBy::Votes)).unwrap();

    let b = bracket_of(&mat.session, 2);
    assert_eq!(b.bout(key).unwrap().winner, Some(champ_core::Side::Red));
    let (final_red, final_blue) = b.bout_entrants(FINAL).unwrap();
    assert!(final_red == red || final_blue == red);
    // The journal is closed with the confirmation, and the next bout is selected.
    assert_eq!(mat.session.on_board(), None);
    assert_eq!(mat.session.store().load_mat_state().unwrap(), None);
    assert!(matches!(
        records(&path).last(),
        Some(RecordBody::Operator(OperatorAction::WinnerConfirmed {
            winner: Side::Red,
            by: WinBy::Votes
        }))
    ));
    assert_eq!(
        mat.session.selected(),
        Some((DivisionId(2), Some(first_pending(&b))))
    );
    assert_ne!(first_pending(&b), key);
}

#[test]
fn a_winner_the_votes_deny_is_refused_and_the_bout_stays() {
    let mut mat = red_won_on_the_board();
    assert!(matches!(
        mat.cmd(confirm(Side::Blue, WinBy::Votes)),
        Err(MatError::Bracket(BracketError::OutcomeContradictsVotes(_)))
    ));
    assert!(mat.session.on_board().is_some());
    assert!(mat.session.store().load_outbox().unwrap().is_empty());
}

#[test]
fn undo_needs_confirmation() {
    let mut mat = red_won_on_the_board();
    let (_, key) = mat.session.on_board().unwrap();
    let path = mat.session.journal_path().unwrap().to_path_buf();
    mat.cmd(confirm(Side::Red, WinBy::Votes)).unwrap();
    assert!(matches!(
        mat.cmd(MatCommand::UndoResult {
            confirmed: false,
            scope: None,
            target: None
        }),
        Err(MatError::NeedsConfirmation)
    ));
    assert!(matches!(
        mat.cmd(MatCommand::ReopenBout {
            key,
            confirmed: false
        }),
        Err(MatError::NeedsConfirmation)
    ));
    assert!(bracket_of(&mat.session, 2)
        .bout(key)
        .unwrap()
        .winner
        .is_some());

    // The next bout is on the board, unplayed: it makes way for the undo.
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    assert_ne!(mat.session.on_board().map(|(_, k)| k), Some(key));
    mat.cmd(MatCommand::UndoResult {
        confirmed: true,
        scope: None,
        target: None,
    })
    .unwrap();
    assert_eq!(mat.session.on_board(), None);
    assert_eq!(mat.session.store().load_mat_state().unwrap(), None);
    let b = bracket_of(&mat.session, 2);
    assert_eq!(b.bout(key).unwrap().winner, None);
    assert!(b.bout(key).unwrap().attempts.is_empty());
    assert!(matches!(
        records(&path).last(),
        Some(RecordBody::Operator(OperatorAction::ResultCancelled))
    ));
    assert_eq!(mat.session.selected(), Some((DivisionId(2), None)));

    // Given again, the result has outbox rows of its own.
    mat.cmd(MatCommand::SelectBout {
        division: DivisionId(2),
        key,
        confirmed: false,
    })
    .unwrap();
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.session.pump(at(30));
    mat.fake.push(idle());
    mat.fake.push(board([0, 0, 0, 1], [1, 1, 1, 0], false));
    mat.session.pump(at(40));
    mat.session
        .handle(confirm(Side::Blue, WinBy::Votes), at(50))
        .unwrap();
    // The first result, its cancellation, and the second result.
    let outbox = mat.session.store().load_outbox().unwrap();
    assert_eq!(
        outbox.iter().map(|i| i.attempt_seq).collect::<Vec<_>>(),
        vec![1, 1, 2]
    );
    let cancelled: serde_json::Value = serde_json::from_str(&outbox[1].payload_json).unwrap();
    assert_eq!(cancelled["kind"], "cancelled");
    assert_eq!(cancelled["cancels"], serde_json::json!([outbox[0].id]));
    assert_ne!(outbox[1].id, outbox[0].id);
    let b = bracket_of(&mat.session, 2);
    assert_eq!(b.bout(key).unwrap().winner, Some(champ_core::Side::Blue));
}

#[test]
fn hardware_refuses_press() {
    let mut mat = open(two_divisions());
    let press = MatCommand::Press(Input::Judge {
        judge: JudgeId::new(1).unwrap(),
        button: JudgeButton::Point {
            side: Side::Red,
            value: 1,
        },
    });
    assert!(matches!(
        mat.cmd(press),
        Err(MatError::Device(DeviceError::Unsupported))
    ));
    assert!(matches!(
        mat.cmd(MatCommand::ManualEdit(Edit::Round(1))),
        Err(MatError::Device(DeviceError::Unsupported))
    ));
}

#[test]
fn setup_refused_by_device_is_only_a_hint() {
    let fake = Fake {
        refuse: Some(DeviceError::BoutInProgress),
        ..Fake::default()
    };
    let mut mat = open_with(two_divisions(), fake);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    assert!(mat.session.on_board().is_some());
    assert!(mat
        .session
        .hints()
        .contains(&Hint::SetupNotSent(DeviceError::BoutInProgress)));
    assert_eq!(journal_files(&mat.journal_dir()).len(), 1);
    // The bout goes on from the box's own frames.
    mat.frame(idle());
    assert_eq!(snapshots(&mat.session).len(), 1);
}

/// A 1:00 x 1 bout of two entrants on the emulator.
fn one_round_store(discipline: Discipline) -> Store {
    let mut store = Store::open_in_memory().unwrap();
    let entrants = ids(400, 2);
    let mut d = division(4, 1, discipline, &entrants);
    d.round_rules = Some(RoundRules {
        round_seconds: 60,
        break_seconds: 30,
        rounds: 1,
        tie_break: SparringTieBreak::default(),
    });
    save(&mut store, &d, &drawn(&entrants));
    store
}

fn point(session: &mut MatSession, judge: u8, side: Side, ms: i64) {
    session
        .handle(
            MatCommand::Press(Input::Judge {
                judge: JudgeId::new(judge).unwrap(),
                button: JudgeButton::Point { side, value: 1 },
            }),
            at(ms),
        )
        .unwrap();
    session.pump(at(ms));
}

#[test]
fn tie_keeps_the_bout_open_for_the_extra_round() {
    let standard = Discipline::Sparring(SparringVariant::Standard);
    let (mut session, _dir) = open_emulator(
        one_round_store(standard),
        BoutSetup::sparring(ROUND_PRESETS[0]),
    );
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    session.pump(at(10));
    tk(&mut session, TkButton::Start, 1_000);
    session.pump(at(62_000));
    let derived = session.journal().unwrap().derived().unwrap();
    assert_eq!(derived.verdict, champ_bout::Verdict::ExtraRoundDue);
    // A winner by votes the cards do not give is refused, and the bout stays on the board.
    assert!(matches!(
        session.handle(confirm(Side::Red, WinBy::Votes), at(63_000)),
        Err(MatError::Bracket(BracketError::OutcomeContradictsVotes(_)))
    ));
    assert!(session.on_board().is_some());

    // The extra round in the same journal.
    tk(&mut session, TkButton::Start, 64_000);
    for judge in 1..=3 {
        point(&mut session, judge, Side::Red, 65_000 + i64::from(judge));
    }
    session.pump(at(130_000));
    session
        .handle(confirm(Side::Red, WinBy::ExtraRound), at(131_000))
        .unwrap();
    let b = bracket_of(&session, 4);
    let attempts = &b.bout(FINAL).unwrap().attempts;
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].outcome, AttemptOutcome::Tie);
    assert_eq!(
        attempts[1].outcome,
        AttemptOutcome::Winner {
            side: champ_core::Side::Red,
            method: WinMethod::ExtraRound
        }
    );
    assert_eq!(session.store().load_outbox().unwrap().len(), 2);
}

#[test]
fn full_light_once_comes_from_the_tournament() {
    let mut store = one_round_store(Discipline::Sparring(SparringVariant::FullLight));
    store
        .save_settings(&TournamentSettings {
            fl_remark_deduction: FlRemarkDeduction::Once,
            ..TournamentSettings::default()
        })
        .unwrap();
    let mut mat = open(store);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    let RecordBody::Setup(setup) = &mat.session.journal().unwrap().records()[0].body else {
        panic!("setup first");
    };
    assert_eq!(setup.rules, champ_bout::RuleSet::FullLight);
    assert_eq!(setup.remark_deduction, RemarkDeduction::Once);
    // Red 2 on judge 1 and six remarks: judge 1 stays Red's under `Once`.
    let mut matching_idle = idle();
    matching_idle.round = 1;
    matching_idle.timer = ClockTime::from_seconds(60);
    mat.frame(matching_idle);
    let mut cards = board([2, 0, 0, 0], [0, 0, 0, 0], false);
    cards.red.remarks = 6;
    mat.frame(cards);
    let derived = mat.session.journal().unwrap().derived().unwrap();
    assert_eq!(derived.votes.red, 1);
    assert_eq!(derived.votes.blue, 3);
    mat.cmd(confirm(Side::Blue, WinBy::Votes)).unwrap();
    let b = bracket_of(&mat.session, 4);
    let attempt = &b.bout(FINAL).unwrap().attempts[0];
    let champ_core::AttemptScores::Sparring(scores) = &attempt.scores else {
        panic!("sparring scores");
    };
    assert_eq!(scores.red.remarks, 6);
    assert_eq!(
        champ_core::sparring_tally(
            &scores.judges,
            scores.red,
            scores.blue,
            SparringVariant::FullLight,
            FlRemarkDeduction::Once
        ),
        scores.tally
    );
}

#[test]
fn two_tul_meeting_records_each_performance() {
    record_two_tuls(false);
}

#[test]
fn stage_format_final_records_both_tuls_and_survives_replay() {
    record_two_tuls(true);
}

fn record_two_tuls(by_stage: bool) {
    let mut store = Store::open_in_memory().unwrap();
    let entrants = ids(500, 2);
    let mut d = division(5, 1, Discipline::Tul, &entrants);
    if by_stage {
        d.stage_format = Some(
            champ_core::StageSchedule::new(vec![
                champ_core::StageFormat::Tul {
                    from: champ_core::StageFrom::LastRounds,
                    count: 1,
                    tuls: TulsPerMeeting::Two,
                },
                champ_core::StageFormat::Tul {
                    from: champ_core::StageFrom::LastRounds,
                    count: 2,
                    tuls: TulsPerMeeting::One,
                },
            ])
            .unwrap(),
        );
    } else {
        d.tuls_per_meeting = TulsPerMeeting::Two;
    }
    save(&mut store, &d, &drawn(&entrants));
    let setup = BoutSetup::sparring(ROUND_PRESETS[0])
        .with_mode(champ_bout::Mode::Tul)
        .with_tuls(2);
    let (mut session, _dir) = open_emulator(store, setup);
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    session.pump(at(10));
    tk(&mut session, TkButton::Start, 1_000);
    tk(&mut session, TkButton::Start, 2_000);
    for judge in 1..=2 {
        session
            .handle(
                MatCommand::Press(Input::Judge {
                    judge: JudgeId::new(judge).unwrap(),
                    button: JudgeButton::Tul {
                        performer: Side::Blue,
                        button: champ_bout::TulButton::B1,
                    },
                }),
                at(3_000),
            )
            .unwrap();
    }
    tk(&mut session, TkButton::Stop, 4_000);
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(5_000))
        .unwrap();
    let b = bracket_of(&session, 5);
    let bout = b.bout(FINAL).unwrap();
    assert_eq!(bout.attempts.len(), 2);
    assert_eq!(bout.winner, Some(champ_core::Side::Red));
    assert_eq!(session.store().load_outbox().unwrap().len(), 2);
    if by_stage {
        let mut replay = b.clone();
        replay.undo_last_attempt(FINAL).unwrap();
        assert_eq!(
            replay.tul_status(FINAL, d.tuls_at(&replay, FINAL)).unwrap(),
            champ_core::TulMeetingStatus::InProgress {
                performed: 1,
                required: 2
            }
        );
        let last = &bout.attempts[1];
        let champ_core::AttemptScores::Tul(pass) = &last.scores else {
            panic!("expected a second tul");
        };
        // Re-applying the same journal row twice must only restore one pass.
        for _ in 0..2 {
            replay
                .record_tul_pass(FINAL, last.seq, pass.clone(), d.tuls_at(&replay, FINAL))
                .unwrap();
        }
        assert_eq!(replay.bout(FINAL).unwrap(), bout);
    }
}

fn tul_press(session: &mut MatSession, judge: u8, performer: Side, ms: i64) {
    session
        .handle(
            MatCommand::Press(Input::Judge {
                judge: JudgeId::new(judge).unwrap(),
                button: JudgeButton::Tul {
                    performer,
                    button: champ_bout::TulButton::B1,
                },
            }),
            at(ms),
        )
        .unwrap();
    session.pump(at(ms));
}

/// A traditional division of one pair on the emulator, on the board.
fn traditional_on_the_board() -> (MatSession, TempDir) {
    let mut store = Store::open_in_memory().unwrap();
    let entrants = ids(600, 2);
    let mut d = division(6, 1, Discipline::Traditional, &entrants);
    d.mode = champ_core::Mode::Pair;
    save(&mut store, &d, &drawn(&entrants));
    // A second division to go to.
    let others = ids(800, 2);
    let mut other = division(8, 2, Discipline::Traditional, &others);
    other.mode = champ_core::Mode::Pair;
    save(&mut store, &other, &drawn(&others));
    let setup =
        BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(champ_bout::Mode::TraditionalSparring);
    let (mut session, dir) = open_emulator(store, setup);
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    session.pump(at(10));
    (session, dir)
}

fn offers_a_winner(session: &MatSession) -> bool {
    let board_winner = match session.board_view() {
        BoardView::Traditional { winner, .. } => winner,
        other => panic!("a traditional board, got {other:?}"),
    };
    let offered = matches!(
        session.operator_view().primary_action,
        PrimaryAction::ConfirmWinner { .. }
    );
    assert_eq!(
        board_winner, None,
        "the hall does not see a provisional winner"
    );
    offered
}

/// Red's run of 1:05 from `from` ms, judge 4 taking 0.5 from Red, and Blue's start 4 s after it with
/// three judges taking 0.5 from Blue.
fn red_run_then_blue_start(session: &mut MatSession, from: i64) {
    tk(session, TkButton::Start, from);
    tul_press(session, 4, Side::Red, from + 1_000);
    session.pump(at(from + 65_000));
    tk(session, TkButton::Stop, from + 65_000);
    assert!(!offers_a_winner(session), "Blue has not run");
    tk(session, TkButton::Start, from + 69_000);
    for judge in 1..=3 {
        tul_press(session, judge, Side::Blue, from + 70_000 + i64::from(judge));
    }
}

#[test]
fn a_traditional_bout_of_two_valid_runs_is_confirmed() {
    let (mut session, _dir) = traditional_on_the_board();
    red_run_then_blue_start(&mut session, 1_000);
    assert!(!offers_a_winner(&session));
    session.pump(at(135_000));
    tk(&mut session, TkButton::Stop, 135_000);
    let journal = session.journal().unwrap();
    assert_eq!(journal.derived_tul().unwrap().winner, Some(Side::Red));
    assert!(offers_a_winner(&session));
    assert!(matches!(
        session.operator_view().primary_action,
        PrimaryAction::ConfirmWinner {
            winner: Side::Red,
            by: WinBy::Votes,
            ..
        }
    ));
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(136_000))
        .unwrap();
    let b = bracket_of(&session, 6);
    let bout = b.bout(FINAL).unwrap();
    assert_eq!(bout.attempts.len(), 1);
    assert_eq!(bout.winner, Some(champ_core::Side::Red));
    assert_eq!(session.store().load_outbox().unwrap().len(), 1);
}

#[test]
fn a_pause_in_blues_run_after_a_minute_offers_no_winner() {
    let (mut session, _dir) = traditional_on_the_board();
    red_run_then_blue_start(&mut session, 1_000);
    session.pump(at(132_000));
    tk(&mut session, TkButton::Pause, 132_000);
    session.pump(at(140_000));
    let journal = session.journal().unwrap();
    assert!(!journal.last_state().unwrap().flags.main_timer_running);
    assert_eq!(journal.derived_tul().unwrap().winner, None);
    assert!(!offers_a_winner(&session));
}

#[test]
fn an_abort_in_blues_run_after_a_minute_offers_no_winner() {
    let (mut session, _dir) = traditional_on_the_board();
    red_run_then_blue_start(&mut session, 1_000);
    session.pump(at(132_000));
    tk(&mut session, TkButton::RoundAbort, 132_000);
    session.pump(at(140_000));
    assert_eq!(
        session.journal().unwrap().derived_tul().unwrap().winner,
        None
    );
    assert!(!offers_a_winner(&session));
    // Blue runs again, and its stop decides.
    tk(&mut session, TkButton::Start, 141_000);
    session.pump(at(206_000));
    tk(&mut session, TkButton::Stop, 206_000);
    assert!(offers_a_winner(&session));
}

#[test]
fn an_abort_in_reds_run_after_a_minute_and_reds_repeat_offer_no_winner() {
    let (mut session, _dir) = traditional_on_the_board();
    tk(&mut session, TkButton::Start, 1_000);
    tul_press(&mut session, 4, Side::Red, 2_000);
    session.pump(at(63_000));
    tk(&mut session, TkButton::RoundAbort, 63_000);
    // Red again, with the deduction standing.
    tk(&mut session, TkButton::Start, 66_000);
    session.pump(at(131_000));
    tk(&mut session, TkButton::Stop, 131_000);
    assert_eq!(
        session.journal().unwrap().derived_tul().unwrap().winner,
        None
    );
    assert!(!offers_a_winner(&session), "Blue has not run");
    tk(&mut session, TkButton::Start, 135_000);
    for judge in 1..=3 {
        tul_press(&mut session, judge, Side::Blue, 136_000 + i64::from(judge));
    }
    session.pump(at(200_000));
    tk(&mut session, TkButton::Stop, 200_000);
    assert!(offers_a_winner(&session));
}

#[test]
fn reds_run_on_an_untouched_board_asks_before_the_bout_leaves() {
    let (mut session, _dir) = traditional_on_the_board();
    tk(&mut session, TkButton::Start, 1_000);
    session.pump(at(66_000));
    tk(&mut session, TkButton::Stop, 66_000);
    session.pump(at(70_000));
    let state = session.journal().unwrap().last_state().unwrap().clone();
    assert_eq!(
        (state.timer, state.red.points, state.blue.points),
        (champ_bout::ClockTime::ZERO, [100; 5], [100; 5]),
        "the board reads idle"
    );
    assert!(matches!(
        session.handle(
            MatCommand::SelectDivision {
                division: DivisionId(8),
                confirmed: false,
            },
            at(71_000)
        ),
        Err(MatError::NeedsConfirmation)
    ));
    assert!(session.on_board().is_some());
    // Confirmed, the bout leaves the board, its journal closed with the cancellation.
    let path = session.journal_path().unwrap().to_path_buf();
    session
        .handle(
            MatCommand::SelectDivision {
                division: DivisionId(8),
                confirmed: true,
            },
            at(72_000),
        )
        .unwrap();
    assert_eq!(session.on_board(), None);
    assert_eq!(session.selected().map(|(d, _)| d), Some(DivisionId(8)));
    assert_eq!(
        records(&path).last(),
        Some(&RecordBody::Operator(OperatorAction::ResultCancelled))
    );
}

#[test]
fn a_red_run_with_nothing_taken_holds_the_winner_for_the_operator() {
    let (mut session, _dir) = traditional_on_the_board();
    tk(&mut session, TkButton::Start, 1_000);
    session.pump(at(66_000));
    tk(&mut session, TkButton::Stop, 66_000);
    tk(&mut session, TkButton::Start, 70_000);
    for judge in 1..=3 {
        tul_press(&mut session, judge, Side::Blue, 71_000 + i64::from(judge));
    }
    session.pump(at(135_000));
    tk(&mut session, TkButton::Stop, 135_000);
    assert!(!offers_a_winner(&session));
    assert!(session
        .prompts()
        .iter()
        .any(|p| p.prompt == champ_bout::Prompt::TraditionalWinnerHeld { winner: Side::Red }));
    // The operator's own confirmation still stands on the cards.
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(136_000))
        .unwrap();
    let b = bracket_of(&session, 6);
    assert_eq!(b.bout(FINAL).unwrap().winner, Some(champ_core::Side::Red));
}

// ---- a team match with an extra bout ----

fn member_entry(id: i64, name: &str) -> AthleteEntry {
    AthleteEntry {
        id: EntryId(id),
        delegation_id: DelegationId(1),
        full_name: name.into(),
        sex: Sex::Male,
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
    }
}

fn team(id: i64, name: &str, members: &[i64]) -> Team {
    Team {
        id: TeamId(id),
        delegation_id: DelegationId(1),
        mode: Mode::Team,
        name: name.into(),
        sex: Some(Sex::Male),
        age: None,
        qual: None,
        disciplines: BTreeSet::from([Discipline::Sparring(SparringVariant::Standard)]),
        members: members
            .iter()
            .map(|&m| TeamMember {
                entry_id: EntryId(m),
                is_captain: false,
                is_reserve: false,
            })
            .collect(),
        affiliation: Affiliation::default(),
    }
}

fn team_store() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    fill_teams(&mut store);
    store
}

fn fill_teams(store: &mut Store) {
    store
        .save_delegations(&[Delegation {
            id: DelegationId(1),
            name: "Сборная".into(),
            affiliation: Affiliation::default(),
        }])
        .unwrap();
    store
        .save_entries(&[
            member_entry(11, "Иван Тестов"),
            member_entry(21, "Пётр Образцов"),
        ])
        .unwrap();
    store
        .save_teams(&[team(1, "Первые", &[11]), team(2, "Вторые", &[21])])
        .unwrap();
    let entrants = ids(600, 2);
    let mut d = division(
        6,
        1,
        Discipline::Sparring(SparringVariant::Standard),
        &entrants,
    );
    d.mode = Mode::Team;
    for (entry, team) in d.entrants.iter_mut().zip([1, 2]) {
        entry.participant = Participant::Team(TeamId(team));
    }
    save(store, &d, &drawn(&entrants));
}

fn fight(round: u8, red: [u8; 4], blue: [u8; 4]) -> BoutState {
    let mut s = BoutState::blank(champ_bout::Mode::TeamSparring);
    s.red.points[..4].copy_from_slice(&red);
    s.blue.points[..4].copy_from_slice(&blue);
    s.round = round;
    s
}

fn ready_team() -> BoutState {
    let mut state = fight(5, [0; 4], [0; 4]);
    state.timer = ClockTime::from_seconds(60);
    state
}

#[test]
fn namesakes_are_distinguishable_in_the_extra_fight_and_printed_protocol() {
    let mut store = team_store();
    store
        .save_entries(&[
            member_entry(11, "Иван Тестов"),
            member_entry(12, "Иван Тестов"),
            member_entry(21, "Пётр Образцов"),
        ])
        .unwrap();
    store
        .save_teams(&[team(1, "Первые", &[11, 12]), team(2, "Вторые", &[21])])
        .unwrap();
    let mut mat = open(store);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(ready_team());
    for round in 1..=5 {
        mat.frame(fight(round, [1, 1, 0, 0], [0, 0, 1, 1]));
    }
    mat.frame(fight(6, [0, 0, 0, 1], [1, 1, 1, 0]));
    let view = mat.session.operator_view().team_match.unwrap();
    let red = view.red_fighters.last().unwrap().clone();
    let blue = view.blue_fighters.last().unwrap().clone();
    assert!([&red, &blue].iter().any(|name| name.ends_with(" #12")));
    mat.cmd(MatCommand::ExtraBoutFighters {
        red: red.clone(),
        blue: blue.clone(),
    })
    .unwrap();
    mat.cmd(confirm(Side::Blue, WinBy::MatchScore)).unwrap();
    let protocol = mat.session.bout_protocol(DivisionId(6), FINAL).unwrap();
    assert_eq!(protocol.team_fights.len(), 6);
    let last = protocol.team_fights.last().unwrap();
    assert_eq!(last.red.as_ref(), Some(&red));
    assert_eq!(last.blue.as_ref(), Some(&blue));
    mat.cmd(MatCommand::SelectBout {
        division: DivisionId(6),
        key: FINAL,
        confirmed: false,
    })
    .unwrap();
    let saved = mat.session.operator_view().team_match.unwrap();
    assert!(saved.extra_due);
    assert!(saved.red_fighters.contains(&red));
    assert!(saved.blue_fighters.contains(&blue));
    assert_eq!(saved.extra_fighters, Some((red, blue)));
}

#[test]
fn legacy_extra_fighter_name_must_be_unambiguous_within_its_own_team() {
    for duplicate_within_team in [false, true] {
        let mut store = team_store();
        store
            .save_entries(&[
                member_entry(11, "Иван Тестов"),
                member_entry(12, "Иван Тестов"),
                member_entry(21, "Иван Тестов"),
            ])
            .unwrap();
        if duplicate_within_team {
            store
                .save_teams(&[team(1, "Первые", &[11, 12]), team(2, "Вторые", &[21])])
                .unwrap();
        }
        let mut mat = open(store);
        mat.cmd(MatCommand::ShowOnBoard).unwrap();
        mat.frame(ready_team());
        for round in 1..=5 {
            mat.frame(fight(round, [1, 1, 0, 0], [0, 0, 1, 1]));
        }
        mat.frame(fight(6, [0; 4], [1, 1, 1, 0]));
        mat.cmd(MatCommand::ExtraBoutFighters {
            red: "Иван Тестов".into(),
            blue: "Иван Тестов".into(),
        })
        .unwrap();
        let result = mat.cmd(confirm(Side::Blue, WinBy::MatchScore));
        if duplicate_within_team {
            assert!(matches!(result, Err(MatError::UnknownFighter(_))));
            assert!(session_outbox_seqs(&mat.session).is_empty());
        } else {
            result.unwrap();
            let bracket = bracket_of(&mat.session, 6);
            let extra = &bracket.bout(FINAL).unwrap().team.as_ref().unwrap().extra[0];
            assert_eq!(
                BTreeSet::from([extra.red_fighter, extra.blue_fighter]),
                BTreeSet::from([EntryId(11), EntryId(21)])
            );
        }
    }
}

#[test]
fn roster_change_between_selection_and_confirmation_refuses_the_removed_fighter() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("roster.champ");
    let mut secretary = Store::open(&path).unwrap();
    fill_teams(&mut secretary);
    let mut mat = open(Store::open(&path).unwrap());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(ready_team());
    let roster = mat.session.operator_view().team_match.unwrap();
    let selected = MatCommand::TeamBoutFighters {
        fight: 1,
        red: roster.red_roster[0].id,
        blue: roster.blue_roster[0].id,
    };
    mat.cmd(selected.clone()).unwrap();
    mat.frame(fight(1, [1, 1, 1, 0], [0, 0, 0, 1]));
    let original = secretary.load_teams().unwrap();
    let mut changed = original.clone();
    changed[0].members.clear();
    secretary.save_teams(&changed).unwrap();
    assert!(matches!(
        mat.cmd(selected),
        Err(MatError::UnknownFighter(_))
    ));
    let decision = confirm(Side::Red, WinBy::Disqualification);
    assert!(matches!(
        mat.cmd(decision.clone()),
        Err(MatError::UnknownFighter(_))
    ));
    assert!(secretary.load_outbox().unwrap().is_empty());
    assert_eq!(mat.session.on_board(), Some((DivisionId(6), FINAL)));

    secretary.save_teams(&original).unwrap();
    mat.cmd(decision).unwrap();
    // The secretary has the tournament, without the mat's journal files.
    let host = open(secretary);
    let protocol = host.session.bout_protocol(DivisionId(6), FINAL).unwrap();
    assert_eq!(protocol.status, champ_mat::views::ProtocolStatus::Missing);
    let outcome = protocol.outcome.unwrap();
    assert_eq!(
        (outcome.winner, outcome.by),
        (Side::Red, WinBy::Disqualification)
    );
    assert_eq!(protocol.team_fights.len(), 1);
}

#[test]
fn team_match_with_an_extra_bout_reaches_the_bracket() {
    let mut mat = open(team_store());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(ready_team());
    for round in 1..=5 {
        mat.frame(fight(round, [1, 1, 0, 0], [0, 0, 1, 1]));
    }
    mat.frame(fight(6, [0, 0, 0, 1], [1, 1, 1, 0]));
    // Without the fighters the extra bout cannot be written.
    assert!(matches!(
        mat.cmd(confirm(Side::Blue, WinBy::MatchScore)),
        Err(MatError::ExtraFightersMissing)
    ));
    // Red is the upper slot: name each team's member by the side the draw gave it.
    let (red, _) = bracket_of(&mat.session, 6).bout_entrants(FINAL).unwrap();
    let (red_name, blue_name, red_id, blue_id) = if red == Some(DivisionEntryId(601)) {
        ("Иван Тестов", "Пётр Образцов", EntryId(11), EntryId(21))
    } else {
        ("Пётр Образцов", "Иван Тестов", EntryId(21), EntryId(11))
    };
    // A short team can field the same member in more than one regular fight.
    for fight in 1..=5 {
        mat.cmd(MatCommand::TeamBoutFighters {
            fight,
            red: red_id,
            blue: blue_id,
        })
        .unwrap();
    }
    mat.cmd(MatCommand::ExtraBoutFighters {
        red: "Нет Такого".into(),
        blue: blue_name.into(),
    })
    .unwrap();
    assert!(matches!(
        mat.cmd(confirm(Side::Blue, WinBy::MatchScore)),
        Err(MatError::UnknownFighter(_))
    ));
    mat.cmd(MatCommand::ExtraBoutFighters {
        red: red_name.into(),
        blue: blue_name.into(),
    })
    .unwrap();
    mat.cmd(confirm(Side::Blue, WinBy::MatchScore)).unwrap();
    let b = bracket_of(&mat.session, 6);
    let bout = b.bout(FINAL).unwrap();
    assert_eq!(bout.winner, Some(champ_core::Side::Blue));
    let team = bout.team.as_ref().unwrap();
    assert_eq!(team.bouts.len(), 5);
    assert!(team
        .bouts
        .iter()
        .all(|b| (b.red_fighter, b.blue_fighter) == (Some(red_id), Some(blue_id))));
    assert_eq!(team.extra.len(), 1);
    assert_eq!(
        (team.extra[0].red_fighter, team.extra[0].blue_fighter),
        (red_id, blue_id)
    );
    assert_eq!(session_outbox_seqs(&mat.session), vec![1, 2, 3, 4, 5, 6]);
}

#[test]
fn early_team_decision_includes_only_completed_fights_and_allows_unnamed_pairs() {
    let mut mat = open(team_store());
    let (red, _) = bracket_of(&mat.session, 6).bout_entrants(FINAL).unwrap();
    let (red, blue) = if red == Some(DivisionEntryId(601)) {
        (EntryId(11), EntryId(21))
    } else {
        (EntryId(21), EntryId(11))
    };
    let pair = |fight| MatCommand::TeamBoutFighters { fight, red, blue };
    assert!(matches!(mat.cmd(pair(1)), Err(MatError::NotOnBoard)));
    mat.cmd(MatCommand::StartTeamMatch {
        coin_winner: Some(Side::Blue),
        first_out: Some(Side::Red),
        red_absent: 1,
        blue_absent: 0,
        absent_penalty: 5,
    })
    .unwrap();
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.cmd(pair(1)).unwrap();
    mat.cmd(pair(5)).unwrap();
    mat.frame(ready_team());
    mat.frame(fight(1, [1, 1, 1, 0], [0, 0, 0, 1]));
    mat.frame(fight(2, [1, 0, 0, 0], [0, 1, 1, 1]));
    mat.cmd(confirm(Side::Blue, WinBy::Operator)).unwrap();
    let bracket = bracket_of(&mat.session, 6);
    let team = bracket.bout(FINAL).unwrap().team.as_ref().unwrap();
    assert_eq!(team.bouts.len(), 2);
    assert_eq!(
        (team.bouts[0].red_fighter, team.bouts[0].blue_fighter),
        (Some(red), Some(blue))
    );
    assert_eq!(
        (team.bouts[1].red_fighter, team.bouts[1].blue_fighter),
        (None, None)
    );
    let mut setup = team.clone();
    setup.bouts.clear();
    let rows = mat.session.store().load_outbox().unwrap();
    assert_eq!(rows.len(), 3); // two regular fights and the referee's decision
    for row in rows.iter().take(2) {
        let payload: serde_json::Value = serde_json::from_str(&row.payload_json).unwrap();
        assert_eq!(payload["setup"], serde_json::to_value(&setup).unwrap());
    }
}

fn session_outbox_seqs(session: &MatSession) -> Vec<u8> {
    session
        .store()
        .load_outbox()
        .unwrap()
        .iter()
        .map(|i| i.attempt_seq)
        .collect()
}

fn tul_board(seconds: u8, red: [u8; 5], blue: [u8; 5]) -> BoutState {
    let mut s = BoutState::blank(champ_bout::Mode::Tul);
    s.timer = ClockTime {
        minutes: 0,
        seconds,
    };
    s.round = 1;
    s.red.points = red;
    s.blue.points = blue;
    s
}

#[test]
fn explicit_hardware_tul_only_confirms_after_both_regular_performances() {
    let mut store = Store::open_in_memory().unwrap();
    let entrants = ids(500, 2);
    let mut d = division(5, 1, Discipline::Tul, &entrants);
    d.tuls_per_meeting = TulsPerMeeting::Two;
    save(&mut store, &d, &drawn(&entrants));
    let mut mat = open(store);
    mat.session = mat.session.with_explicit_hardware_tul();
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(tul_board(0, [0; 5], [0; 5]));
    mat.frame(tul_board(1, [100; 5], [90; 5]));
    mat.cmd(MatCommand::CaptureTul).unwrap();
    assert!(matches!(
        mat.cmd(MatCommand::CaptureTul),
        Err(MatError::TulCaptureUnavailable)
    ));
    mat.frame(tul_board(3, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0]));
    mat.frame(tul_board(0, [0; 5], [0; 5]));
    assert!(matches!(
        mat.cmd(confirm(Side::Red, WinBy::Votes)),
        Err(MatError::TulCaptureUnavailable)
    ));
    assert!(session_outbox_seqs(&mat.session).is_empty());
    mat.frame(tul_board(1, [100; 5], [92; 5]));
    mat.cmd(MatCommand::CaptureTul).unwrap();
    mat.frame(tul_board(0, [0; 5], [0; 5]));
    assert!(matches!(
        mat.session.operator_view().primary_action,
        champ_mat::views::PrimaryAction::ConfirmWinner {
            winner: Side::Red,
            ..
        }
    ));
    let (_, key) = mat.session.on_board().unwrap();
    mat.cmd(confirm(Side::Red, WinBy::Votes)).unwrap();
    assert_eq!(session_outbox_seqs(&mat.session), vec![1, 2]);
    let bracket = bracket_of(&mat.session, 5);
    let bout = bracket.bout(key).unwrap();
    assert_eq!(bout.winner, Some(champ_core::Side::Red));
    assert_eq!(bout.tuls_required, Some(TulsPerMeeting::Two));
}

#[test]
fn an_early_stopped_two_tul_meeting_is_confirmed_after_its_tie_break() {
    let mut store = Store::open_in_memory().unwrap();
    let entrants = ids(500, 2);
    let mut d = division(5, 1, Discipline::Tul, &entrants);
    d.tuls_per_meeting = TulsPerMeeting::Two;
    save(&mut store, &d, &drawn(&entrants));
    let mut mat = open(store);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    // Stopped after the first tul: the result frame ties on one performance.
    mat.frame(tul_board(1, [100; 5], [100; 5]));
    mat.frame(tul_board(1, [97, 98, 96, 99, 95], [97, 98, 96, 99, 95]));
    mat.frame(tul_board(3, [97, 98, 96, 99, 0], [97, 98, 96, 99, 0]));
    let at_round = |mut state: BoutState| {
        state.round = 2;
        state
    };
    mat.frame(at_round(tul_board(1, [100; 5], [100; 5])));
    mat.frame(at_round(tul_board(1, [99; 5], [95; 5])));
    mat.frame(at_round(tul_board(
        3,
        [99, 99, 99, 99, 0],
        [95, 95, 95, 95, 0],
    )));
    let (_, key) = mat.session.on_board().unwrap();
    mat.cmd(confirm(Side::Red, WinBy::Votes)).unwrap();
    let b = bracket_of(&mat.session, 5);
    let bout = b.bout(key).unwrap();
    assert_eq!(bout.winner, Some(champ_core::Side::Red));
    assert_eq!(bout.tuls_required, Some(TulsPerMeeting::One));
    let rows = mat.session.store().load_outbox().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        let payload: serde_json::Value = serde_json::from_str(&row.payload_json).unwrap();
        assert_eq!(payload["kind"], "short_tul_pass");
    }
}

#[test]
fn decisive_first_extra_tul_can_be_confirmed_while_second_stage_is_running() {
    let mut store = Store::open_in_memory().unwrap();
    let entrants = ids(500, 2);
    let mut d = division(5, 1, Discipline::Tul, &entrants);
    d.tuls_per_meeting = TulsPerMeeting::Two;
    save(&mut store, &d, &drawn(&entrants));
    let mut mat = open(store);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    let total = [200, 200, 200, 200, 0];
    mat.frame(tul_board(1, [100; 5], [100; 5]));
    mat.frame(tul_board(2, [100; 5], [100; 5]));
    mat.frame(tul_board(3, total, total));

    let mut first = tul_board(1, [100; 5], [90; 5]);
    first.round = 2;
    first.flags.main_timer_running = true;
    mat.frame(first);
    let mut second = tul_board(2, [100; 5], [100; 5]);
    second.round = 2;
    second.flags.main_timer_running = true;
    mat.frame(second);

    assert!(matches!(
        mat.session.operator_view().primary_action,
        champ_mat::views::PrimaryAction::ConfirmWinner {
            winner: Side::Red,
            by: WinBy::Votes,
            ..
        }
    ));
    let (_, key) = mat.session.on_board().unwrap();
    mat.cmd(confirm(Side::Red, WinBy::Votes)).unwrap();
    let bracket = bracket_of(&mat.session, 5);
    let bout = bracket.bout(key).unwrap();
    assert_eq!(bout.winner, Some(champ_core::Side::Red));
    assert_eq!(bout.attempts.len(), 3);
}

#[test]
fn equal_prompts_are_shown_once_and_dismissed_stay_away() {
    let mut mat = open(tul_store());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(tul_board(1, [100; 5], [100; 5]));
    // The result frame says 9.5 at judge 1 for both, where the cards sum to 10.0: one prompt for
    // each side, each shown once however often the frame comes.
    let result = tul_board(3, [95, 100, 100, 100, 0], [95, 100, 100, 100, 0]);
    mat.frame(result.clone());
    mat.frame(result.clone());
    let prompts = mat.session.prompts().to_vec();
    let sides: Vec<Side> = prompts
        .iter()
        .map(|p| match p.prompt {
            champ_bout::Prompt::TulTotalDiffersFromDevice {
                side,
                device: 95,
                computed: 100,
                ..
            } => side,
            ref other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(sides, [Side::Red, Side::Blue]);
    // Shown, deciding nothing: the bout stays on the board.
    assert!(mat.session.on_board().is_some());
    for prompt in &prompts {
        mat.cmd(MatCommand::DismissPrompt(prompt.id)).unwrap();
    }
    assert!(mat.session.prompts().is_empty());
    mat.frame(result);
    assert!(mat.session.prompts().is_empty());
}

// ---- review fixes ----

fn sparring_at(seconds: u16, kind: champ_bout::RoundKind, running: bool) -> BoutState {
    let mut s = board([0; 4], [0; 4], running);
    s.timer = ClockTime::from_seconds(seconds);
    s.round_kind = kind;
    s
}

#[test]
fn a_device_tie_the_rules_decide_is_that_periods_result() {
    use champ_bout::RoundKind::{Extra, Regular};
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    mat.frame(sparring_at(100, Regular, true));
    // 0:0 with a warning on red: the box shows 0-4-0 and goes to the extra round.
    let mut ends = sparring_at(0, Regular, false);
    ends.red.warnings = 1;
    ends.votes = champ_bout::Votes {
        red: 0,
        draw: 4,
        blue: 0,
    };
    mat.frame(ends);
    let mut extra = sparring_at(60, Extra, true);
    extra.red.warnings = 1;
    mat.frame(extra);
    let (_, key) = mat.session.on_board().unwrap();
    // The rules layer gave the regular rounds to blue: that is the result, and no tie. Confirmed
    // as an extra-round win, it is stored with the regular rounds' ground.
    mat.cmd(confirm(Side::Blue, WinBy::ExtraRound)).unwrap();
    let b = bracket_of(&mat.session, 2);
    let attempts = &b.bout(key).unwrap().attempts;
    assert_eq!(attempts.len(), 1);
    assert_eq!(
        attempts[0].outcome,
        AttemptOutcome::Winner {
            side: champ_core::Side::Blue,
            method: WinMethod::JudgesVotes
        }
    );
}

fn outcomes_of(mat: &Mat, key: BoutKey) -> Vec<AttemptOutcome> {
    bracket_of(&mat.session, 2)
        .bout(key)
        .unwrap()
        .attempts
        .iter()
        .map(|a| a.outcome.clone())
        .collect()
}

#[test]
fn a_first_technical_win_keeps_both_tied_periods_and_the_wait_adds_none() {
    use champ_bout::RoundKind::{Extra, FirstTechnical, Regular};
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    mat.frame(sparring_at(100, Regular, true));
    mat.frame(sparring_at(0, Regular, false));
    mat.frame(sparring_at(60, Extra, true));
    mat.frame(sparring_at(0, Extra, false));
    // The box's frames flap between the extra round and the first technical while it waits.
    for _ in 0..3 {
        mat.frame(sparring_at(0, FirstTechnical, false));
        mat.frame(sparring_at(0, Extra, false));
    }
    let mut won = sparring_at(0, FirstTechnical, false);
    won.red.points[..2].copy_from_slice(&[1, 1]);
    mat.frame(won);
    let (_, key) = mat.session.on_board().unwrap();
    mat.cmd(confirm(Side::Red, WinBy::FirstTechnical)).unwrap();
    assert_eq!(
        outcomes_of(&mat, key),
        vec![
            AttemptOutcome::Tie,
            AttemptOutcome::Tie,
            AttemptOutcome::Winner {
                side: champ_core::Side::Red,
                method: WinMethod::FirstTechnique
            }
        ]
    );
}

#[test]
fn an_extra_round_win_is_not_also_a_tie() {
    use champ_bout::RoundKind::{Extra, FirstTechnical, Regular};
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    mat.frame(sparring_at(0, Regular, false));
    mat.frame(sparring_at(60, Extra, true));
    let mut won = sparring_at(0, Extra, false);
    won.red.points[..3].copy_from_slice(&[1, 1, 1]);
    mat.frame(won.clone());
    // The box flaps into the first technical's wait after it.
    let mut wait = won.clone();
    wait.round_kind = FirstTechnical;
    mat.frame(wait);
    mat.frame(won);
    let (_, key) = mat.session.on_board().unwrap();
    mat.cmd(confirm(Side::Red, WinBy::ExtraRound)).unwrap();
    assert_eq!(
        outcomes_of(&mat, key),
        vec![
            AttemptOutcome::Tie,
            AttemptOutcome::Winner {
                side: champ_core::Side::Red,
                method: WinMethod::ExtraRound
            }
        ]
    );
}

#[test]
fn a_ground_without_votes_writes_no_ties() {
    use champ_bout::RoundKind::{Extra, Regular};
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    mat.frame(sparring_at(0, Regular, false));
    mat.frame(sparring_at(60, Extra, true));
    let (_, key) = mat.session.on_board().unwrap();
    mat.cmd(confirm(Side::Red, WinBy::Disqualification))
        .unwrap();
    let b = bracket_of(&mat.session, 2);
    assert_eq!(b.bout(key).unwrap().attempts.len(), 1);
    assert_eq!(b.bout(key).unwrap().winner, Some(champ_core::Side::Red));
}

#[test]
fn a_result_by_the_cards_waits_for_the_cleared_box() {
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(board([1, 1, 1, 0], [0, 0, 0, 1], false));
    assert!(matches!(
        mat.cmd(confirm(Side::Red, WinBy::Votes)),
        Err(MatError::BoardNotCleared)
    ));
    // A running timer at zero cards is no start of a bout either.
    mat.frame(board([0; 4], [0; 4], true));
    assert!(mat.session.hints().contains(&Hint::StaleBoard));
    assert!(matches!(
        mat.cmd(confirm(Side::Red, WinBy::FirstTechnical)),
        Err(MatError::BoardNotCleared)
    ));
    // A ground the cards do not decide is taken.
    mat.cmd(confirm(Side::Red, WinBy::NoShow)).unwrap();
}

fn outbox_ids(session: &MatSession) -> Vec<String> {
    session
        .store()
        .load_outbox()
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect()
}

#[test]
fn award_victory_before_sparring_or_tul_does_not_start_the_bout() {
    for store in [two_divisions(), tul_store()] {
        let mut mat = open(store);
        let (division, Some(key)) = mat.session.selected().unwrap() else {
            panic!("expected a ready bout");
        };
        assert!(matches!(
            mat.cmd(MatCommand::AwardVictory {
                winner: Side::Blue,
                by: WinBy::Votes,
                target: None
            }),
            Err(MatError::InvalidVictoryReason)
        ));
        mat.cmd(MatCommand::AwardVictory {
            winner: Side::Blue,
            by: WinBy::NoShow,
            target: None,
        })
        .unwrap();
        assert_eq!(mat.session.on_board(), None);
        let bracket = bracket_of(&mat.session, division.0);
        assert_eq!(
            bracket.bout(key).unwrap().winner,
            Some(champ_core::Side::Blue)
        );
        assert_eq!(session_outbox_seqs(&mat.session), vec![1]);
    }
}

#[test]
fn a_tul_bout_decided_again_after_an_undo_has_rows_of_its_own() {
    let mut mat = open(tul_store());
    for (show, decide) in [(10, 20), (30, 40)] {
        if mat.session.selected().is_some_and(|(_, key)| key.is_none()) {
            mat.cmd(MatCommand::SelectDivision {
                division: DivisionId(3),
                confirmed: false,
            })
            .unwrap();
        }
        mat.session
            .handle(MatCommand::ShowOnBoard, at(show))
            .unwrap();
        mat.session
            .handle(confirm(Side::Red, WinBy::NoShow), at(decide))
            .unwrap();
        if show == 10 {
            mat.session
                .handle(
                    MatCommand::UndoResult {
                        confirmed: true,
                        scope: None,
                        target: None,
                    },
                    at(25),
                )
                .unwrap();
        }
    }
    let ids = outbox_ids(&mat.session);
    assert_eq!(ids.len(), 3, "{ids:?}");
    assert_ne!(ids[0], ids[2]);
    let b = bracket_of(&mat.session, 3);
    assert_eq!(b.bout(FINAL).unwrap().winner, Some(champ_core::Side::Red));
}

#[test]
fn a_second_undo_of_a_decided_tul_bout_leaves_no_winner() {
    let mut mat = open(tul_store());
    for start in [10, 30] {
        if mat.session.selected().is_some_and(|(_, key)| key.is_none()) {
            mat.cmd(MatCommand::SelectDivision {
                division: DivisionId(3),
                confirmed: false,
            })
            .unwrap();
        }
        mat.session
            .handle(MatCommand::ShowOnBoard, at(start))
            .unwrap();
        mat.session
            .handle(confirm(Side::Red, WinBy::NoShow), at(start + 5))
            .unwrap();
        mat.session
            .handle(
                MatCommand::UndoResult {
                    confirmed: true,
                    scope: None,
                    target: None,
                },
                at(start + 10),
            )
            .unwrap();
    }
    let b = bracket_of(&mat.session, 3);
    let bout = b.bout(FINAL).unwrap();
    assert_eq!(bout.winner, None);
    assert!(bout.attempts.is_empty(), "{:?}", bout.attempts);
}

/// Both semifinals and the final of division 2 confirmed, red winning each; their journals.
fn semis_and_final(mat: &mut Mat) -> Vec<(BoutKey, PathBuf)> {
    let mut journals = Vec::new();
    for start in [1_000, 2_000, 3_000] {
        mat.session
            .handle(MatCommand::ShowOnBoard, at(start))
            .unwrap();
        let (_, key) = mat.session.on_board().unwrap();
        journals.push((key, mat.session.journal_path().unwrap().to_path_buf()));
        mat.fake.push(idle());
        mat.fake.push(board([1, 1, 1, 0], [0, 0, 0, 1], false));
        mat.session.pump(at(start + 1));
        mat.session
            .handle(confirm(Side::Red, WinBy::Votes), at(start + 2))
            .unwrap();
    }
    let keys: Vec<BoutKey> = journals.iter().map(|(k, _)| *k).collect();
    assert_eq!(keys, [SEMI_0, SEMI_1, FINAL]);
    journals
}

#[test]
fn a_reopen_completes_when_a_cascaded_journal_cannot_be_written() {
    let mut mat = open(two_divisions());
    let journals = semis_and_final(&mut mat);
    let final_journal = &journals[2].1;
    let set_readonly = |readonly: bool| {
        let mut permissions = std::fs::metadata(final_journal).unwrap().permissions();
        permissions.set_readonly(readonly);
        std::fs::set_permissions(final_journal, permissions).unwrap();
    };
    set_readonly(true);
    mat.session
        .handle(
            MatCommand::SelectDivision {
                division: DivisionId(2),
                confirmed: false,
            },
            at(3_500),
        )
        .unwrap();
    let reopened = mat.session.handle(
        MatCommand::ReopenBout {
            key: SEMI_0,
            confirmed: true,
        },
        at(4_000),
    );
    set_readonly(false);
    reopened.unwrap();
    assert_eq!(
        bracket_of(&mat.session, 2).bout(FINAL).unwrap().winner,
        None
    );
    assert_eq!(mat.session.selected(), Some((DivisionId(2), None)));
    assert!(matches!(
        mat.session.handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None
            },
            at(5_000)
        ),
        Err(MatError::NothingToConfirm)
    ));
    // The semifinal's own journal was written all the same.
    assert!(matches!(
        records(&journals[0].1).last(),
        Some(RecordBody::Operator(OperatorAction::ResultCancelled))
    ));
}

#[test]
fn reopening_a_semifinal_takes_back_the_final_it_carried() {
    let mut mat = open(two_divisions());
    let journals = semis_and_final(&mut mat);
    mat.session
        .handle(
            MatCommand::SelectDivision {
                division: DivisionId(2),
                confirmed: false,
            },
            at(3_500),
        )
        .unwrap();
    mat.session
        .handle(
            MatCommand::ReopenBout {
                key: SEMI_0,
                confirmed: true,
            },
            at(4_000),
        )
        .unwrap();

    let b = bracket_of(&mat.session, 2);
    assert_eq!(b.bout(FINAL).unwrap().winner, None);
    let outbox = mat.session.store().load_outbox().unwrap();
    let cancelled: Vec<String> = outbox
        .iter()
        .filter_map(|i| {
            let v: serde_json::Value = serde_json::from_str(&i.payload_json).ok()?;
            (v["kind"] == "cancelled").then_some(v["cancels"].clone())
        })
        .flat_map(|c| serde_json::from_value::<Vec<String>>(c).unwrap())
        .collect();
    for row in outbox.iter().filter(|i| i.bout != SEMI_1) {
        let kind: serde_json::Value = serde_json::from_str(&row.payload_json).unwrap();
        if kind["kind"] != "cancelled" {
            assert!(cancelled.contains(&row.id), "{} stands", row.id);
        }
    }
    assert!(outbox
        .iter()
        .filter(|i| i.bout == SEMI_1)
        .all(|i| !cancelled.contains(&i.id)));
    for (key, path) in &journals {
        let cancelled = matches!(
            records(path).last(),
            Some(RecordBody::Operator(OperatorAction::ResultCancelled))
        );
        assert_eq!(cancelled, *key != SEMI_1, "{key:?}");
    }
    // The final was the last result; it is no longer there to undo.
    assert!(matches!(
        mat.session.handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None
            },
            at(5_000)
        ),
        Err(MatError::NothingToConfirm)
    ));
}

#[test]
fn a_clock_set_back_does_not_reuse_an_outbox_id() {
    let mut mat = open(two_divisions());
    let play = |mat: &mut Mat, start: i64| {
        if mat.session.selected().is_some_and(|(_, key)| key.is_none()) {
            mat.cmd(MatCommand::SelectDivision {
                division: DivisionId(2),
                confirmed: false,
            })
            .unwrap();
        }
        mat.session
            .handle(MatCommand::ShowOnBoard, at(start))
            .unwrap();
        mat.fake.push(idle());
        mat.fake.push(board([1, 1, 1, 0], [0, 0, 0, 1], false));
        mat.session.pump(at(start + 1));
        mat.session
            .handle(confirm(Side::Red, WinBy::Votes), at(start + 2))
            .unwrap();
    };
    play(&mut mat, 5_000);
    mat.session
        .handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None,
            },
            at(5_010),
        )
        .unwrap();
    // The laptop's clock went back: the new journal starts before the first result was written.
    play(&mut mat, 1_000);
    let ids = outbox_ids(&mat.session);
    assert_eq!(ids.len(), 3, "{ids:?}");
    assert_ne!(ids[0], ids[2]);
    let outbox = mat.session.store().load_outbox().unwrap();
    assert_ne!(outbox[0].journal, outbox[2].journal);
}

#[test]
fn reopen_takes_the_result_back_with_a_cancellation_row() {
    let mut mat = red_won_on_the_board();
    let (_, key) = mat.session.on_board().unwrap();
    let path = mat.session.journal_path().unwrap().to_path_buf();
    mat.cmd(confirm(Side::Red, WinBy::Votes)).unwrap();
    let first_row = outbox_ids(&mat.session)[0].clone();
    mat.cmd(MatCommand::ReopenBout {
        key,
        confirmed: true,
    })
    .unwrap();
    let b = bracket_of(&mat.session, 2);
    let bout = b.bout(key).unwrap();
    assert_eq!(bout.winner, None);
    assert_eq!(bout.reverted.len(), 1);
    assert_eq!(mat.session.selected(), Some((DivisionId(2), None)));
    assert!(matches!(
        records(&path).last(),
        Some(RecordBody::Operator(OperatorAction::ResultCancelled))
    ));
    let outbox = mat.session.store().load_outbox().unwrap();
    assert_eq!(outbox.len(), 2);
    let cancelled: serde_json::Value = serde_json::from_str(&outbox[1].payload_json).unwrap();
    assert_eq!(cancelled["kind"], "cancelled");
    assert_eq!(cancelled["cancels"], serde_json::json!([first_row]));
}

#[test]
fn manual_entry_follows_once_in_its_result() {
    let mut store = one_round_store(Discipline::Sparring(SparringVariant::FullLight));
    store
        .save_settings(&TournamentSettings {
            fl_remark_deduction: FlRemarkDeduction::Once,
            ..TournamentSettings::default()
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let manual = champ_bout::ManualDevice::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    let mut session = MatSession::open(
        store,
        dir.path().to_path_buf(),
        DeviceSlot::Manual(manual),
        no_hardware(),
        at(0),
    )
    .unwrap();
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    session.pump(at(10));
    tk(&mut session, TkButton::Start, 1_000);
    point(&mut session, 1, Side::Red, 1_100);
    point(&mut session, 1, Side::Red, 1_200);
    for i in 0..6 {
        session
            .handle(
                MatCommand::Press(Input::Penalty {
                    side: Side::Red,
                    kind: champ_bout::PenaltyKind::Remark,
                    cancel: false,
                }),
                at(1_300 + i),
            )
            .unwrap();
    }
    session.pump(at(2_000));
    // The engine, like the box, takes each set; the result follows the tournament's `Once`.
    let last = session.journal().unwrap().last_state().unwrap().clone();
    assert_eq!(last.votes.draw, 1);
    session
        .handle(confirm(Side::Blue, WinBy::Votes), at(3_000))
        .unwrap();
    let b = bracket_of(&session, 4);
    let champ_core::AttemptScores::Sparring(scores) = &b.bout(FINAL).unwrap().attempts[0].scores
    else {
        panic!("sparring scores");
    };
    assert_eq!((scores.tally.red, scores.tally.blue), (1, 3));
}

#[test]
fn nothing_to_take_back_writes_no_cancellation_row() {
    // The final was decided by hand: no outbox row stands for it.
    let mut store = Store::open_in_memory().unwrap();
    let entrants = ids(800, 2);
    let mut b = drawn(&entrants);
    b.decide(FINAL, champ_core::Side::Red, WinMethod::ManualEntry)
        .unwrap();
    save(
        &mut store,
        &division(
            8,
            1,
            Discipline::Sparring(SparringVariant::Standard),
            &entrants,
        ),
        &b,
    );
    let mut mat = open(store);
    mat.cmd(MatCommand::SelectBout {
        division: DivisionId(8),
        key: FINAL,
        confirmed: false,
    })
    .unwrap();
    mat.cmd(MatCommand::ReopenBout {
        key: FINAL,
        confirmed: true,
    })
    .unwrap();
    let b = mat
        .session
        .store()
        .load_division(DivisionId(8))
        .unwrap()
        .1
        .unwrap();
    assert_eq!(b.bout(FINAL).unwrap().winner, None);
    assert!(mat.session.store().load_outbox().unwrap().is_empty());
}

// ---- recovery: a crash, the link and the power ----

/// A mat on a store file, so that a crash can be played: the session is dropped, and the store,
/// the journals and the box stay.
struct Crashable {
    fake: Fake,
    dir: TempDir,
}

impl Crashable {
    fn new() -> (Crashable, MatSession) {
        let crash = Crashable::with(fill_two_divisions);
        let session = crash.reopen(at(0));
        (crash, session)
    }

    fn with(fill: fn(&mut Store)) -> Crashable {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("mat.db")).unwrap();
        fill(&mut store);
        drop(store);
        Crashable {
            fake: Fake::default(),
            dir,
        }
    }

    fn store(&self) -> Store {
        Store::open(&self.dir.path().join("mat.db")).unwrap()
    }

    fn reopen(&self, now: UnixMillis) -> MatSession {
        self.reopen_with(DeviceSlot::Hardware(Box::new(self.fake.clone())), now)
    }

    fn reopen_with(&self, slot: DeviceSlot, now: UnixMillis) -> MatSession {
        MatSession::open(
            self.store(),
            self.dir.path().join("journals"),
            slot,
            this_box(&self.fake),
            now,
        )
        .unwrap()
    }

    fn commands(&self) -> Vec<DeviceCommand> {
        self.fake.commands.lock().unwrap().clone()
    }

    fn pump(&self, session: &mut MatSession, state: BoutState, ms: i64) {
        self.fake.push(state);
        session.pump(at(ms));
    }
}

/// Division 2's first semifinal on the board, red ahead 2 to 0 with the timer running.
fn crashable_mid_bout() -> (Crashable, MatSession) {
    let (crash, mut session) = Crashable::new();
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    crash.pump(&mut session, idle(), 20);
    crash.pump(&mut session, board([1, 1, 0, 0], [0; 4], true), 30);
    (crash, session)
}

fn replayed(path: &Path) -> Journal {
    Journal::replay(bout_journal::read(path).unwrap().records).unwrap()
}

#[test]
fn a_moved_tournament_resumes_its_bout_from_the_journal() {
    let (crash, session) = crashable_mid_bout();
    let on_board = session.on_board().unwrap();
    let name = session
        .journal_path()
        .unwrap()
        .file_name()
        .unwrap()
        .to_owned();
    drop(session);
    // The tournament folder goes to another laptop: everything under a new root.
    let moved = Crashable {
        fake: crash.fake.clone(),
        dir: tempfile::tempdir().unwrap(),
    };
    for entry in walk(crash.dir.path()) {
        let to = moved
            .dir
            .path()
            .join(entry.strip_prefix(crash.dir.path()).unwrap());
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(&entry, &to).unwrap();
    }
    drop(crash);

    let session = moved.reopen(at(1_000));
    assert_eq!(session.on_board(), Some(on_board));
    assert_eq!(session.banner(), Some(Banner::Resumed { damaged: None }));
    let path = session.journal_path().unwrap();
    assert!(path.starts_with(moved.dir.path()), "{}", path.display());
    assert_eq!(path.file_name().unwrap(), name);
    let last = session.journal().unwrap().last_state().unwrap().clone();
    assert_eq!(last.red.points[..2], [1, 1]);
}

/// Every file under `dir`.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[test]
fn an_old_absolute_journal_path_in_a_moved_folder_is_found_by_name() {
    let (crash, session) = crashable_mid_bout();
    let on_board = session.on_board().unwrap();
    let old_path = session.journal_path().unwrap().to_path_buf();
    drop(session);
    let moved = Crashable {
        fake: crash.fake.clone(),
        dir: tempfile::tempdir().unwrap(),
    };
    for entry in walk(crash.dir.path()) {
        let to = moved
            .dir
            .path()
            .join(entry.strip_prefix(crash.dir.path()).unwrap());
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(&entry, &to).unwrap();
    }
    drop(crash);
    assert!(!old_path.exists());
    // Saved before paths were relative: the old laptop's absolute path.
    let mut store = moved.store();
    let mut state = store.load_mat_state().unwrap().unwrap();
    state.journal_path = old_path.clone();
    store.save_mat_state(Some(&state)).unwrap();
    drop(store);

    let session = moved.reopen(at(1_000));
    assert_eq!(session.on_board(), Some(on_board));
    assert_eq!(session.banner(), Some(Banner::Resumed { damaged: None }));
    let path = session.journal_path().unwrap();
    assert!(path.starts_with(moved.dir.path()), "{}", path.display());
    assert_eq!(path.file_name(), old_path.file_name());
    let last = session.journal().unwrap().last_state().unwrap().clone();
    assert_eq!(last.red.points[..2], [1, 1]);
}

#[test]
fn restart_restores_hybrid_cards_before_accepting_panel_frames() {
    for paired_before_show in [true, false] {
        let (crash, mut session) = Crashable::new();
        let judge = JudgeId::ALL[0];
        let phone = MatCommand::SetJudgeSource {
            judge,
            source: JudgeSource::Phone,
        };
        if paired_before_show {
            session.handle(phone.clone(), at(5)).unwrap();
        }
        session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
        crash.pump(&mut session, idle(), 20);
        crash.pump(&mut session, board([1, 1, 0, 0], [0; 4], true), 30);
        if !paired_before_show {
            session.handle(phone, at(35)).unwrap();
        }
        crash
            .fake
            .push_event(DeviceEvent::Link(LinkEvent::Restarted));
        let mut ready = idle();
        ready.round = 1;
        crash.pump(&mut session, ready, 40);
        let attempt = session.operator_view().panel_resume.unwrap().attempt;
        session
            .handle(MatCommand::ResumePanel { attempt }, at(45))
            .unwrap();
        let live = board([0, 1, 0, 0], [0; 4], true);
        crash.pump(&mut session, live.clone(), 50);
        let point = || {
            MatCommand::Press(Input::Judge {
                judge,
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 3,
                },
            })
        };
        session.handle(point(), at(55)).unwrap();
        let saved = session.frame().unwrap().clone();
        let expected = if paired_before_show { 3 } else { 4 };
        assert_eq!(saved.red.points[..2], [expected, 2]);
        drop(session);

        let mut session = crash.reopen(at(100));
        assert!(session.hybrid_config().is_overridden(judge));
        session
            .handle(MatCommand::PhoneDisconnected(None), at(105))
            .unwrap();
        crash.pump(&mut session, live, 110);
        assert_eq!(session.frame(), Some(&saved));
        assert_eq!(session.journal().unwrap().last_state(), Some(&saved));
        session.handle(point(), at(120)).unwrap();
        assert_eq!(session.frame().unwrap().red.points[..2], [expected + 3, 2]);
    }
}

#[test]
fn restart_preserves_double_zero_phone_tul_card_but_not_an_empty_start_board() {
    for stage in [None, Some(0), Some(1)] {
        let crash = Crashable::with(fill_tul);
        let mut session = crash.reopen(at(0));
        let judge = JudgeId::ALL[4];
        session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
        crash.pump(&mut session, tul_board(0, [0; 5], [0; 5]), 20);
        session
            .handle(
                MatCommand::SetJudgeSource {
                    judge,
                    source: JudgeSource::Phone,
                },
                at(25),
            )
            .unwrap();
        if let Some(seconds) = stage {
            crash.pump(&mut session, tul_board(seconds, [100; 5], [100; 5]), 30);
            for (performer, time) in [(Side::Red, 40), (Side::Blue, 41)] {
                session
                    .handle(
                        MatCommand::Press(Input::Judge {
                            judge,
                            button: JudgeButton::Tul {
                                performer,
                                button: champ_bout::TulButton::B3,
                            },
                        }),
                        at(time),
                    )
                    .unwrap();
            }
        }
        let saved = session.journal().unwrap().last_state().unwrap();
        assert_eq!((saved.red.points[4], saved.blue.points[4]), (0, 0));
        drop(session);

        let mut session = crash.reopen(at(100));
        crash.pump(&mut session, tul_board(1, [100; 5], [100; 5]), 110);
        let live = session.frame().unwrap();
        let expected = if stage.is_some() { 0 } else { 100 };
        assert_eq!(
            (live.red.points[4], live.blue.points[4]),
            (expected, expected)
        );
        assert_eq!(session.journal().unwrap().last_state(), Some(live));
    }
}

#[test]
fn restart_restores_both_phone_tul_passes_and_their_total() {
    let crash = Crashable::with(fill_tul);
    let mut session = crash.reopen(at(0));
    let judge = JudgeId::ALL[4];
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    crash.pump(&mut session, tul_board(0, [100; 5], [100; 5]), 20);
    session
        .handle(
            MatCommand::SetJudgeSource {
                judge,
                source: JudgeSource::Phone,
            },
            at(25),
        )
        .unwrap();
    for pass in 1..=2 {
        let time = i64::from(pass) * 30;
        crash.pump(&mut session, tul_board(pass, [100; 5], [100; 5]), time);
        session
            .handle(
                MatCommand::Press(Input::Judge {
                    judge,
                    button: JudgeButton::Tul {
                        performer: Side::Blue,
                        button: champ_bout::TulButton::B1,
                    },
                }),
                at(time + 5),
            )
            .unwrap();
    }
    drop(session);
    let mut session = crash.reopen(at(100));
    crash.pump(&mut session, tul_board(2, [100; 5], [100; 5]), 110);
    assert_eq!(session.frame().unwrap().blue.points[4], 98);
    crash.pump(&mut session, tul_board(3, [200; 5], [200; 5]), 120);
    assert_eq!(session.frame().unwrap().blue.points[4], 196);
}

#[test]
fn tul_total_after_power_loss_in_either_pass_includes_physical_and_phone_deductions() {
    for interrupted in [1, 2] {
        let crash = Crashable::with(fill_tul);
        let mut mat = crash.reopen(at(0));
        mat.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
        crash.pump(&mut mat, tul_board(0, [100; 5], [100; 5]), 20);
        let judge = JudgeId::ALL[4];
        mat.handle(
            MatCommand::SetJudgeSource {
                judge,
                source: JudgeSource::Phone,
            },
            at(21),
        )
        .unwrap();
        for stage in 1..=2 {
            let t = i64::from(stage) * 100;
            crash.pump(&mut mat, tul_board(stage, [100; 5], [100; 5]), t);
            crash.pump(
                &mut mat,
                tul_board(stage, [96, 100, 100, 100, 100], [100; 5]),
                t + 1,
            );
            mat.handle(
                MatCommand::Press(Input::Judge {
                    judge,
                    button: JudgeButton::Tul {
                        performer: Side::Blue,
                        button: champ_bout::TulButton::B1,
                    },
                }),
                at(t + 2),
            )
            .unwrap();
            if interrupted == stage {
                crash
                    .fake
                    .push_event(DeviceEvent::Link(LinkEvent::Restarted));
                crash.pump(&mut mat, tul_board(0, [0; 5], [0; 5]), t + 5);
                if stage == 2 {
                    assert!(mat.operator_view().panel_resume.is_none());
                }
                crash.pump(&mut mat, tul_board(stage, [100; 5], [100; 5]), t + 6);
                let attempt = mat.operator_view().panel_resume.unwrap().attempt;
                mat.handle(MatCommand::ResumePanel { attempt }, at(t + 7))
                    .unwrap();
                assert_eq!(mat.frame().unwrap().red.points[0], 96);
                assert_eq!(mat.frame().unwrap().blue.points[4], 98);
                drop(mat);
                mat = crash.reopen(at(t + 10));
                crash.pump(
                    &mut mat,
                    tul_board(stage, [98, 100, 100, 100, 100], [100; 5]),
                    t + 15,
                );
                assert_eq!(mat.frame().unwrap().red.points[0], 94);
                assert_eq!(mat.frame().unwrap().blue.points[4], 98);
            }
        }
        // The panel has no memory of the deductions before the power cut.
        // The repeated result packet must not replace the corrected total.
        for t in [300, 305] {
            crash.pump(
                &mut mat,
                tul_board(3, [198, 200, 200, 200, 0], [200, 200, 200, 200, 0]),
                t,
            );
            let total = mat.frame().unwrap();
            assert_eq!(total.red.points, [190, 200, 200, 200, 200]);
            assert_eq!(total.blue.points, [200, 200, 200, 200, 196]);
            assert_eq!(
                (total.votes.red, total.votes.draw, total.votes.blue),
                (1, 3, 1)
            );
        }
    }
}

#[test]
fn restart_mid_bout_continues_the_journal() {
    let (crash, session) = crashable_mid_bout();
    let on_board = session.on_board().unwrap();
    let path = session.journal_path().unwrap().to_path_buf();
    let before = records(&path).len();
    let commands = crash.commands();
    drop(session);

    let mut session = crash.reopen(at(1_000));
    assert_eq!(session.on_board(), Some(on_board));
    assert_eq!(session.journal_path(), Some(path.as_path()));
    assert_eq!(session.banner(), Some(Banner::Resumed { damaged: None }));
    // Nothing is sent to the box.
    assert_eq!(crash.commands(), commands);
    // The next frame is the same bout's, with its diff against the last journaled one.
    crash.pump(
        &mut session,
        board([1, 1, 1, 0], [0, 0, 0, 1], false),
        1_100,
    );
    assert_eq!(records(&path).len(), before + 1);
    let journal = replayed(&path);
    assert_eq!(journal.snapshots().len(), 3);
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(1_200))
        .unwrap();
    assert_eq!(session.store().load_outbox().unwrap().len(), 1);
    assert_eq!(session.banner(), None);
}

#[test]
fn torn_tail_is_dropped_on_resume() {
    let (crash, session) = crashable_mid_bout();
    let path = session.journal_path().unwrap().to_path_buf();
    let kept = records(&path);
    drop(session);
    // Power went while a record was written: its length and a part of it.
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend_from_slice(&[40, 0, 0, 0, 1, 2, 3, 4, 0x7b, 0x22]);
    std::fs::write(&path, bytes).unwrap();
    assert!(bout_journal::read(&path).unwrap().torn_tail);

    let mut session = crash.reopen(at(1_000));
    assert_eq!(session.journal_path(), Some(path.as_path()));
    let report = bout_journal::read(&path).unwrap();
    assert!(!report.torn_tail);
    assert_eq!(records(&path), kept);
    crash.pump(&mut session, board([1, 1, 1, 0], [0; 4], true), 1_100);
    assert_eq!(replayed(&path).snapshots().len(), 3);
}

/// Where each record of a journal file starts.
fn record_starts(bytes: &[u8]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut pos = 8;
    while pos + 8 <= bytes.len() {
        starts.push(pos);
        let len = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 8 + len;
    }
    starts
}

#[test]
fn corrupt_journal_is_kept_and_bout_goes_on() {
    let (crash, mut session) = crashable_mid_bout();
    crash.pump(&mut session, board([1, 1, 1, 0], [0; 4], true), 40);
    crash.pump(&mut session, board([2, 1, 1, 0], [0; 4], true), 50);
    let on_board = session.on_board().unwrap();
    let path = session.journal_path().unwrap().to_path_buf();
    let good = records(&path)[..4].to_vec();
    drop(session);
    // A bad byte in the fifth record, with a good record after it.
    let mut bytes = std::fs::read(&path).unwrap();
    let fifth = record_starts(&bytes)[4];
    bytes[fifth + 8 + 2] ^= 0x20;
    std::fs::write(&path, &bytes).unwrap();
    assert!(bout_journal::read(&path).is_err());

    let mut session = crash.reopen(at(1_000));
    let kept = path.with_file_name(format!(
        "{}.damaged",
        path.file_name().unwrap().to_str().unwrap()
    ));
    assert_eq!(std::fs::read(&kept).unwrap(), bytes);
    assert!(!path.exists());
    assert_eq!(
        session.banner(),
        Some(Banner::Resumed {
            damaged: Some(DamagedJournal {
                kept,
                lost_from: Some(5)
            })
        })
    );
    // A new journal for the same bout, from the good records before the damage.
    assert_eq!(session.on_board(), Some(on_board));
    let fresh = session.journal_path().unwrap().to_path_buf();
    assert_ne!(fresh, path);
    assert_eq!(
        crash
            .store()
            .load_mat_state()
            .unwrap()
            .unwrap()
            .journal_path,
        fresh
            .strip_prefix(crash.dir.path().join("journals"))
            .unwrap()
    );
    assert_eq!(records(&fresh), good);
    // They hold a snapshot, so the gate is open: the next frame is journaled at once.
    crash.pump(
        &mut session,
        board([2, 1, 1, 0], [0, 0, 0, 1], false),
        1_100,
    );
    assert_eq!(replayed(&fresh).snapshots().len(), 3);
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(1_200))
        .unwrap();
    assert_eq!(session.store().load_outbox().unwrap().len(), 1);
}

#[test]
fn a_missing_journal_keeps_the_gate_shut() {
    let (crash, session) = crashable_mid_bout();
    let on_board = session.on_board();
    let path = session.journal_path().unwrap().to_path_buf();
    drop(session);
    std::fs::remove_file(&path).unwrap();

    let mut session = crash.reopen(at(1_000));
    assert_eq!(session.on_board(), on_board);
    // Said in the banner: nothing of it was read.
    assert_eq!(
        session.banner(),
        Some(Banner::Resumed {
            damaged: Some(DamagedJournal {
                kept: path.clone(),
                lost_from: Some(0)
            })
        })
    );
    // Nothing tells the box shows this bout: only an idle board opens the gate.
    assert!(session.hints().contains(&Hint::StaleBoard));
    crash.pump(&mut session, board([1, 1, 1, 0], [0; 4], true), 1_100);
    assert!(session.journal().unwrap().snapshots().is_empty());
}

#[test]
fn confirm_replayed_after_crash_changes_nothing() {
    let (crash, mut session) = crashable_mid_bout();
    let (division, key) = session.on_board().unwrap();
    let path = session.journal_path().unwrap().to_path_buf();
    crash.pump(&mut session, board([1, 1, 1, 0], [0, 0, 0, 1], false), 40);
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(50))
        .unwrap();
    drop(session);
    // The crash came after `WinnerConfirmed` and before the mat state was cleared.
    crash
        .store()
        .save_mat_state(Some(&MatState {
            division,
            bout: key,
            journal_path: path.clone(),
            on_board: true,
        }))
        .unwrap();
    let journal_before = records(&path);
    let outbox_before = crash.store().load_outbox().unwrap();

    let mut session = crash.reopen(at(1_000));
    // The result was saved: the bout is not offered again.
    assert_eq!(session.on_board(), None);
    assert_ne!(session.selected(), Some((division, Some(key))));
    assert_eq!(session.store().load_mat_state().unwrap(), None);
    assert!(matches!(
        session.handle(confirm(Side::Blue, WinBy::Votes), at(1_100)),
        Err(MatError::NothingToConfirm)
    ));
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(1_100))
        .unwrap();
    assert_eq!(session.store().load_outbox().unwrap(), outbox_before);
    assert_eq!(records(&path), journal_before);
    let b = bracket_of(&session, division.0);
    assert_eq!(b.bout(key).unwrap().attempts.len(), 1);
    assert_eq!(b.bout(key).unwrap().winner, Some(champ_core::Side::Red));
}

#[test]
fn undo_after_a_restart_takes_back_the_last_result() {
    let (crash, mut session) = crashable_mid_bout();
    let (division, key) = session.on_board().unwrap();
    let path = session.journal_path().unwrap().to_path_buf();
    crash.pump(&mut session, board([1, 1, 1, 0], [0, 0, 0, 1], false), 40);
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(50))
        .unwrap();
    drop(session);

    // The last result is found again in the outbox and its journal.
    let mut session = crash.reopen(at(1_000));
    session
        .handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None,
            },
            at(1_100),
        )
        .unwrap();
    let b = bracket_of(&session, division.0);
    assert_eq!(b.bout(key).unwrap().winner, None);
    assert!(b.bout(key).unwrap().attempts.is_empty());
    let outbox = session.store().load_outbox().unwrap();
    assert_eq!(outbox.len(), 2);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&outbox[1].payload_json).unwrap()["cancels"],
        serde_json::json!([outbox[0].id])
    );
    assert!(matches!(
        records(&path).last(),
        Some(RecordBody::Operator(OperatorAction::ResultCancelled))
    ));
    assert_eq!(session.selected(), Some((division, None)));
    drop(session);

    // A cancelled result is not found again, and its rows stay as stored.
    let mut session = crash.reopen(at(2_000));
    assert!(matches!(
        session.handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None
            },
            at(2_100)
        ),
        Err(MatError::NothingToConfirm)
    ));
    assert_eq!(session.store().load_outbox().unwrap(), outbox);
}

#[test]
fn a_received_result_needs_local_evidence_to_be_the_last_undo_after_restart() {
    let (crash, mut session) = crashable_mid_bout();
    let (division, key) = session.on_board().unwrap();
    let journal = session.journal_path().unwrap().to_path_buf();
    crash.pump(&mut session, board([1, 1, 1, 0], [0, 0, 0, 1], false), 40);
    let confirmation = confirm(Side::Red, WinBy::Votes);
    session.handle(confirmation.clone(), at(50)).unwrap();
    drop(session);

    let mut store = crash.store();
    let (category, bracket, scored) = store.load_division(division).unwrap();
    let history = store.load_outbox().unwrap();
    store
        .receive_assignments(
            2,
            &[],
            &[(category, bracket.clone(), scored, (1, "corrected".into()))],
            &[],
            &[],
            (&[], &[], &[]),
            &[(division, history.clone())],
        )
        .unwrap();
    assert!(store.is_foreign_result_receipt(&history[0].id).unwrap());

    // This copy can still prove a local confirmation while it has its journal.
    let mut session = crash.reopen(at(1_000));
    session.handle(confirmation, at(1_100)).unwrap();
    drop(session);
    std::fs::remove_file(&journal).unwrap();

    let mut session = crash.reopen(at(2_000));
    assert!(matches!(
        session.handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None
            },
            at(2_100)
        ),
        Err(MatError::NothingToConfirm)
    ));
    assert_eq!(session.store().load_outbox().unwrap(), history);
    let saved = bracket_of(&session, division.0);
    assert_eq!(saved.bout(key).unwrap().winner, Some(champ_core::Side::Red));
    assert_eq!(Some(saved), bracket);
}

#[test]
fn a_refresh_invalidates_the_previous_confirmation_even_for_the_same_winning_side() {
    let (crash, mut session) = crashable_mid_bout();
    let (division, key) = session.on_board().unwrap();
    crash.pump(&mut session, board([1, 1, 1, 0], [0, 0, 0, 1], false), 40);
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(50))
        .unwrap();

    let mut store = crash.store();
    let (category, bracket, scored) = store.load_division(division).unwrap();
    let mut corrected = bracket.unwrap();
    corrected
        .reopen_bout(key, champ_core::RevertCause::Correction)
        .unwrap();
    corrected
        .decide(key, champ_core::Side::Red, WinMethod::ProtestDecision)
        .unwrap();
    let mut history = store.load_outbox().unwrap();
    let original = history[0].clone();
    history.push(champ_store::OutboxItem {
        id: "protest-1-cancelled".into(),
        journal: String::new(),
        payload_json: serde_json::json!({"kind":"cancelled","cancels":[original.id]}).to_string(),
        ..original.clone()
    });
    history.push(champ_store::OutboxItem {
        id: "protest-1-decided".into(),
        attempt_seq: original.attempt_seq + 1,
        journal: String::new(),
        payload_json: serde_json::json!({"kind":"decided","side":"Red","method":"ProtestDecision"})
            .to_string(),
        ..original
    });
    store
        .receive_assignments(
            2,
            &[],
            &[(
                category,
                Some(corrected.clone()),
                scored,
                (1, "corrected".into()),
            )],
            &[],
            &[],
            (&[], &[], &[]),
            &[(division, history.clone())],
        )
        .unwrap();

    session.handle(MatCommand::Refresh, at(100)).unwrap();
    assert!(matches!(
        session.handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None
            },
            at(110)
        ),
        Err(MatError::NothingToConfirm)
    ));
    assert_eq!(session.store().load_outbox().unwrap(), history);
    assert_eq!(bracket_of(&session, division.0), corrected);
}

#[test]
fn link_lost_keeps_the_bout() {
    let mut mat = red_won_on_the_board();
    let on_board = mat.session.on_board();
    mat.fake.push_event(DeviceEvent::Link(LinkEvent::Lost));
    mat.session.pump(at(30));
    assert_eq!(mat.session.banner(), Some(Banner::LinkLost));
    assert_eq!(mat.session.on_board(), on_board);
    let journal = mat.session.journal().unwrap();
    assert!(matches!(
        journal.records().last().map(|r| &r.body),
        Some(RecordBody::Link(LinkEvent::Lost))
    ));
    let snapshots_before = journal.snapshots().len();

    let info = mat.fake.info();
    mat.fake
        .push_event(DeviceEvent::Link(LinkEvent::Connected(info)));
    mat.session.pump(at(40));
    assert_eq!(mat.session.banner(), None);
    mat.frame(board([2, 1, 1, 0], [0, 0, 0, 1], false));
    assert_eq!(snapshots(&mat.session).len(), snapshots_before + 1);
}

/// Division 2's first semifinal stopped at 1:40 with red ahead, then the box's power went.
fn box_restarted() -> (Mat, BoutState) {
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    let mut mid = board([2, 1, 0, 0], [0, 1, 0, 0], false);
    mid.timer = ClockTime::from_seconds(100);
    mat.frame(mid.clone());
    mat.fake.push_event(DeviceEvent::Link(LinkEvent::Restarted));
    mat.fake.push(idle());
    mat.session.pump(at(30));
    (mat, mid)
}

#[test]
fn restarted_panel_keeps_judges_and_counts_new_presses_only_once() {
    let (mut mat, mid) = box_restarted();
    let attempt = mat.session.operator_view().panel_resume.unwrap().attempt;
    mat.cmd(MatCommand::ResumePanel { attempt }).unwrap();
    assert!(matches!(
        mat.cmd(MatCommand::ResumePanel { attempt }),
        Err(MatError::PanelResumeUnavailable)
    ));
    assert_eq!(mat.session.device().kind(), DeviceKind::Hardware);
    assert!(mat.session.operator_view().panel_carry_active);
    assert_eq!(mat.session.frame().unwrap().red, mid.red);
    assert_eq!(mat.session.frame().unwrap().blue, mid.blue);
    let mut new = board([0, 2, 1, 0], [1, 0, 0, 0], true);
    new.red.remarks = 3;
    mat.frame(new.clone());
    mat.frame(new);
    let merged = mat.session.frame().unwrap();
    assert_eq!(merged.red.points, [2, 3, 1, 0, 0]);
    assert_eq!(merged.blue.points, [1, 1, 0, 0, 0]);
    assert_eq!(merged.red.remarks, 3);
    assert_eq!(merged.votes, champ_bout::votes(merged));
    // Cancel a post-recovery press without subtracting from the old score.
    mat.frame(board([0, 1, 1, 0], [0; 4], true));
    assert_eq!(mat.session.frame().unwrap().red.points, [2, 2, 1, 0, 0]);
    mat.frame(board([0, 1, 1, 0], [0; 4], false));
    mat.cmd(confirm(Side::Red, WinBy::Votes)).unwrap();
    assert_eq!(mat.session.store().load_outbox().unwrap().len(), 1);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    assert_eq!(mat.session.frame().unwrap().red.points, [0; 5]);
    assert!(!mat.session.operator_view().panel_carry_active);
}

#[test]
fn resuming_second_round_keeps_round_number_and_ignores_wrong_mode_for_scoring() {
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    let mut second = board([2, 0, 1, 0], [1, 0, 0, 0], true);
    second.round = 2;
    mat.frame(second.clone());
    mat.fake.push_event(DeviceEvent::Link(LinkEvent::Restarted));
    let mut setup = idle();
    setup.round = 1;
    mat.frame(setup);
    let attempt = mat.session.operator_view().panel_resume.unwrap().attempt;
    mat.cmd(MatCommand::ResumePanel { attempt }).unwrap();
    assert_eq!(mat.session.frame().unwrap().round, 2);
    mat.frame(board([0, 0, 0, 1], [0; 4], true));
    assert_eq!(mat.session.frame().unwrap().round, 2);
    let before = snapshots(&mat.session).len();
    mat.frame(tul_board(1, [96; 5], [100; 5]));
    assert_eq!(mat.session.frame().unwrap().mode, champ_bout::Mode::Tul);
    assert_eq!(snapshots(&mat.session).len(), before);
    mat.frame(board([0, 0, 0, 2], [0; 4], true));
    assert_eq!(mat.session.frame().unwrap().red.points, [2, 0, 1, 2, 0]);
    assert_eq!(mat.session.frame().unwrap().round, 2);
}

#[test]
fn captured_tul_after_resume_does_not_reduce_the_next_performance() {
    let mut store = Store::open_in_memory().unwrap();
    let entrants = ids(500, 2);
    let mut d = division(5, 1, Discipline::Tul, &entrants);
    d.tuls_per_meeting = TulsPerMeeting::Two;
    save(&mut store, &d, &drawn(&entrants));
    let mut mat = open(store);
    mat.session = mat.session.with_explicit_hardware_tul();
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(tul_board(0, [0; 5], [0; 5]));
    mat.frame(tul_board(1, [96; 5], [98; 5]));
    mat.fake.push_event(DeviceEvent::Link(LinkEvent::Restarted));
    mat.frame(tul_board(0, [0; 5], [0; 5]));
    let attempt = mat.session.operator_view().panel_resume.unwrap().attempt;
    mat.cmd(MatCommand::ResumePanel { attempt }).unwrap();
    mat.frame(tul_board(1, [98; 5], [100; 5]));
    mat.cmd(MatCommand::CaptureTul).unwrap();
    mat.frame(tul_board(1, [98; 5], [100; 5]));
    assert!(matches!(
        mat.cmd(MatCommand::CaptureTul),
        Err(MatError::TulCaptureUnavailable)
    ));
    mat.frame(tul_board(0, [0; 5], [0; 5]));
    assert!(!mat.session.operator_view().panel_carry_active);
    mat.frame(tul_board(1, [100; 5], [92; 5]));
    mat.cmd(MatCommand::CaptureTul).unwrap();
    let cards: Vec<_> = mat.session.journal().unwrap().captured_tuls().collect();
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].red, [94; 5]);
    assert_eq!(cards[1].red, [100; 5]);
    assert_eq!(cards[1].blue, [92; 5]);
}

#[test]
fn panel_restart_rejects_stale_unconfirmed_and_nonempty_frames() {
    let (mut mat, mid) = box_restarted();
    assert!(matches!(
        mat.cmd(MatCommand::SwitchDevice(champ_mat::DeviceChoice::Manual)),
        Err(MatError::BoutRunning)
    ));
    // Reselecting the current semifinal is a no-op. Changing to the already
    // completed division must not silently discard the interrupted bout.
    mat.cmd(MatCommand::SelectDivision {
        division: DivisionId(2),
        confirmed: false,
    })
    .unwrap();
    assert!(matches!(
        mat.cmd(MatCommand::SelectDivision {
            division: DivisionId(1),
            confirmed: false
        }),
        Err(MatError::NeedsConfirmation)
    ));
    let attempt = mat.session.operator_view().panel_resume.unwrap().attempt;
    mat.frame(board([1; 4], [0; 4], true));
    assert!(mat.session.operator_view().panel_resume.is_none());
    assert!(matches!(
        mat.cmd(confirm(Side::Red, WinBy::Votes)),
        Err(MatError::PanelResumeUnavailable)
    ));
    mat.frame(idle());
    assert!(matches!(
        mat.cmd(MatCommand::ResumePanel { attempt }),
        Err(MatError::PanelResumeUnavailable)
    ));
    assert_eq!(
        mat.session.banner(),
        Some(Banner::DeviceRestarted { last: mid })
    );
    assert!(mat.session.store().load_outbox().unwrap().is_empty());
}

#[test]
fn carry_survives_app_restart_and_second_panel_power_cycle() {
    let (crash, mut mat) = crashable_mid_bout();
    crash
        .fake
        .push_event(DeviceEvent::Link(LinkEvent::Restarted));
    crash.pump(&mut mat, idle(), 40);
    let attempt = mat.operator_view().panel_resume.unwrap().attempt;
    mat.handle(MatCommand::ResumePanel { attempt }, at(42))
        .unwrap();
    let new = board([2, 0, 1, 0], [0; 4], true);
    crash.pump(&mut mat, new.clone(), 55);
    drop(mat);
    let mut mat = crash.reopen(at(100));
    assert!(mat.operator_view().panel_carry_active);
    crash.pump(&mut mat, new, 110);
    assert_eq!(mat.frame().unwrap().red.points, [3, 1, 1, 0, 0]);
    crash
        .fake
        .push_event(DeviceEvent::Link(LinkEvent::Restarted));
    crash.pump(&mut mat, idle(), 120);
    let attempt = mat.operator_view().panel_resume.unwrap().attempt;
    mat.handle(MatCommand::ResumePanel { attempt }, at(130))
        .unwrap();
    crash.pump(&mut mat, board([1, 0, 0, 0], [0; 4], true), 140);
    assert_eq!(mat.frame().unwrap().red.points, [4, 1, 1, 0, 0]);
}

#[test]
fn a_second_reset_without_a_restart_frame_preserves_the_new_score() {
    for restart_app in [false, true] {
        let (crash, mut mat) = crashable_mid_bout();
        crash
            .fake
            .push_event(DeviceEvent::Link(LinkEvent::Restarted));
        crash.pump(&mut mat, idle(), 40);
        let attempt = mat.operator_view().panel_resume.unwrap().attempt;
        mat.handle(MatCommand::ResumePanel { attempt }, at(42))
            .unwrap();
        crash.pump(&mut mat, board([2, 0, 1, 0], [0; 4], true), 55);
        if restart_app {
            drop(mat);
            mat = crash.reopen(at(100));
        } else {
            crash.fake.push_event(DeviceEvent::Link(LinkEvent::Lost));
            crash
                .fake
                .push_event(DeviceEvent::Link(LinkEvent::Connected(crash.fake.info())));
        }
        crash.pump(&mut mat, idle(), 110);
        assert!(matches!(mat.banner(), Some(Banner::DeviceRestarted { .. })));
        let attempt = mat.operator_view().panel_resume.unwrap().attempt;
        mat.handle(MatCommand::ResumePanel { attempt }, at(120))
            .unwrap();
        assert_eq!(mat.frame().unwrap().red.points, [3, 1, 1, 0, 0]);
    }
}

#[test]
fn resume_after_tul_panel_restart_rebases_deductions_instead_of_resetting_to_ten() {
    let mut mat = open(tul_store());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(tul_board(0, [100; 5], [100; 5]));
    mat.frame(tul_board(
        1,
        [40, 98, 100, 100, 100],
        [100, 98, 100, 100, 100],
    ));
    mat.fake.push_event(DeviceEvent::Link(LinkEvent::Restarted));
    mat.frame(idle());
    assert!(mat.session.operator_view().panel_resume.is_none());
    mat.frame(tul_board(0, [100; 5], [100; 5]));
    let attempt = mat.session.operator_view().panel_resume.unwrap().attempt;
    mat.cmd(MatCommand::ResumePanel { attempt }).unwrap();
    for _ in 0..2 {
        mat.frame(tul_board(
            1,
            [98, 100, 100, 100, 100],
            [100, 100, 100, 100, 98],
        ));
        let frame = mat.session.frame().unwrap();
        assert_eq!(frame.red.points, [38, 98, 100, 100, 100]);
        assert_eq!(frame.blue.points, [100, 98, 100, 100, 98]);
        assert_eq!(
            (frame.votes.red, frame.votes.draw, frame.votes.blue),
            (1, 3, 1)
        );
    }
    mat.frame(tul_board(2, [100; 5], [100; 5]));
    assert_eq!(mat.session.frame().unwrap().red.points, [100; 5]);
    assert!(!mat.session.operator_view().panel_carry_active);
}

#[test]
fn restarted_offers_takeover_and_scores_return() {
    let (mut mat, mid) = box_restarted();
    assert_eq!(
        mat.session.banner(),
        Some(Banner::DeviceRestarted { last: mid.clone() })
    );
    // The power-on board is journaled as it came.
    assert_eq!(mat.session.journal().unwrap().last_state(), Some(&idle()));

    mat.cmd(MatCommand::TakeOverManually).unwrap();
    assert_eq!(mat.session.device().kind(), DeviceKind::Manual);
    mat.session.pump(at(40));
    assert_eq!(mat.session.banner(), None);
    let last = mat.session.journal().unwrap().last_state().unwrap().clone();
    assert_eq!(last.red.points, mid.red.points);
    assert_eq!(last.blue.points, mid.blue.points);
    assert!(!last.flags.main_timer_running);
}

#[test]
fn a_box_that_restores_is_sent_the_last_board() {
    let fake = Fake {
        restores: true,
        ..Fake::default()
    };
    let mut mat = open_with(two_divisions(), fake);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    let mid = board([2, 1, 0, 0], [0, 1, 0, 0], false);
    mat.frame(mid.clone());
    mat.fake.push_event(DeviceEvent::Link(LinkEvent::Restarted));
    mat.session.pump(at(30));
    assert_eq!(mat.session.banner(), None);
    assert!(mat
        .fake
        .commands
        .lock()
        .unwrap()
        .contains(&DeviceCommand::RestoreState(mid)));
}

#[test]
fn time_is_asked_only_in_countdown_modes() {
    let (mut mat, mid) = box_restarted();
    mat.cmd(MatCommand::TakeOverManually).unwrap();
    mat.session.pump(at(40));
    assert!(mat
        .session
        .hints()
        .contains(&Hint::SetTheTime { from: mid.timer }));
    let set = ClockTime::from_seconds(70);
    mat.session
        .handle(MatCommand::SetTime(set), at(50))
        .unwrap();
    mat.session.pump(at(50));
    assert_eq!(
        mat.session.journal().unwrap().last_state().unwrap().timer,
        set
    );
    assert!(!mat
        .session
        .hints()
        .iter()
        .any(|h| matches!(h, Hint::SetTheTime { .. })));

    // A tul is not asked.
    let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(champ_bout::Mode::Tul);
    let (mut session, _dir) = open_emulator(tul_store(), setup);
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    session.pump(at(10));
    tk(&mut session, TkButton::Start, 1_000);
    session
        .handle(MatCommand::TakeOverManually, at(1_500))
        .unwrap();
    session.pump(at(1_500));
    assert_eq!(session.device().kind(), DeviceKind::Manual);
    assert!(!session
        .hints()
        .iter()
        .any(|h| matches!(h, Hint::SetTheTime { .. })));
}

/// The journal folder of division 2 cannot be made: a file stands in its place.
fn disk_refuses(mat: &Mat) {
    std::fs::write(mat.journal_dir(), b"not a folder").unwrap();
}

#[test]
fn journal_failure_keeps_the_board_and_blocks_the_result() {
    let mut mat = open(two_divisions());
    disk_refuses(&mat);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    assert!(mat.session.on_board().is_some());
    assert!(!mat.session.journal_writing());
    assert_eq!(mat.session.banner(), Some(Banner::JournalFailed));
    mat.frame(idle());
    let won = board([1, 1, 1, 0], [0, 0, 0, 1], false);
    mat.frame(won.clone());
    // The screens still get the frames.
    assert_eq!(mat.session.frame(), Some(&won));
    assert!(matches!(
        mat.cmd(confirm(Side::Red, WinBy::Votes)),
        Err(MatError::JournalNotWriting)
    ));
    assert!(mat.session.on_board().is_some());
    assert!(mat.session.store().load_outbox().unwrap().is_empty());
}

#[test]
fn journal_recovers_when_the_disk_returns() {
    let mut mat = open(two_divisions());
    disk_refuses(&mat);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    mat.frame(board([1, 1, 1, 0], [0, 0, 0, 1], false));
    std::fs::remove_file(mat.journal_dir()).unwrap();
    // Not before a second has gone.
    mat.session.pump(at(500));
    assert!(!mat.session.journal_writing());
    mat.session.pump(at(1_010));
    assert!(mat.session.journal_writing());
    assert_eq!(mat.session.banner(), None);
    // The file holds the whole bout, from its setup.
    let path = mat.session.journal_path().unwrap().to_path_buf();
    let journal = replayed(&path);
    assert_eq!(journal.records(), mat.session.journal().unwrap().records());
    assert_eq!(journal.snapshots().len(), 2);
    mat.session
        .handle(confirm(Side::Red, WinBy::Votes), at(1_100))
        .unwrap();
    assert_eq!(mat.session.store().load_outbox().unwrap().len(), 1);
}

#[test]
fn a_crash_before_the_confirmation_reached_the_journal_completes_it() {
    let (crash, mut session) = crashable_mid_bout();
    let (division, key) = session.on_board().unwrap();
    let path = session.journal_path().unwrap().to_path_buf();
    crash.pump(&mut session, board([1, 1, 1, 0], [0, 0, 0, 1], false), 40);
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(50))
        .unwrap();
    drop(session);
    // The crash came after the result was saved and before `WinnerConfirmed` was written.
    let mut kept = bout_journal::read(&path).unwrap().records;
    kept.pop();
    std::fs::remove_file(&path).unwrap();
    let mut writer = bout_journal::JournalWriter::create(&path).unwrap();
    for record in &kept {
        writer.append(record).unwrap();
    }
    drop(writer);
    crash
        .store()
        .save_mat_state(Some(&MatState {
            division,
            bout: key,
            journal_path: path.clone(),
            on_board: true,
        }))
        .unwrap();
    let outbox_before = crash.store().load_outbox().unwrap();

    let mut session = crash.reopen(at(1_000));
    assert_eq!(session.on_board(), None);
    // The journal gets its confirmation from the saved row.
    assert!(matches!(
        records(&path).last(),
        Some(RecordBody::Operator(OperatorAction::WinnerConfirmed {
            winner: Side::Red,
            by: WinBy::Votes
        }))
    ));
    assert_eq!(records(&path).len(), kept.len() + 1);
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(1_100))
        .unwrap();
    assert_eq!(session.store().load_outbox().unwrap(), outbox_before);
}

#[test]
fn resume_on_the_emulator_keeps_the_scores() {
    let (crash, session) = crashable_mid_bout();
    let before = session.journal().unwrap().snapshots().len();
    drop(session);
    let mut emulator = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    emulator.power_on(champ_bout::Ticks(0));

    let mut session = crash.reopen_with(DeviceSlot::Emulator(emulator), at(1_000));
    session.pump(at(1_100));
    let journal = session.journal().unwrap();
    // No blank board comes between: whatever came after the resume still holds the cards.
    for state in &journal.snapshots()[before..] {
        assert_eq!(&state.red.points[..2], &[1, 1]);
    }
    assert_eq!(&journal.last_state().unwrap().red.points[..2], &[1, 1]);
    assert_eq!(session.device().kind(), DeviceKind::Emulator);
}

#[test]
fn resume_on_manual_entry_takes_over_and_asks_the_time() {
    let (crash, session) = crashable_mid_bout();
    let before = session.journal().unwrap().snapshots().len();
    let last = session.journal().unwrap().last_state().unwrap().clone();
    drop(session);
    let manual = champ_bout::ManualDevice::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();

    let mut session = crash.reopen_with(DeviceSlot::Manual(manual), at(1_000));
    session.pump(at(1_100));
    let journal = session.journal().unwrap();
    for state in &journal.snapshots()[before..] {
        assert_eq!(&state.red.points[..2], &[1, 1]);
    }
    assert_eq!(&journal.last_state().unwrap().red.points[..2], &[1, 1]);
    assert!(session
        .hints()
        .contains(&Hint::SetTheTime { from: last.timer }));
}

#[test]
fn a_second_restart_before_the_take_over_keeps_the_first_board() {
    let (mut mat, mid) = box_restarted();
    // The power flickers again: another power-on board.
    mat.fake.push_event(DeviceEvent::Link(LinkEvent::Restarted));
    mat.fake.push(idle());
    mat.session.pump(at(35));
    assert_eq!(
        mat.session.banner(),
        Some(Banner::DeviceRestarted { last: mid.clone() })
    );
    mat.cmd(MatCommand::TakeOverManually).unwrap();
    mat.session.pump(at(40));
    let last = mat.session.journal().unwrap().last_state().unwrap().clone();
    assert_eq!(last.red.points, mid.red.points);
    assert!(mat
        .session
        .hints()
        .contains(&Hint::SetTheTime { from: mid.timer }));
}

#[test]
fn a_press_on_the_reset_box_keeps_the_offer() {
    let (mut mat, mid) = box_restarted();
    mat.frame(board([1, 0, 0, 0], [0; 4], true));
    assert_eq!(
        mat.session.banner(),
        Some(Banner::DeviceRestarted { last: mid })
    );
    mat.cmd(MatCommand::TakeOverManually).unwrap();
    assert_eq!(mat.session.banner(), None);
}

#[test]
fn a_power_cut_not_taken_over_is_offered_again_after_a_restart() {
    let (crash, mut session) = crashable_mid_bout();
    let mid = session.journal().unwrap().last_state().unwrap().clone();
    crash
        .fake
        .push_event(DeviceEvent::Link(LinkEvent::Restarted));
    crash.pump(&mut session, idle(), 40);
    assert_eq!(
        session.banner(),
        Some(Banner::DeviceRestarted { last: mid.clone() })
    );
    drop(session);

    let session = crash.reopen(at(1_000));
    assert_eq!(
        session.banner(),
        Some(Banner::DeviceRestarted { last: mid })
    );
}

#[test]
fn a_team_match_is_asked_the_time_too() {
    let mut mat = open(team_store());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(ready_team());
    let mut mid = fight(1, [1, 1, 0, 0], [0, 0, 0, 0]);
    mid.timer = ClockTime::from_seconds(50);
    mat.frame(mid.clone());
    mat.fake.push_event(DeviceEvent::Link(LinkEvent::Restarted));
    mat.fake.push(ready_team());
    mat.session.pump(at(30));
    mat.cmd(MatCommand::TakeOverManually).unwrap();
    assert!(mat
        .session
        .hints()
        .contains(&Hint::SetTheTime { from: mid.timer }));
}

fn fill_tul(store: &mut Store) {
    let entrants = ids(300, 2);
    save(
        store,
        &division(3, 1, Discipline::Tul, &entrants),
        &drawn(&entrants),
    );
}

#[test]
fn a_drawn_tul_keeps_its_seed_after_a_restart() {
    let crash = Crashable::with(fill_tul);
    let tul_emulator = || {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(champ_bout::Mode::Tul);
        let mut emulator = Emulator::new(setup).unwrap();
        emulator.power_on(champ_bout::Ticks(0));
        DeviceSlot::Emulator(emulator)
    };
    let drawn_tul = champ_core::TulSelection::Drawn { seed: 7 };
    let mut session = crash.reopen_with(tul_emulator(), at(0));
    session
        .handle(
            MatCommand::ChooseTul {
                pass_no: 1,
                tul: champ_core::TulName("Са Джу Джириги".into()),
                selection: drawn_tul,
            },
            at(5),
        )
        .unwrap();
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    session.pump(at(10));
    drop(session);

    let mut session = crash.reopen_with(tul_emulator(), at(1_000));
    tk(&mut session, TkButton::Start, 2_000);
    for judge in 1..=3 {
        session
            .handle(
                MatCommand::Press(Input::Judge {
                    judge: JudgeId::new(judge).unwrap(),
                    button: JudgeButton::Tul {
                        performer: Side::Blue,
                        button: champ_bout::TulButton::B1,
                    },
                }),
                at(2_500),
            )
            .unwrap();
    }
    tk(&mut session, TkButton::Stop, 3_000);
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(4_000))
        .unwrap();
    let outbox = session.store().load_outbox().unwrap();
    let pass: serde_json::Value = serde_json::from_str(&outbox[0].payload_json).unwrap();
    assert_eq!(
        pass["pass"]["selection"],
        serde_json::to_value(drawn_tul).unwrap()
    );
}

#[test]
fn a_file_found_otherwise_is_kept_and_shown() {
    let mut mat = open(two_divisions());
    disk_refuses(&mat);
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    let path = mat.session.journal_path().unwrap().to_path_buf();
    // The disk comes back with another file under the journal's name.
    std::fs::remove_file(mat.journal_dir()).unwrap();
    std::fs::create_dir_all(mat.journal_dir()).unwrap();
    let mut other = Journal::new();
    other.record_setup(at(1), BoutSetup::sparring(ROUND_PRESETS[1]));
    let mut writer = bout_journal::JournalWriter::create(&path).unwrap();
    writer.append(&other.records()[0]).unwrap();
    drop(writer);
    let before = std::fs::read(&path).unwrap();

    mat.session.pump(at(1_010));
    assert!(mat.session.journal_writing());
    let kept = path.with_file_name(format!(
        "{}.damaged",
        path.file_name().unwrap().to_str().unwrap()
    ));
    assert_eq!(std::fs::read(&kept).unwrap(), before);
    assert_eq!(
        mat.session.banner(),
        Some(Banner::JournalDamaged(DamagedJournal {
            kept,
            lost_from: None
        }))
    );
    assert_eq!(
        replayed(&path).records(),
        mat.session.journal().unwrap().records()
    );
}

/// `crashable_mid_bout`, then the box's power went and nobody took over before the crash.
fn crashable_after_a_cut() -> (Crashable, BoutState) {
    let (crash, mut session) = crashable_mid_bout();
    let mid = session.journal().unwrap().last_state().unwrap().clone();
    crash
        .fake
        .push_event(DeviceEvent::Link(LinkEvent::Restarted));
    crash.pump(&mut session, idle(), 40);
    drop(session);
    (crash, mid)
}

#[test]
fn manual_entry_resumed_after_a_cut_goes_on_from_the_board_before_it() {
    let (crash, mid) = crashable_after_a_cut();
    let manual = champ_bout::ManualDevice::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    let mut session = crash.reopen_with(DeviceSlot::Manual(manual), at(1_000));
    session.pump(at(1_100));
    let last = session.journal().unwrap().last_state().unwrap().clone();
    assert_eq!(last.red.points, mid.red.points);
    assert!(session
        .hints()
        .contains(&Hint::SetTheTime { from: mid.timer }));
    // Taken over: no offer stands.
    assert_eq!(session.banner(), Some(Banner::Resumed { damaged: None }));
}

#[test]
fn the_emulator_resumed_after_a_cut_goes_on_from_the_board_before_it() {
    let (crash, mid) = crashable_after_a_cut();
    let mut emulator = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    emulator.power_on(champ_bout::Ticks(0));
    let mut session = crash.reopen_with(DeviceSlot::Emulator(emulator), at(1_000));
    session.pump(at(1_100));
    let last = session.journal().unwrap().last_state().unwrap().clone();
    assert_eq!(last.red.points, mid.red.points);
    // Restored, as a box that takes a restore is: no offer.
    assert_eq!(session.banner(), Some(Banner::Resumed { damaged: None }));
}

#[test]
fn a_damaged_journal_ending_in_a_cancellation_is_not_put_back() {
    let (crash, mut session) = crashable_mid_bout();
    let (division, key) = session.on_board().unwrap();
    let path = session.journal_path().unwrap().to_path_buf();
    session
        .handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None,
            },
            at(40),
        )
        .unwrap();
    drop(session);
    // The crash came before the mat state was cleared, and the journal was damaged after the
    // cancellation: two more records, the first of them bad.
    let mut journal = replayed(&path);
    let extra = [
        journal.record_link(at(50), LinkEvent::Lost).clone(),
        journal.record_link(at(60), LinkEvent::Lost).clone(),
    ];
    let mut writer = bout_journal::JournalWriter::open_append(&path).unwrap();
    for record in &extra {
        writer.append(record).unwrap();
    }
    drop(writer);
    let mut bytes = std::fs::read(&path).unwrap();
    let starts = record_starts(&bytes);
    let bad = starts[starts.len() - 2];
    bytes[bad + 8 + 2] ^= 0x20;
    std::fs::write(&path, &bytes).unwrap();
    crash
        .store()
        .save_mat_state(Some(&MatState {
            division,
            bout: key,
            journal_path: path,
            on_board: true,
        }))
        .unwrap();

    let session = crash.reopen(at(1_000));
    assert_eq!(session.on_board(), None);
    assert_eq!(session.selected(), Some((division, Some(key))));
    assert_eq!(session.store().load_mat_state().unwrap(), None);
}

/// The journal file without its last record, as a crash before that record leaves it.
fn drop_last_record(path: &Path) {
    let mut kept = bout_journal::read(path).unwrap().records;
    kept.pop();
    std::fs::remove_file(path).unwrap();
    let mut writer = bout_journal::JournalWriter::create(path).unwrap();
    for record in &kept {
        writer.append(record).unwrap();
    }
}

fn ends_confirmed(path: &Path) -> bool {
    matches!(
        records(path).last(),
        Some(RecordBody::Operator(OperatorAction::WinnerConfirmed { .. }))
    )
}

/// Two semifinals confirmed; the paths of their journals.
fn two_results() -> (Crashable, [PathBuf; 2]) {
    let (crash, mut session) = Crashable::new();
    let mut paths = Vec::new();
    for start in [10, 1_000] {
        session.handle(MatCommand::ShowOnBoard, at(start)).unwrap();
        crash.pump(&mut session, idle(), start + 10);
        crash.pump(
            &mut session,
            board([1, 1, 1, 0], [0, 0, 0, 1], false),
            start + 20,
        );
        paths.push(session.journal_path().unwrap().to_path_buf());
        session
            .handle(confirm(Side::Red, WinBy::Votes), at(start + 30))
            .unwrap();
    }
    drop(session);
    (crash, [paths[0].clone(), paths[1].clone()])
}

#[test]
fn every_standing_result_gets_its_confirmation_after_a_crash() {
    let (crash, [older, newer]) = two_results();
    // The older journal was left behind and never caught up before the crash.
    drop_last_record(&older);
    assert!(!ends_confirmed(&older));
    let _session = crash.reopen(at(5_000));
    assert!(ends_confirmed(&older));
    assert!(ends_confirmed(&newer));
}

#[test]
fn a_journal_that_cannot_be_completed_stays_behind_and_the_mat_opens() {
    let (crash, [older, _]) = two_results();
    drop_last_record(&older);
    let set_readonly = |readonly: bool| {
        let mut permissions = std::fs::metadata(&older).unwrap().permissions();
        permissions.set_readonly(readonly);
        std::fs::set_permissions(&older, permissions).unwrap();
    };
    set_readonly(true);

    let mut session = crash.reopen(at(5_000));
    assert_eq!(session.banner(), Some(Banner::JournalFailed));
    assert!(!ends_confirmed(&older));
    set_readonly(false);
    session.pump(at(6_100));
    assert_eq!(session.banner(), None);
    assert!(ends_confirmed(&older));
}

#[test]
fn a_cancellation_saved_before_its_journal_reaches_the_journal_on_open() {
    let (crash, mut session) = Crashable::new();
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    crash.pump(&mut session, idle(), 20);
    crash.pump(&mut session, board([1, 1, 1, 0], [0, 0, 0, 1], false), 30);
    let path = session.journal_path().unwrap().to_path_buf();
    session
        .handle(confirm(Side::Red, WinBy::Votes), at(40))
        .unwrap();
    session
        .handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None,
            },
            at(50),
        )
        .unwrap();
    drop(session);
    // The crash came after the cancellation row was saved, before the journal had its record.
    drop_last_record(&path);
    assert!(ends_confirmed(&path));
    let _session = crash.reopen(at(5_000));
    assert!(matches!(
        records(&path).last(),
        Some(RecordBody::Operator(OperatorAction::ResultCancelled))
    ));
}

#[test]
fn hybrid_rachok_and_phone_judge_merges_scores_and_survives_hot_takeover() {
    let (crash, mut session) = Crashable::new();
    session.handle(MatCommand::ShowOnBoard, at(10)).unwrap();
    crash.pump(&mut session, idle(), 20);

    let j3 = JudgeId::new(3).unwrap();
    let j1 = JudgeId::new(1).unwrap();
    session
        .handle(
            MatCommand::SetJudgeSource {
                judge: j3,
                source: JudgeSource::Phone,
            },
            at(25),
        )
        .unwrap();

    // Rachok reports J1=4:1 (Red), J2=1:3 (Blue), J3=0:0 (broken handset), J4=0:2 (Blue).
    crash.pump(&mut session, board([4, 1, 0, 0], [1, 3, 0, 2], true), 30);

    // Non-overridden hardware judge still rejects software presses.
    assert!(session
        .handle(
            MatCommand::Press(Input::Judge {
                judge: j1,
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 1,
                },
            }),
            at(35),
        )
        .is_err());

    // Overridden Judge 3 scores +3 for Red from phone -> board updates live to 2:0:2!
    session
        .handle(
            MatCommand::Press(Input::Judge {
                judge: j3,
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 3,
                },
            }),
            at(40),
        )
        .unwrap();

    match session.board_view() {
        BoardView::Sparring {
            red, blue, votes, ..
        } => {
            assert_eq!(red.cells[0], Some(4)); // from Rachok
            assert_eq!(red.cells[2], Some(3)); // from Phone Judge 3!
            assert_eq!(blue.cells[1], Some(3)); // from Rachok
            assert_eq!(votes.unwrap().red, 2);
            assert_eq!(votes.unwrap().blue, 2);
        }
        other => panic!("expected sparring board, got {other:?}"),
    }

    // Rachok loses power mid-bout -> operator performs hot takeover to Manual.
    crash
        .fake
        .push_event(DeviceEvent::Link(LinkEvent::Restarted));
    session.pump(at(50));
    session
        .handle(MatCommand::TakeOverManually, at(60))
        .unwrap();

    // Combined scores from BOTH Rachok and Phone survived hot takeover!
    match session.board_view() {
        BoardView::Sparring { red, blue, .. } => {
            assert_eq!(red.cells[0], Some(4));
            assert_eq!(red.cells[2], Some(3));
            assert_eq!(blue.cells[1], Some(3));
            assert_eq!(blue.cells[3], Some(2));
        }
        other => panic!("expected sparring board after takeover, got {other:?}"),
    }
}

#[test]
fn mat01_and_mat02_paused_zero_bout_cannot_be_dropped_or_cancel_previous_result() {
    let mut mat = open(two_divisions());
    // Confirm SF1 (division 2, round 1, pair 0) for Red.
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    mat.frame(board([2, 2, 2, 2], [0; 4], false));
    let sf1 = mat.session.operator_view().bout.unwrap();
    mat.cmd(MatCommand::ConfirmResult {
        winner: Side::Red,
        by: WinBy::Votes,
        target: Some(champ_mat::BoutTarget {
            revision: mat.session.result_revision(),
            division: sf1.division,
            key: sf1.key,
        }),
    })
    .unwrap();
    let outbox_after_sf1 = mat.session.store().load_outbox().unwrap().len();
    assert_eq!(outbox_after_sf1, 1);

    // Put SF2 on board, start the timer, then pause at 0:0.
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    let sf2 = mat.session.operator_view().bout.unwrap();
    mat.frame(idle());
    let mut running = board([0; 4], [0; 4], true);
    running.timer = ClockTime::from_seconds(115);
    mat.frame(running);
    let mut paused_zero = board([0; 4], [0; 4], false);
    paused_zero.timer = ClockTime::from_seconds(100);
    mat.frame(paused_zero);

    // MAT-02: switching away without confirmation must be refused.
    assert!(matches!(
        mat.cmd(MatCommand::SelectBout {
            division: sf1.division,
            key: sf1.key,
            confirmed: false,
        }),
        Err(MatError::NeedsConfirmation)
    ));

    // MAT-01: stale ConfirmResult / AwardVictory targeting SF1 while SF2 is on board must fail.
    assert!(matches!(
        mat.cmd(MatCommand::ConfirmResult {
            winner: Side::Blue,
            by: WinBy::Votes,
            target: Some(champ_mat::BoutTarget {
                revision: mat.session.result_revision(),
                division: sf1.division,
                key: sf1.key,
            }),
        }),
        Err(MatError::StaleTarget)
    ));
    assert!(matches!(
        mat.cmd(MatCommand::AwardVictory {
            winner: Side::Blue,
            by: WinBy::NoShow,
            target: Some(champ_mat::BoutTarget {
                revision: mat.session.result_revision(),
                division: sf1.division,
                key: sf1.key,
            }),
        }),
        Err(MatError::StaleTarget)
    ));

    // MAT-01: UndoResult scoped to Board cancels SF2 only; SF1 winner and outbox stay intact.
    mat.cmd(MatCommand::UndoResult {
        confirmed: true,
        scope: Some(champ_mat::UndoScope::Board),
        target: Some(champ_mat::BoutTarget {
            revision: mat.session.result_revision(),
            division: sf2.division,
            key: sf2.key,
        }),
    })
    .unwrap();
    assert_eq!(
        mat.session.store().load_outbox().unwrap().len(),
        outbox_after_sf1
    );
    let (_, bracket, _) = mat.session.store().load_division(sf1.division).unwrap();
    assert_eq!(
        bracket.unwrap().bout(sf1.key).unwrap().winner,
        Some(champ_core::Side::Red)
    );
    // Board scope undo when no bout is on board returns StaleTarget instead of cancelling SF1.
    assert!(matches!(
        mat.cmd(MatCommand::UndoResult {
            confirmed: true,
            scope: Some(champ_mat::UndoScope::Board),
            target: Some(champ_mat::BoutTarget {
                revision: mat.session.result_revision(),
                division: sf2.division,
                key: sf2.key,
            }),
        }),
        Err(MatError::StaleTarget)
    ));
}

#[test]
fn mat03_pause_after_resuming_round_two_keeps_round_two() {
    let (mut mat, _mid) = box_restarted();
    let attempt = mat.session.operator_view().panel_resume.unwrap().attempt;
    mat.cmd(MatCommand::ResumePanel { attempt }).unwrap();
    let mut r2 = board([0; 4], [0; 4], true);
    r2.round = 2;
    r2.timer = ClockTime::from_seconds(110);
    mat.frame(r2);
    assert_eq!(mat.session.frame().unwrap().round, 2);
    let mut r2_paused = board([0; 4], [0; 4], false);
    r2_paused.round = 2;
    r2_paused.timer = ClockTime::from_seconds(100);
    mat.frame(r2_paused);
    assert_eq!(mat.session.frame().unwrap().round, 2);
}

#[test]
fn mat04_selecting_unready_final_keeps_active_bout_on_board() {
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    let sf1 = mat.session.operator_view().bout.unwrap();
    assert!(sf1.on_board);
    // Final of 4-person bracket (round 1, pair 0) is not ready yet.
    let res = mat.cmd(MatCommand::SelectBout {
        division: sf1.division,
        key: FINAL,
        confirmed: true,
    });
    assert!(
        matches!(
            res,
            Err(MatError::Bracket(champ_core::BracketError::NoSuchBout(_)))
                | Err(MatError::Setup(champ_mat::SetupMapError::BoutNotReady))
        ),
        "got {res:?}"
    );
    let still = mat.session.operator_view().bout.unwrap();
    assert!(still.on_board);
    assert_eq!(still.key, sf1.key);
}

#[test]
fn mat06_stale_scored_strike_revision_is_rejected_but_new_edit_succeeds() {
    let mut store = Store::open_in_memory().unwrap();
    let entrants = ids(700, 2);
    let d = division(7, 1, Discipline::PowerMeter, &entrants);
    let list = champ_core::ScoredList::new(
        champ_core::ScoredFormat {
            strikes: 2,
            strike_names: Vec::new(),
        },
        champ_core::TiedThird::ShareTwoBronzes,
        &entrants,
        1,
    );
    store.save_division(&d, None, Some(&list)).unwrap();
    let mut mat = open(store);
    // Rev 0 -> 134
    mat.cmd(MatCommand::SetStrike {
        division: d.id,
        entrant: entrants[0],
        round_no: 1,
        strike_no: 1,
        result: champ_core::StrikeResult::Points(134),
        expected_revision: Some(0),
    })
    .unwrap();
    // Rev 1 -> 196
    mat.cmd(MatCommand::SetStrike {
        division: d.id,
        entrant: entrants[0],
        round_no: 1,
        strike_no: 1,
        result: champ_core::StrikeResult::Points(196),
        expected_revision: Some(1),
    })
    .unwrap();
    // Stale replay of 134 with old revision 0 must be rejected!
    assert!(matches!(
        mat.cmd(MatCommand::SetStrike {
            division: d.id,
            entrant: entrants[0],
            round_no: 1,
            strike_no: 1,
            result: champ_core::StrikeResult::Points(134),
            expected_revision: Some(0),
        }),
        Err(MatError::StaleTarget)
    ));
    let (_, _, saved) = mat.session.store().load_division(d.id).unwrap();
    assert_eq!(
        saved
            .unwrap()
            .rows
            .iter()
            .find(|r| r.entrant == entrants[0])
            .unwrap()
            .strikes
            .get(&1),
        Some(&champ_core::StrikeResult::Points(196))
    );
    // Deliberate new edit back to 134 with current revision 2 succeeds.
    mat.cmd(MatCommand::SetStrike {
        division: d.id,
        entrant: entrants[0],
        round_no: 1,
        strike_no: 1,
        result: champ_core::StrikeResult::Points(134),
        expected_revision: Some(2),
    })
    .unwrap();
    let (_, _, saved) = mat.session.store().load_division(d.id).unwrap();
    assert_eq!(
        saved
            .unwrap()
            .rows
            .iter()
            .find(|r| r.entrant == entrants[0])
            .unwrap()
            .strikes
            .get(&1),
        Some(&champ_core::StrikeResult::Points(134))
    );
}

#[test]
fn same_pair_restarted_rejects_old_board_undo() {
    let mut mat = open(two_divisions());
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    let (division, key) = mat.session.on_board().unwrap();
    let undo = MatCommand::UndoResult {
        confirmed: true,
        scope: Some(champ_mat::UndoScope::Board),
        target: Some(champ_mat::BoutTarget {
            revision: mat.session.operator_view().result_revision,
            division,
            key,
        }),
    };
    mat.cmd(undo.clone()).unwrap();
    mat.cmd(MatCommand::ShowOnBoard).unwrap();
    mat.frame(idle());
    mat.frame(board([2; 4], [0; 4], true));
    assert!(matches!(mat.cmd(undo), Err(MatError::StaleTarget)));
    assert_eq!(mat.session.on_board(), Some((division, key)));
}

#[test]
fn delayed_last_result_undo_cannot_cancel_next_winner() {
    let mut mat = open(two_divisions());
    let award = MatCommand::AwardVictory {
        winner: Side::Red,
        by: WinBy::NoShow,
        target: None,
    };
    mat.cmd(award.clone()).unwrap();
    let undo = MatCommand::UndoResult {
        confirmed: true,
        scope: Some(champ_mat::UndoScope::LastConfirmed),
        target: Some(mat.session.operator_view().last_result_target.unwrap()),
    };
    mat.cmd(award).unwrap();
    assert!(matches!(mat.cmd(undo), Err(MatError::StaleTarget)));
    assert_eq!(mat.session.store().load_outbox().unwrap().len(), 2);
    mat.cmd(MatCommand::UndoResult {
        confirmed: true,
        scope: Some(champ_mat::UndoScope::LastConfirmed),
        target: mat.session.operator_view().last_result_target,
    })
    .unwrap();
    assert_eq!(mat.session.store().load_outbox().unwrap().len(), 3);
}
