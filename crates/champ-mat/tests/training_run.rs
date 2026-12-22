//! The whole training tournament played on the emulator through `MatCommand` only, with ticks the
//! test sets: every bout of every division, the scored events by their strikes. The same run with
//! the session killed and opened again on the way ends with the same results.

use std::path::{Path, PathBuf};

use champ_bout::{
    BoutState, Emulator, Input, Journal, JudgeButton, JudgeId, PenaltyKind, Side, TkButton,
    TulButton, UnixMillis, WinBy, ROUND_PRESETS,
};
use champ_core::{
    places, BoutKey, Discipline, DivisionEntryId, DivisionId, DivisionState, Mode, Participant,
    StrikeResult,
};
use champ_mat::views::PrimaryAction;
use champ_mat::{
    create_training_tournament, DeviceSlot, HardwareDevice, HardwareFactory, Lang, MatCommand,
    MatError, MatSession,
};
use champ_store::Store;
use tempfile::TempDir;

const T0: i64 = 1_762_300_000_000;
const SEED: u64 = 2026;
const SECOND: i64 = 1_000;

fn no_box() -> HardwareFactory {
    Box::new(|_: Option<&Journal>| -> Box<dyn HardwareDevice> {
        unreachable!("the training run has no box")
    })
}

/// One mat on the training tournament, its clock in the test's hands.
struct Run {
    dir: TempDir,
    session: Option<MatSession>,
    now: i64,
    /// The next bout by votes is killed in the middle of its first round.
    kill_mid_round: bool,
    /// Kills in the middle of a round that took place.
    killed_mid_round: usize,
}

impl Run {
    fn new() -> Run {
        let dir = tempfile::tempdir().unwrap();
        drop(create_training_tournament(&dir.path().join("training.db"), Lang::Ru, SEED).unwrap());
        let mut run = Run {
            dir,
            session: None,
            now: 0,
            kill_mid_round: false,
            killed_mid_round: 0,
        };
        run.open();
        run
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("training.db")
    }

    fn open(&mut self) {
        let mut emulator =
            Emulator::new(champ_bout::BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        emulator.power_on(champ_bout::Ticks(0));
        self.session = Some(
            MatSession::open(
                Store::open(&self.db()).unwrap(),
                self.dir.path().join("journals"),
                DeviceSlot::Emulator(emulator),
                no_box(),
                UnixMillis(T0 + self.now),
            )
            .unwrap(),
        );
    }

    /// The program killed and started again.
    fn kill(&mut self) {
        drop(self.session.take());
        self.open();
    }

    fn s(&mut self) -> &mut MatSession {
        self.session.as_mut().unwrap()
    }

    fn try_cmd(&mut self, cmd: MatCommand) -> Result<(), MatError> {
        self.now += 10;
        let now = UnixMillis(T0 + self.now);
        let done = self.s().handle(cmd, now);
        self.s().pump(now);
        done
    }

    fn cmd(&mut self, cmd: MatCommand) {
        let what = format!("{cmd:?}");
        self.try_cmd(cmd).unwrap_or_else(|e| panic!("{what}: {e}"));
    }

    fn tk(&mut self, button: TkButton) {
        self.cmd(MatCommand::Press(Input::Timekeeper(button)));
    }

    fn judge(&mut self, judge: u8, button: JudgeButton) {
        self.cmd(MatCommand::Press(Input::Judge {
            judge: JudgeId::new(judge).unwrap(),
            button,
        }));
    }

    fn point(&mut self, judge: u8, side: Side) {
        self.judge(judge, JudgeButton::Point { side, value: 1 });
    }

    fn deduct(&mut self, judge: u8, performer: Side) {
        self.judge(
            judge,
            JudgeButton::Tul {
                performer,
                button: TulButton::B1,
            },
        );
    }

    /// The clock runs on, pumped every second as the worker would.
    fn wait(&mut self, ms: i64) {
        let until = self.now + ms;
        while self.now < until {
            self.now = (self.now + SECOND).min(until);
            let now = UnixMillis(T0 + self.now);
            self.s().pump(now);
        }
    }

    fn selected(&mut self) -> Option<(DivisionId, BoutKey)> {
        match self.s().selected() {
            Some((division, Some(key))) => Some((division, key)),
            _ => None,
        }
    }

    /// The winner the screen offers, confirmed.
    fn confirm_offered(&mut self) -> (Side, WinBy) {
        let view = self.s().operator_view();
        let PrimaryAction::ConfirmWinner { winner, by, .. } = view.primary_action else {
            panic!(
                "no winner offered: {:?}\nboard: {:?}\nframe: {:?}",
                view.primary_action,
                self.s().board_view(),
                self.s().frame()
            );
        };
        self.cmd(MatCommand::ConfirmResult {
            winner,
            by,
            target: None,
        });
        (winner, by)
    }

    fn frame(&mut self) -> BoutState {
        self.s().frame().cloned().unwrap()
    }

    /// The member names of the team at `side` of the bout on the board.
    fn member(&mut self, division: DivisionId, key: BoutKey, side: Side, at: usize) -> String {
        let store = self.s().store();
        let (d, b, _) = store.load_division(division).unwrap();
        let (red, blue) = b.unwrap().bout_entrants(key).unwrap();
        let entrant = if side == Side::Red { red } else { blue }.unwrap();
        let Participant::Team(team) = d
            .entrants
            .iter()
            .find(|e| e.id == entrant)
            .unwrap()
            .participant
        else {
            panic!("a team");
        };
        let teams = store.load_teams().unwrap();
        let member = teams.iter().find(|t| t.id == team).unwrap().members[at].entry_id;
        store
            .load_entries()
            .unwrap()
            .into_iter()
            .find(|e| e.id == member)
            .unwrap()
            .full_name
    }
}

// ---- one bout of each kind ----

/// Two rounds of 2:00 with a break of 1:00 (`ROUND_PRESETS[0]`), the side's points by judges 1 to
/// 3 in the first round.
fn sparring_by_votes(run: &mut Run, side: Side) {
    run.tk(TkButton::Start);
    for judge in 1..=3 {
        run.point(judge, side);
    }
    if std::mem::take(&mut run.kill_mid_round) {
        run.wait(30 * SECOND);
        let before = run.frame();
        run.kill();
        run.killed_mid_round += 1;
        assert!(
            matches!(run.s().banner(), Some(champ_mat::Banner::Resumed { .. })),
            "the bout is back on the board"
        );
        assert_eq!(run.frame().votes, before.votes);
        if !run.frame().flags.main_timer_running {
            run.tk(TkButton::Start);
        }
        run.wait(91 * SECOND);
    } else {
        run.wait(121 * SECOND);
    }
    run.wait(61 * SECOND);
    run.tk(TkButton::Start);
    run.wait(121 * SECOND);
    assert_eq!(run.confirm_offered(), (side, WinBy::Votes));
}

/// Nothing on the cards in the regular rounds: the extra round, won by `side`.
fn sparring_tie_to_the_extra_round(run: &mut Run, side: Side) {
    run.tk(TkButton::Start);
    run.wait(121 * SECOND);
    run.wait(61 * SECOND);
    run.tk(TkButton::Start);
    run.wait(121 * SECOND);
    let tied = run.s().journal().unwrap().derived().unwrap().verdict;
    assert_eq!(tied, champ_bout::Verdict::ExtraRoundDue);
    run.tk(TkButton::Start);
    for judge in 1..=3 {
        run.point(judge, side);
    }
    run.wait(61 * SECOND);
    assert_eq!(run.confirm_offered(), (side, WinBy::ExtraRound));
}

/// Three warnings to the loser in the first round.
fn sparring_three_warnings(run: &mut Run, loser: Side) {
    run.tk(TkButton::Start);
    run.wait(10 * SECOND);
    for _ in 0..3 {
        run.cmd(MatCommand::Press(Input::Penalty {
            side: loser,
            kind: PenaltyKind::Warning,
            cancel: false,
        }));
    }
    let frame = run.frame();
    if frame.flags.main_timer_running {
        run.tk(TkButton::Stop);
    }
    assert_eq!(run.confirm_offered(), (loser.other(), WinBy::Warnings));
}

/// Each tul of the meeting, the loser losing a tenth at judges 1 and 2 in each.
fn tul(run: &mut Run, tuls: u8, winner: Side) {
    run.tk(TkButton::Start);
    for stage in 1..=tuls {
        if stage > 1 {
            run.tk(TkButton::Start);
        }
        for judge in 1..=2 {
            run.deduct(judge, winner.other());
        }
    }
    run.tk(TkButton::Stop);
    assert_eq!(run.confirm_offered(), (winner, WinBy::Votes));
}

/// One team's stopwatch: started, run for `seconds`, stopped.
fn traditional_run(run: &mut Run, seconds: i64) {
    run.tk(TkButton::Start);
    run.wait(seconds * SECOND);
    run.tk(TkButton::Start);
}

/// The loser's run under a minute, the winner's valid: the winner takes it on time.
fn traditional_out_of_time(run: &mut Run, winner: Side) {
    let (red, blue) = match winner {
        Side::Red => (65, 59),
        Side::Blue => (59, 65),
    };
    traditional_run(run, red);
    traditional_run(run, blue);
    let (side, _) = run.confirm_offered();
    assert_eq!(side, winner);
}

/// The match with the cards of each fight, five fights of 1:00 with breaks; a level match goes to
/// the extra bout, won by `extra` and fought by the teams' first members.
fn team_match(
    run: &mut Run,
    division: DivisionId,
    key: BoutKey,
    fights: [(u8, u8); 5],
    extra: Option<Side>,
) -> (Side, WinBy) {
    for (red, blue) in fights {
        run.tk(TkButton::Start);
        for judge in 1..=red {
            run.point(judge, Side::Red);
        }
        for judge in (5 - blue)..=4 {
            if blue > 0 {
                run.point(judge, Side::Blue);
            }
        }
        run.wait(61 * SECOND);
        run.wait(61 * SECOND);
    }
    if let Some(side) = extra {
        let tally = run.frame().team;
        assert!(
            tally.is_some_and(|t| t.red == t.blue),
            "a level match: {tally:?}"
        );
        assert_extra_bout_fighters(run);
        // The coaches choose, the second press starts the extra bout.
        run.tk(TkButton::Start);
        run.tk(TkButton::Start);
        for judge in 1..=3 {
            run.point(judge, side);
        }
        run.wait(121 * SECOND);
        let red = run.member(division, key, Side::Red, 0);
        let blue = run.member(division, key, Side::Blue, 0);
        run.cmd(MatCommand::ExtraBoutFighters { red, blue });
    }
    run.confirm_offered()
}

fn assert_extra_bout_fighters(run: &mut Run) {
    let operator = serde_json::to_value(run.s().operator_view()).unwrap();
    let team = &operator["teamMatch"];
    assert_eq!(team["extraDue"], true);
    assert!(!team["redFighters"].as_array().unwrap().is_empty());
    assert!(!team["blueFighters"].as_array().unwrap().is_empty());
}

#[test]
fn extra_bout_asks_for_fighters() {
    let mut run = Run::new();
    let divisions = run.s().store().list_divisions().unwrap();
    let division = divisions
        .into_iter()
        .find(|&id| {
            let (discipline, mode) = discipline_of(&mut run, id);
            mode == Mode::Team && matches!(discipline, Discipline::Sparring(_))
        })
        .unwrap();
    run.cmd(MatCommand::SelectDivision {
        division,
        confirmed: false,
    });
    let (_, key) = run.selected().unwrap();
    run.cmd(MatCommand::ShowOnBoard);
    team_match(&mut run, division, key, [(0, 0); 5], Some(Side::Red));
}

// ---- the tournament ----

fn discipline_of(run: &mut Run, division: DivisionId) -> (Discipline, Mode) {
    let (d, _, _) = run.s().store().load_division(division).unwrap();
    (d.discipline, d.mode)
}

/// Plays every bout the mat selects, in its order; kills the session after the bouts listed in
/// `kill_after` (counted from 1), and in the middle of the round of bout `kill_in` (from 0, a
/// personal sparring decided by votes).
fn play_brackets(run: &mut Run, kill_after: &[usize], kill_in: Option<usize>) {
    let mut seen = 0;
    while let Some((division, key)) = run.selected() {
        let (discipline, mode) = discipline_of(run, division);
        let side = if seen % 2 == 0 { Side::Red } else { Side::Blue };
        let team_sparring = mode == Mode::Team && matches!(discipline, Discipline::Sparring(_));
        // The first team match: the red team one member short, a level match, an extra bout.
        let first_team_match = team_sparring && run.confirmed_in(division) == 0;
        if first_team_match {
            run.cmd(MatCommand::StartTeamMatch {
                coin_winner: Some(Side::Red),
                first_out: Some(Side::Blue),
                red_absent: 1,
                blue_absent: 0,
                absent_penalty: 5,
            });
        }
        run.cmd(MatCommand::ShowOnBoard);
        let in_division = run.confirmed_in(division);
        run.kill_mid_round = kill_in == Some(seen);
        match (discipline, mode) {
            (Discipline::Sparring(_), Mode::Individual) => match (division.0, in_division) {
                (1, 0) => sparring_tie_to_the_extra_round(run, side),
                (1, 1) => sparring_three_warnings(run, side.other()),
                _ => sparring_by_votes(run, side),
            },
            (Discipline::Sparring(_), _) => {
                let (fights, extra) = if first_team_match {
                    // Blue starts at 5 for the member red lacks; 4 + 1 votes bring red level.
                    ([(4, 0), (1, 0), (0, 0), (0, 0), (0, 0)], Some(Side::Blue))
                } else if side == Side::Red {
                    ([(3, 0), (0, 0), (0, 2), (2, 0), (0, 0)], None)
                } else {
                    ([(0, 3), (0, 0), (2, 0), (0, 2), (0, 0)], None)
                };
                team_match(run, division, key, fights, extra);
                if first_team_match {
                    // One member short, yet all five fights are recorded, the fifth included.
                    let (_, b, _) = run.s().store().load_division(division).unwrap();
                    let team = b.unwrap().bout(key).unwrap().team.clone().unwrap();
                    assert_eq!(team.bouts.len(), 5, "an incomplete team fights five bouts");
                }
            }
            (Discipline::Tul, Mode::Individual) => tul(run, 2, side),
            (Discipline::Tul, _) => tul(run, 1, side),
            (Discipline::Traditional, _) => traditional_out_of_time(run, side),
            other => panic!("no bout for {other:?}"),
        }
        seen += 1;
        if kill_after.contains(&seen) {
            run.kill();
        }
    }
}

impl Run {
    fn confirmed_in(&mut self, division: DivisionId) -> usize {
        let (_, b, _) = self.s().store().load_division(division).unwrap();
        b.map_or(0, |b| {
            b.bouts.values().filter(|x| x.winner.is_some()).count()
        })
    }
}

/// Every strike of every entrant of the scored events, by `SetStrike`.
fn play_scored(run: &mut Run) {
    let divisions = run.s().store().list_divisions().unwrap();
    for division in divisions {
        let (d, _, list) = run.s().store().load_division(division).unwrap();
        let Some(list) = list else {
            continue;
        };
        let strikes = d.scored_format.as_ref().unwrap().strikes;
        let order: Vec<DivisionEntryId> = list.placings().iter().map(|p| p.id).collect();
        for (at, entrant) in order.into_iter().enumerate() {
            for strike_no in 1..=strikes {
                let points = 100 + u32::try_from(at).unwrap() * 7 + u32::from(strike_no);
                run.cmd(MatCommand::SetStrike {
                    division,
                    entrant,
                    round_no: 1,
                    strike_no,
                    result: StrikeResult::Points(points),
                    expected_revision: None,
                });
            }
        }
    }
}

/// What the tournament came to: every division's bracket or list, and the outbox without its
/// times.
fn results(path: &Path) -> (Vec<String>, Vec<(String, u8, String)>) {
    let store = Store::open(path).unwrap();
    let divisions = store
        .list_divisions()
        .unwrap()
        .into_iter()
        .map(|id| {
            let (_, b, s) = store.load_division(id).unwrap();
            format!("{b:?}{s:?}")
        })
        .collect();
    let outbox = store
        .load_outbox()
        .unwrap()
        .into_iter()
        .map(|row| (row.id, row.attempt_seq, row.payload_json))
        .collect();
    (divisions, outbox)
}

fn whole_run(kill_after: &[usize], kill_in: Option<usize>) -> Run {
    let mut run = Run::new();
    play_brackets(&mut run, kill_after, kill_in);
    play_scored(&mut run);
    run
}

#[test]
fn whole_tournament_on_the_emulator() {
    let run = whole_run(&[], None);
    let store = Store::open(&run.db()).unwrap();
    let mut attempts = 0;
    for id in store.list_divisions().unwrap() {
        let (d, b, s) = store.load_division(id).unwrap();
        if let Some(b) = b {
            assert_eq!(b.state(), DivisionState::Finished, "division {}", id.0);
            assert!(!places(&b).is_empty(), "division {} has places", id.0);
            for bout in b.bouts.values() {
                // A team match's own attempt is the bracket's sum of its fights, which are the
                // rows.
                attempts += match &bout.team {
                    Some(team) => team.bouts.len() + team.extra.len(),
                    None => bout.attempts.len(),
                };
            }
        }
        if let Some(s) = s {
            let placings = s.placings();
            assert_eq!(placings.len(), d.entrants.len());
            assert!(
                placings.iter().all(|p| p.place.is_some()),
                "division {}",
                id.0
            );
        }
    }
    let kinds: Vec<String> = store
        .load_outbox()
        .unwrap()
        .into_iter()
        .map(|row| {
            let payload: serde_json::Value = serde_json::from_str(&row.payload_json).unwrap();
            payload["kind"].as_str().unwrap_or_default().to_string()
        })
        .collect();
    let results = kinds
        .iter()
        .filter(|k| !["cancelled", "strike", "reround"].contains(&k.as_str()))
        .count();
    assert_eq!(results, attempts, "one outbox row per recorded attempt");
    assert!(
        kinds.iter().any(|k| k == "strike"),
        "the scored events' strikes have rows too"
    );

    // Killed after the third bout and the tenth, and in the middle of the sixth (bout 5 from 0).
    let killed = whole_run(&[3, 10], Some(5));
    assert_eq!(
        killed.killed_mid_round, 1,
        "the kill in the middle of a round took place"
    );
    assert_eq!(results_of(&killed), results_of(&run));
}

fn results_of(run: &Run) -> (Vec<String>, Vec<(String, u8, String)>) {
    results(&run.db())
}

/// Two valid runs, the cards deciding: a normal traditional bout is decided by votes.
#[test]
fn traditional_of_two_valid_runs_is_confirmed_on_the_emulator() {
    let mut run = Run::new();
    while let Some((division, _)) = run.selected() {
        if discipline_of(&mut run, division).0 == Discipline::Traditional {
            break;
        }
        run.cmd(MatCommand::SelectDivision {
            division: DivisionId(division.0 + 1),
            confirmed: false,
        });
    }
    run.cmd(MatCommand::ShowOnBoard);
    // Red's run loses a point on one card, so the second run is visibly Blue's.
    run.tk(TkButton::Start);
    run.deduct(4, Side::Red);
    run.wait(64 * SECOND);
    run.tk(TkButton::Start);
    run.tk(TkButton::Start);
    run.wait(30 * SECOND);
    for judge in 1..=3 {
        run.deduct(judge, Side::Blue);
    }
    run.wait(36 * SECOND);
    run.tk(TkButton::Start);
    assert_eq!(run.confirm_offered(), (Side::Red, WinBy::Votes));
}
