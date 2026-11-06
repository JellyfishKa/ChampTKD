//! Team sparring and the rules layer as the hardware capture of 2026-11-06 recorded them (`06-team`).
//! Values are invented; the shapes follow the recording.

use champ_bout::guesses::*;
use champ_bout::*;

fn time(minutes: u8, seconds: u8) -> ClockTime {
    ClockTime { minutes, seconds }
}

fn v(red: u8, draw: u8, blue: u8) -> Votes {
    Votes { red, draw, blue }
}

fn tally(red: u8, blue: u8, draws: u8) -> TeamTally {
    TeamTally { red, blue, draws }
}

fn setup() -> BoutSetup {
    BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring)
}

fn team() -> Engine {
    Engine::new(setup()).unwrap()
}

fn missing_red_member() -> Engine {
    let mut s = setup();
    s.team.red_missing = 1;
    Engine::new(s).unwrap()
}

fn tk(e: &mut Engine, b: TkButton) -> Vec<Output> {
    e.apply(Input::Timekeeper(b))
}

fn pt(e: &mut Engine, judge: u8, side: Side) -> Vec<Output> {
    e.apply(Input::Judge {
        judge: JudgeId::new(judge).unwrap(),
        button: JudgeButton::Point { side, value: 1 },
    })
}

fn warn(e: &mut Engine, side: Side) -> Vec<Output> {
    e.apply(Input::Penalty {
        side,
        kind: PenaltyKind::Warning,
        cancel: false,
    })
}

fn dq(e: &mut Engine, side: Side) -> Vec<Output> {
    e.apply(Input::Operator(OperatorInput::DisqualifyFighter { side }))
}

fn run_for(e: &mut Engine, seconds: u64) -> Vec<Output> {
    let until = Ticks(e.now().0 + seconds * TICKS_PER_SECOND);
    e.advance(until)
}

fn sounds(out: &[Output]) -> Vec<SoundCue> {
    out.iter()
        .filter_map(|o| match o {
            Output::Sound(cue) => Some(*cue),
            _ => None,
        })
        .collect()
}

fn reason(out: &[Output]) -> IgnoreReason {
    out.iter()
        .find_map(|o| match o {
            Output::Ignored { reason, .. } => Some(*reason),
            _ => None,
        })
        .expect("the input was not refused")
}

fn frames(out: Vec<Output>) -> Vec<BoutState> {
    out.into_iter()
        .filter_map(|o| match o {
            Output::StateChanged(s) => Some(s),
            _ => None,
        })
        .collect()
}

/// Fight 1 with Red ahead on two cards, stopped at the end of its time.
fn after_fight_one() -> Engine {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red);
    pt(&mut e, 2, Side::Red);
    run_for(&mut e, 60);
    e
}

fn assert_cell_five_is_the_tally(state: &BoutState) {
    let t = state.team.unwrap();
    assert_eq!(state.red.points[4], t.red, "{state:?}");
    assert_eq!(state.blue.points[4], t.blue, "{state:?}");
}

// ---- the judge-5 cell (06-team 156.8, 221.1) ----

#[test]
fn the_fifth_cell_shows_the_tally_on_the_idle_board() {
    let e = missing_red_member();
    assert_eq!(e.state().team, Some(tally(0, 5, 0)));
    assert_eq!(e.state().red.points, [0, 0, 0, 0, 0]);
    assert_eq!(e.state().blue.points, [0, 0, 0, 0, 5]);
}

#[test]
fn the_fifth_cell_shows_the_tally_from_the_moment_a_fight_ends() {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red);
    pt(&mut e, 2, Side::Red);
    pt(&mut e, 3, Side::Blue);
    let out = run_for(&mut e, 60);
    for frame in frames(out) {
        assert_cell_five_is_the_tally(&frame);
    }
    assert_eq!(e.state().team, Some(tally(2, 1, 1)));
    assert_eq!(e.state().red.points, [1, 1, 0, 0, 2]);
    assert_eq!(e.state().blue.points, [0, 0, 1, 0, 1]);
}

#[test]
fn the_fifth_cell_shows_the_tally_at_every_moment_of_a_match() {
    let mut e = missing_red_member();
    assert_cell_five_is_the_tally(e.state());
    let mut all = Vec::new();
    for _ in 0..5 {
        all.extend(tk(&mut e, TkButton::Start));
        all.extend(pt(&mut e, 1, Side::Blue));
        all.extend(pt(&mut e, 2, Side::Blue));
        all.extend(run_for(&mut e, 30));
        all.extend(tk(&mut e, TkButton::Pause));
        all.extend(tk(&mut e, TkButton::Start));
        all.extend(run_for(&mut e, 30));
    }
    // Blue has 5 + 10. `Stop` sounds, the next clears: the idle board keeps the penalty.
    assert_eq!(e.phase(), Phase::Finished);
    all.extend(tk(&mut e, TkButton::Stop));
    all.extend(tk(&mut e, TkButton::Stop));
    for frame in frames(all) {
        assert_cell_five_is_the_tally(&frame);
    }
    assert_eq!(e.state().blue.points[4], 5);
}

#[test]
fn the_fifth_cell_shows_the_tally_through_the_extra_bout_and_the_first_action() {
    let mut e = team();
    for _ in 0..5 {
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red);
        pt(&mut e, 2, Side::Blue);
        run_for(&mut e, 60);
    }
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
    assert_eq!(e.state().team, Some(tally(5, 5, 10)));
    let mut all = Vec::new();
    all.extend(tk(&mut e, TkButton::Start));
    assert_cell_five_is_the_tally(e.state());
    all.extend(tk(&mut e, TkButton::Start));
    all.extend(pt(&mut e, 1, Side::Red));
    all.extend(run_for(&mut e, 120));
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
    assert_cell_five_is_the_tally(e.state());
    all.extend(tk(&mut e, TkButton::Start));
    assert_cell_five_is_the_tally(e.state());
    all.extend(pt(&mut e, 1, Side::Blue));
    all.extend(run_for(&mut e, 2)); // the press clears itself, the tally does not
    assert_eq!(e.state().blue.points[0], 0);
    all.extend(pt(&mut e, 1, Side::Blue));
    all.extend(pt(&mut e, 2, Side::Blue));
    assert_eq!(e.phase(), Phase::Finished);
    for frame in frames(all) {
        assert_cell_five_is_the_tally(&frame);
    }
}

#[test]
fn votes_ignore_the_fifth_cell() {
    let mut e = team();
    for _ in 0..2 {
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red);
        pt(&mut e, 2, Side::Red);
        run_for(&mut e, 60);
    }
    assert_eq!(e.state().red.points[4], 4);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().votes, v(0, 4, 0));
}

#[test]
fn judge_five_cannot_move_the_tally() {
    let mut e = after_fight_one();
    tk(&mut e, TkButton::Start);
    let out = pt(&mut e, 5, Side::Red);
    assert_eq!(reason(&out), IgnoreReason::NotInThisMode);
    assert_eq!(e.state().red.points[4], 2);
}

#[test]
fn a_typed_fifth_cell_is_refused() {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    let edit = Edit::Points {
        side: Side::Red,
        judge: JudgeId::new(5).unwrap(),
        value: 9,
    };
    assert_eq!(e.edit(edit), Err(EditError::CellShowsTally));
    assert_eq!(e.state().red.points[4], 0);
}

// ---- the end of a fight (06-team 155.3 to 159.5) ----

#[test]
fn a_fight_ends_with_d8_then_silence() {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    let out = run_for(&mut e, 60);
    assert_eq!(TEAM_FIGHT_END_CUE, Some(SoundCue::LastSeconds));
    assert_eq!(sounds(&out), vec![SoundCue::LastSeconds, SoundCue::Silence]);
}

#[test]
fn the_tally_updates_at_once_and_the_cards_stay_through_the_break() {
    let e = after_fight_one();
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.state().team, Some(tally(2, 0, 2)));
    assert_eq!(e.state().red.points, [1, 1, 0, 0, 2]);
    assert_eq!(e.state().blue.points, [0, 0, 0, 0, 0]);
    assert_eq!(e.state().votes, v(2, 2, 0));
    assert!(e.state().flags.in_break);
    assert_eq!(e.state().round, 1);
    assert_eq!(e.state().timer, ClockTime::ZERO);
    assert_eq!(e.break_remaining(), BREAK_SECONDS_FULL);
}

#[test]
fn penalties_of_the_closed_fight_stay_on_the_board_too() {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    warn(&mut e, Side::Red);
    run_for(&mut e, 60);
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.state().red.warnings, 1);
    assert_eq!(e.state().votes, v(0, 0, 4));
    assert_eq!(e.state().team, Some(tally(0, 4, 0)));
}

#[test]
fn start_in_the_break_clears_the_fighters_and_runs_the_next_fight() {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red);
    pt(&mut e, 2, Side::Red);
    warn(&mut e, Side::Blue);
    run_for(&mut e, 60);
    assert_eq!(e.state().team, Some(tally(4, 0, 0)));
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&out), vec![ROUND_START_CUE.unwrap()]);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.state().round, 2);
    assert_eq!(e.state().timer, time(1, 0));
    assert_eq!(e.state().red.points, [0, 0, 0, 0, 4]);
    assert_eq!(e.state().blue.points, [0, 0, 0, 0, 0]);
    assert_eq!(e.state().blue.warnings, 0);
    assert_eq!(e.state().votes, v(0, 4, 0));
    assert!(!e.state().flags.in_break);
}

#[test]
fn a_break_running_out_clears_the_fighters_for_the_next_fight() {
    let mut e = after_fight_one();
    run_for(&mut e, u64::from(BREAK_SECONDS_FULL));
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(e.state().round, 2);
    assert_eq!(e.state().timer, time(1, 0));
    assert_eq!(e.state().red.points, [0, 0, 0, 0, 2]);
    assert_eq!(e.state().votes, v(0, 0, 0));
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().votes, v(0, 4, 0));
}

#[test]
fn nothing_scores_on_the_closed_fight_in_the_break() {
    if TEAM_BREAK_TAKES_SCORE {
        return;
    }
    let mut e = after_fight_one();
    let board = e.state().clone();
    assert_eq!(
        reason(&pt(&mut e, 3, Side::Blue)),
        IgnoreReason::NotInThisPhase
    );
    assert_eq!(
        reason(&warn(&mut e, Side::Blue)),
        IgnoreReason::NotInThisPhase
    );
    let cancel = Input::Judge {
        judge: JudgeId::new(1).unwrap(),
        button: JudgeButton::Cancel {
            side: Side::Red,
            value: 1,
        },
    };
    assert_eq!(reason(&e.apply(cancel)), IgnoreReason::NotInThisPhase);
    assert_eq!(e.state(), &board);
}

#[test]
fn a_typed_card_on_the_closed_fight_is_refused() {
    let mut e = after_fight_one();
    let judge = JudgeId::new(1).unwrap();
    for edit in [
        Edit::Points {
            side: Side::Red,
            judge,
            value: 9,
        },
        Edit::Remarks {
            side: Side::Red,
            value: 1,
        },
        Edit::Warnings {
            side: Side::Red,
            value: 1,
        },
    ] {
        assert_eq!(e.edit(edit), Err(EditError::FightClosed));
    }
    tk(&mut e, TkButton::Pause);
    assert_eq!(
        e.edit(Edit::Warnings {
            side: Side::Red,
            value: 1,
        }),
        Err(EditError::FightClosed)
    );
    // On the next fight's board it counts again.
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::Start);
    e.edit(Edit::Points {
        side: Side::Red,
        judge,
        value: 9,
    })
    .unwrap();
    assert_eq!(e.state().red.points[0], 9);
}

#[test]
fn a_round_number_typed_in_the_break_leaves_the_fights_votes() {
    let mut e = after_fight_one();
    e.edit(Edit::Round(2)).unwrap();
    assert_eq!(e.state().votes, v(2, 2, 0));
    assert_eq!(e.state().red.points, [1, 1, 0, 0, 2]);
}

#[test]
fn the_idle_board_shows_the_number_of_fights() {
    let mut e = team();
    assert_eq!(e.state().round, 5);
    assert_eq!(e.state().timer, time(1, 0));
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 1);
}

// ---- the last fight ----

#[test]
fn the_last_fight_decides_as_today_and_stop_gives_d4() {
    let mut e = team();
    for _ in 0..4 {
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 60);
    }
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red);
    let out = run_for(&mut e, 60);
    assert_eq!(sounds(&out), vec![SoundCue::LastSeconds, SoundCue::Silence]);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(
        e.outcome(),
        Some(Outcome {
            winner: Side::Red,
            by: WinBy::MatchScore
        })
    );
    assert_eq!(e.state().red.points, [0, 0, 0, 0, 1]);
    assert_eq!(sounds(&tk(&mut e, TkButton::Stop)), vec![SoundCue::Stop]);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(sounds(&tk(&mut e, TkButton::Stop)), vec![]);
    assert_eq!(e.phase(), Phase::Setup);
    assert_eq!(e.state().round, 5);
    assert_eq!(e.state().red.points, [0; 5]);
}

#[test]
fn the_extra_bout_wait_keeps_the_tally_on_the_board() {
    let mut e = team();
    for _ in 0..5 {
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red);
        pt(&mut e, 2, Side::Blue);
        run_for(&mut e, 60);
    }
    assert_eq!(e.state().red.points, [0, 0, 0, 0, 5]);
    assert_eq!(e.state().round, TEAM_EXTRA_BOUT_ROUND);
    let restored = {
        let mut other = team();
        other.restore(e.state().clone());
        other
    };
    assert_eq!(restored.phase(), Phase::Awaiting(Awaiting::ExtraRound));
}

// ---- the third warning and the operator's disqualification: not recorded in team ----

#[test]
fn the_third_warning_gives_four_votes_and_closes_the_fight_with_its_cards() {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Blue);
    warn(&mut e, Side::Blue);
    warn(&mut e, Side::Blue);
    let out = warn(&mut e, Side::Blue);
    assert_eq!(sounds(&out), vec![SoundCue::Stop]);
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.state().team, Some(tally(4, 0, 0)));
    assert_eq!(e.state().votes, v(4, 0, 0));
    assert_eq!(TEAM_LOST_FIGHT_KEEPS_CARDS, e.state().blue.warnings == 3);
    assert_eq!(TEAM_LOST_FIGHT_KEEPS_CARDS, e.state().blue.points[0] == 1);
    assert_eq!(e.state().red.points[4], 4);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 2);
    assert_eq!(e.state().blue.warnings, 0);
    assert_eq!(e.state().votes, v(0, 4, 0));
}

#[test]
fn a_disqualification_closes_the_fight_with_its_cards() {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red);
    dq(&mut e, Side::Red);
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.state().team, Some(tally(0, 4, 0)));
    assert_eq!(e.state().votes, v(0, 0, 4));
    assert_eq!(TEAM_LOST_FIGHT_KEEPS_CARDS, e.state().red.points[0] == 1);
    assert_eq!(e.state().blue.points[4], 4);
}

#[test]
fn a_disqualification_in_the_break_is_the_coming_fights_on_a_clear_board() {
    let mut e = after_fight_one();
    dq(&mut e, Side::Red);
    assert_eq!(e.state().round, 2);
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.state().team, Some(tally(2, 4, 2)));
    assert_eq!(e.fights()[1].fight, 2);
    assert_eq!(e.fights()[1].red.points[..4], [0; 4]);
    assert_eq!(e.state().red.points, [0, 0, 0, 0, 2]);
    assert_eq!(e.state().blue.points, [0, 0, 0, 0, 4]);
}

// ---- the +15 keys (06-team 228 to 250) ----

#[test]
fn the_fifteen_keys_stay_cancelled_after_a_fight() {
    let mut e = after_fight_one();
    let board = e.state().clone();
    for key in [TkButton::F1, TkButton::F4] {
        assert_eq!(reason(&tk(&mut e, key)), IgnoreReason::CancelledByRules);
    }
    assert_eq!(e.state(), &board);
}

// ---- restore ----

#[test]
fn a_restored_snapshot_shows_its_tally_in_the_fifth_cell() {
    let mut s = BoutState::blank(Mode::TeamSparring);
    s.round = 2;
    s.timer = time(0, 40);
    s.team = Some(tally(3, 1, 4));
    let mut e = team();
    e.restore(s);
    assert_cell_five_is_the_tally(e.state());
    assert_eq!(e.state().red.points[4], 3);
}

#[test]
fn the_restored_idle_board_with_a_penalty_is_idle() {
    let mut e = missing_red_member();
    let idle = e.state().clone();
    tk(&mut e, TkButton::Start);
    e.restore(idle);
    assert_eq!(e.phase(), Phase::Ready);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 1);
}

#[test]
fn a_restored_break_holds_the_closed_fight_and_counts_nothing_again() {
    let original = after_fight_one();
    let mut e = team();
    e.restore(original.state().clone());
    assert!(matches!(
        e.phase(),
        Phase::Paused {
            resume_to: Resume::Break,
            ..
        }
    ));
    assert_eq!(e.state().team, Some(tally(2, 0, 2)));
    assert_eq!(e.state().red.points, [1, 1, 0, 0, 2]);
    tk(&mut e, TkButton::Start); // back to the break
    tk(&mut e, TkButton::Start); // on to fight 2
    assert_eq!(e.state().round, 2);
    assert_eq!(e.state().red.points, [0, 0, 0, 0, 2]);
}

#[test]
fn a_restored_break_after_a_third_warning_does_not_close_the_fight_again() {
    let mut original = team();
    tk(&mut original, TkButton::Start);
    for _ in 0..3 {
        warn(&mut original, Side::Red);
    }
    assert_eq!(original.state().team, Some(tally(0, 4, 0)));
    let mut e = team();
    e.restore(original.state().clone());
    assert_eq!(e.state().team, Some(tally(0, 4, 0)));
    assert!(e.fights().is_empty());
    assert_eq!(e.state().round, 1);
    assert!(e.state().flags.in_break);
}

#[test]
fn a_restored_first_action_keeps_the_tally_when_its_presses_clear() {
    let mut s = BoutState::blank(Mode::TeamSparring);
    s.round = 0;
    s.round_kind = RoundKind::FirstTechnical;
    s.team = Some(tally(8, 8, 8));
    s.red.points = [1, 0, 0, 0, 8];
    s.blue.points = [0, 0, 0, 0, 8];
    let mut e = team();
    e.restore(s);
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 2);
    assert_eq!(e.state().red.points, [0, 0, 0, 0, 8]);
    assert_eq!(e.state().blue.points, [0, 0, 0, 0, 8]);
}

// ---- the rules layer on frames shaped like 06-team ----

/// A frame as the adapter gives it: `red` and `blue` are the cards of judges 1 to 4, the fifth cell
/// and `team` carry the device's tally.
struct Frame {
    timer: ClockTime,
    red: [u8; 4],
    blue: [u8; 4],
    round: u8,
    votes: Votes,
    running: bool,
    in_break: bool,
    device: TeamTally,
}

impl Frame {
    fn state(&self) -> BoutState {
        let mut s = BoutState::blank(Mode::TeamSparring);
        s.timer = self.timer;
        s.red.points[..4].copy_from_slice(&self.red);
        s.blue.points[..4].copy_from_slice(&self.blue);
        s.red.points[4] = self.device.red;
        s.blue.points[4] = self.device.blue;
        s.round = self.round;
        s.votes = self.votes;
        s.flags.main_timer_running = self.running;
        s.flags.in_break = self.in_break;
        s.team = Some(self.device);
        s
    }
}

/// Idle at round 5 with the device's 0-5-0, two fights of 2-2-0 and 0-2-2, each with its cards kept
/// through the break, the tally coming about 0.8 s after the horn, and the fifth cell dropping to 0
/// for one frame as at 220.5.
fn two_fights_as_recorded() -> Vec<BoutState> {
    let f = |timer, red, blue, round, votes, running, in_break, device| Frame {
        timer,
        red,
        blue,
        round,
        votes,
        running,
        in_break,
        device,
    };
    let none = tally(0, 0, 0);
    let first = tally(2, 0, 2);
    let both = tally(2, 2, 4);
    let cleared = [0; 4];
    let (red_1, blue_1) = ([3, 5, 0, 0], [0, 4, 0, 0]);
    let (red_2, blue_2) = ([1, 2, 0, 0], [6, 5, 0, 0]);
    [
        f(
            time(1, 0),
            cleared,
            cleared,
            5,
            v(0, 5, 0),
            false,
            false,
            none,
        ),
        f(
            time(1, 0),
            cleared,
            cleared,
            1,
            v(0, 5, 0),
            true,
            false,
            none,
        ),
        f(
            time(1, 0),
            cleared,
            cleared,
            1,
            v(0, 4, 0),
            true,
            false,
            none,
        ),
        f(time(0, 30), red_1, blue_1, 1, v(2, 2, 0), true, false, none),
        f(
            ClockTime::ZERO,
            red_1,
            blue_1,
            1,
            v(2, 2, 0),
            true,
            false,
            none,
        ),
        f(
            ClockTime::ZERO,
            red_1,
            blue_1,
            1,
            v(2, 2, 0),
            true,
            true,
            none,
        ),
        f(
            ClockTime::ZERO,
            red_1,
            blue_1,
            1,
            v(2, 2, 0),
            true,
            true,
            first,
        ),
        f(
            time(1, 0),
            cleared,
            cleared,
            2,
            v(2, 2, 0),
            true,
            false,
            first,
        ),
        f(
            time(1, 0),
            cleared,
            cleared,
            2,
            v(0, 4, 0),
            true,
            false,
            first,
        ),
        f(
            time(0, 30),
            red_2,
            blue_2,
            2,
            v(0, 2, 2),
            true,
            false,
            first,
        ),
        f(
            ClockTime::ZERO,
            red_2,
            blue_2,
            2,
            v(0, 2, 2),
            true,
            false,
            first,
        ),
        f(
            ClockTime::ZERO,
            red_2,
            blue_2,
            2,
            v(0, 2, 2),
            true,
            true,
            tally(0, 0, 2),
        ),
        f(
            ClockTime::ZERO,
            red_2,
            blue_2,
            2,
            v(0, 2, 2),
            true,
            true,
            tally(2, 0, 4),
        ),
        f(
            ClockTime::ZERO,
            red_2,
            blue_2,
            2,
            v(0, 2, 2),
            true,
            true,
            both,
        ),
    ]
    .iter()
    .map(Frame::state)
    .collect()
}

fn derived(states: &[BoutState]) -> TeamMatchResult {
    derive_team_match(&setup(), DevicePointStorage::Raw, states)
}

#[test]
fn recorded_frames_keep_the_fights_votes_through_the_break() {
    let d = derived(&two_fights_as_recorded());
    assert_eq!(d.fight_votes, [v(2, 2, 0), v(0, 2, 2)]);
    assert_eq!(d.tally, tally(2, 2, 4));
    assert_eq!(d.winner, None);
    assert!(!d.extra_bout_due);
    assert!(d.prompts.is_empty(), "{:?}", d.prompts);
}

#[test]
fn the_devices_plus_fifteen_and_minus_two_change_nothing_and_raise_the_prompt() {
    // The fifth cell goes 02, 11h, 0Fh on both sides during the break.
    let mut states = two_fights_as_recorded();
    let mut frame = |red: u8, blue: u8| {
        let mut s = states.last().unwrap().clone();
        s.red.points[4] = red;
        s.blue.points[4] = blue;
        s.team = Some(tally(red, blue, 4));
        states.push(s);
    };
    frame(0x11, 0x02);
    frame(0x11, 0x11);
    frame(0x0F, 0x0F);
    let d = derived(&states);
    assert_eq!(d.tally, tally(2, 2, 4));
    assert_eq!(d.fight_votes, [v(2, 2, 0), v(0, 2, 2)]);
    assert_eq!(d.winner, None);
    assert_eq!(
        d.prompts,
        vec![Prompt::TeamTallyDiffersFromDevice {
            device: tally(0x0F, 0x0F, 4),
            computed: tally(2, 2, 4),
        }]
    );
}

#[test]
fn a_fight_in_a_break_is_closed_before_the_device_shows_its_tally() {
    let states = two_fights_as_recorded();
    let d = derived(&states[..6]);
    assert_eq!(d.tally, tally(2, 0, 2));
    assert_eq!(d.fight_votes, [v(2, 2, 0)]);
}

#[test]
fn the_tally_arriving_after_start_still_counts_for_the_fight_held() {
    // The device's tally can come after a quick `Start`: a jump of four across the boundary.
    let frame = |round, red: [u8; 4], device, timer, in_break| {
        Frame {
            timer,
            red,
            blue: [0; 4],
            round,
            votes: v(0, 4, 0),
            running: true,
            in_break,
            device,
        }
        .state()
    };
    let states = vec![
        frame(1, [1, 1, 0, 0], tally(0, 0, 0), time(0, 10), false),
        frame(1, [1, 1, 0, 0], tally(0, 0, 0), ClockTime::ZERO, true),
        frame(2, [0; 4], tally(0, 4, 0), time(1, 0), false),
    ];
    let d = derived(&states);
    assert_eq!(d.fight_votes, [v(0, 0, 4)]);
    assert_eq!(d.tally, tally(0, 4, 0));
}

#[test]
fn the_jump_of_a_loss_holds_while_the_cards_stay() {
    // An operator's disqualification: the cards say Red, the tally jumps four for Blue, same round.
    let frame = |device, in_break, votes| {
        Frame {
            timer: if in_break {
                ClockTime::ZERO
            } else {
                time(0, 20)
            },
            red: [1, 1, 0, 0],
            blue: [0; 4],
            round: 1,
            votes,
            running: true,
            in_break,
            device,
        }
        .state()
    };
    let states = vec![
        frame(tally(0, 0, 0), false, v(2, 2, 0)),
        frame(tally(0, 4, 0), true, v(0, 0, 4)),
    ];
    let d = derived(&states);
    assert_eq!(d.fight_votes, [v(0, 0, 4)]);
    assert_eq!(d.tally, tally(0, 4, 0));
    assert!(d.prompts.is_empty(), "{:?}", d.prompts);
}

#[test]
fn an_engine_journal_with_every_way_of_closing_a_fight_agrees() {
    let mut e = team();
    let mut states = vec![e.state().clone()];
    let keep = |out: Vec<Output>, states: &mut Vec<BoutState>| states.extend(frames(out));
    let agrees = |e: &Engine, states: &[BoutState]| {
        let d = derive_team_match(e.setup(), DevicePointStorage::Raw, states);
        assert_eq!(Some(d.tally), e.state().team);
        assert!(d.prompts.is_empty(), "{:?}", d.prompts);
        assert_eq!(d.winner, e.outcome().map(|o| o.winner));
    };
    // Fight 1 by the time, Start from the break.
    keep(tk(&mut e, TkButton::Start), &mut states);
    keep(pt(&mut e, 1, Side::Red), &mut states);
    keep(run_for(&mut e, 60), &mut states);
    agrees(&e, &states);
    // Fight 2 by a third warning.
    keep(tk(&mut e, TkButton::Start), &mut states);
    for _ in 0..3 {
        keep(warn(&mut e, Side::Blue), &mut states);
    }
    agrees(&e, &states);
    // Fight 3 by a disqualification in the break.
    keep(dq(&mut e, Side::Blue), &mut states);
    agrees(&e, &states);
    assert_eq!(e.state().round, 3);
    // Fight 4 from a break run out.
    keep(run_for(&mut e, u64::from(BREAK_SECONDS_FULL)), &mut states);
    agrees(&e, &states);
    assert_eq!(e.phase(), Phase::Ready);
    keep(tk(&mut e, TkButton::Start), &mut states);
    keep(dq(&mut e, Side::Red), &mut states);
    agrees(&e, &states);
    // Fight 5 by a disqualification in the break, which decides the match.
    keep(dq(&mut e, Side::Red), &mut states);
    agrees(&e, &states);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.fights().len(), 5);
}

#[test]
fn a_loss_in_a_break_that_leaves_the_match_level_is_that_fights() {
    // Fight 5 lost in the break makes 8:8: its frame shows the extra bout's number already, and a
    // disqualification in the wait that follows is the extra bout's.
    let mut e = team();
    let mut states = vec![e.state().clone()];
    let mut act = |e: &mut Engine, out: Vec<Output>| {
        states.extend(frames(out));
        derive_team_match(e.setup(), DevicePointStorage::Raw, &states)
    };
    let out = dq(&mut e, Side::Red);
    act(&mut e, out);
    let out = tk(&mut e, TkButton::Start);
    act(&mut e, out);
    let out = run_for(&mut e, 60);
    act(&mut e, out);
    for side in [Side::Blue, Side::Blue, Side::Red] {
        let out = dq(&mut e, side);
        let d = act(&mut e, out);
        assert_eq!(Some(d.tally), e.state().team);
    }
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
    assert_eq!(e.state().round, TEAM_EXTRA_BOUT_ROUND);
    let d = act(&mut e, vec![]);
    assert_eq!(d.tally, tally(8, 8, 4));
    assert!(d.extra_bout_due);
    assert_eq!(d.fight_votes.len(), 5);
    let out = dq(&mut e, Side::Red);
    let d = act(&mut e, out);
    assert_eq!(Some(d.tally), e.state().team);
    assert_eq!(d.tally, tally(8, 12, 4));
    assert_eq!(d.fight_votes.len(), 6);
    assert_eq!(d.winner, Some(Side::Blue));
    assert_eq!(d.winner, e.outcome().map(|o| o.winner));
}

#[test]
fn a_new_match_after_one_fight_forgets_the_old_one() {
    let mut e = after_fight_one();
    let mut states = vec![e.state().clone()];
    states.extend(frames(tk(&mut e, TkButton::Stop)));
    states.extend(frames(tk(&mut e, TkButton::Stop)));
    assert_eq!(e.state().round, 5);
    let d = derive_team_match(e.setup(), DevicePointStorage::Raw, &states);
    assert_eq!(d.tally, tally(0, 0, 0));
    assert!(d.fight_votes.is_empty());
    assert!(d.prompts.is_empty(), "{:?}", d.prompts);
}

// ---- the protocol ----

#[test]
fn protocol_totals_leave_the_fifth_cell_out() {
    let mut journal = Journal::new();
    journal.record_setup(UnixMillis(0), setup());
    let e = after_fight_one();
    assert_eq!(e.state().red.points[4], 2);
    journal.record_snapshot(UnixMillis(1), e.state().clone());
    let protocol = journal.protocol();
    let row = protocol.rows.last().unwrap();
    assert_eq!(row.red_total, 2);
    assert_eq!(row.blue_total, 0);
    assert_eq!(row.red.points[4], 2);
}

// ---- the review of the whole range ----

fn frame_of(round: u8, red: [u8; 4], blue: [u8; 4], votes: Votes, device: TeamTally) -> Frame {
    Frame {
        timer: time(0, 20),
        red,
        blue,
        round,
        votes,
        running: true,
        in_break: false,
        device,
    }
}

fn in_break(mut f: Frame) -> Frame {
    f.timer = ClockTime::ZERO;
    f.in_break = true;
    f
}

fn fight_one_of_four_votes() -> Vec<BoutState> {
    let cards = frame_of(1, [1; 4], [0; 4], v(4, 0, 0), tally(0, 0, 0));
    let closed = in_break(frame_of(1, [1; 4], [0; 4], v(4, 0, 0), tally(4, 0, 0)));
    vec![cards.state(), closed.state()]
}

#[test]
fn a_tally_cell_dropping_and_coming_back_is_no_lost_fight() {
    // 06-team 219.937 to 221.105: 02, 00, 02. With 4 in the cell the return reads as a jump of four.
    let (red, blue) = ([1, 0, 0, 0], [0, 1, 1, 0]);
    let votes = v(1, 1, 2);
    let mut states = fight_one_of_four_votes();
    states.push(frame_of(2, red, blue, votes, tally(4, 0, 0)).state());
    for device in [
        tally(4, 0, 0),
        tally(0, 0, 0),
        tally(4, 0, 0),
        tally(5, 2, 2),
    ] {
        states.push(in_break(frame_of(2, red, blue, votes, device)).state());
    }
    let d = derived(&states);
    assert_eq!(d.fight_votes, [v(4, 0, 0), votes]);
    assert_eq!((d.tally.red, d.tally.blue), (5, 2));
    assert!(d.prompts.is_empty(), "{:?}", d.prompts);
}

#[test]
fn a_tally_cell_coming_back_after_start_is_no_lost_fight() {
    // The same drop, with `Start` before the cell comes back: the pair crosses the boundary.
    let (red, blue) = ([1, 0, 0, 0], [0, 1, 1, 0]);
    let votes = v(1, 1, 2);
    let mut states = fight_one_of_four_votes();
    states.push(frame_of(2, red, blue, votes, tally(4, 0, 0)).state());
    states.push(in_break(frame_of(2, red, blue, votes, tally(0, 0, 0))).state());
    let mut next = frame_of(3, [0; 4], [0; 4], v(0, 4, 0), tally(4, 0, 0));
    next.timer = time(1, 0);
    states.push(next.state());
    let d = derived(&states);
    assert_eq!(d.fight_votes, [v(4, 0, 0), votes]);
}

#[test]
fn a_new_high_of_four_is_still_a_lost_fight() {
    let cards = ([1, 1, 0, 0], [0; 4]);
    let mut states = fight_one_of_four_votes();
    states.push(frame_of(2, cards.0, cards.1, v(2, 2, 0), tally(4, 0, 0)).state());
    states.push(in_break(frame_of(2, cards.0, cards.1, v(0, 0, 4), tally(4, 4, 0))).state());
    let d = derived(&states);
    assert_eq!(d.fight_votes, [v(4, 0, 0), v(0, 0, 4)]);
}

#[test]
fn the_device_has_no_draws_cell_and_they_are_not_compared() {
    let mut states = two_fights_as_recorded();
    let mut last = states.last().unwrap().clone();
    last.team = Some(tally(2, 2, 0));
    states.push(last);
    let d = derived(&states);
    assert_eq!(d.tally, tally(2, 2, 4));
    assert!(d.prompts.is_empty(), "{:?}", d.prompts);
}

/// A clear as the device shows it, votes 0-0-0, whatever else the box left on the board.
fn clear_frame(minutes: u8, round: u8, device: TeamTally) -> BoutState {
    Frame {
        timer: time(minutes, 0),
        red: [0; 4],
        blue: [0; 4],
        round,
        votes: v(0, 0, 0),
        running: false,
        in_break: false,
        device,
    }
    .state()
}

#[test]
fn a_restored_clear_of_the_device_is_the_idle_board() {
    // 06-team 63.439 and 80.874 after a `Stop`, 252.040 after the match.
    for frame in [
        clear_frame(2, 2, tally(0, 0, 0)),
        clear_frame(1, 2, tally(0, 0, 0)),
        clear_frame(0, 3, tally(0, 0, 0)),
    ] {
        let mut e = team();
        e.restore(frame);
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().timer, time(1, 0));
        assert_eq!(e.state().round, 5);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().round, 1);
        assert_eq!(e.state().timer, time(1, 0));
        assert_eq!(e.state().votes, v(0, 4, 0));
    }
}

#[test]
fn a_restored_clear_keeps_the_missing_member_penalty() {
    let mut e = missing_red_member();
    e.restore(clear_frame(2, 2, tally(0, 5, 0)));
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(e.state().blue.points[4], 5);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 1);
}

#[test]
fn a_restored_clear_on_the_same_engine_forgets_the_match() {
    let mut e = after_fight_one();
    assert_eq!(e.fights().len(), 1);
    e.restore(clear_frame(2, 2, tally(0, 0, 0)));
    assert!(e.fights().is_empty());
}

#[test]
fn only_a_clear_board_at_the_starting_tally_is_idle() {
    let restored = |frame: BoutState| {
        let mut e = team();
        e.restore(frame);
        e
    };
    // Votes in the tally: a match goes on.
    assert!(matches!(
        restored(clear_frame(1, 2, tally(2, 0, 2))).phase(),
        Phase::Paused { .. }
    ));
    // A card on the board.
    let mut card = clear_frame(1, 2, tally(0, 0, 0));
    card.red.points[0] = 1;
    assert!(matches!(restored(card).phase(), Phase::Paused { .. }));
    // Compared votes.
    let mut compared = clear_frame(1, 2, tally(0, 0, 0));
    compared.votes = v(0, 4, 0);
    assert!(matches!(restored(compared).phase(), Phase::Paused { .. }));
    // A break and a first action are their own boards.
    let mut a_break = clear_frame(0, 2, tally(0, 0, 0));
    a_break.flags.in_break = true;
    assert!(restored(a_break).state().flags.in_break);
    let mut action = clear_frame(0, 0, tally(0, 0, 0));
    action.round_kind = RoundKind::FirstTechnical;
    assert_eq!(
        restored(action).state().round_kind,
        RoundKind::FirstTechnical
    );
}

#[test]
fn the_rules_layer_reads_a_clear_of_the_device_as_a_new_match() {
    // A `Stop` after one fight, the clear at 2:00 round 2, then a new match at 1:00.
    let mut states = two_fights_as_recorded();
    states.truncate(7); // fight 1 closed, in its break
    states.push(clear_frame(2, 2, tally(0, 0, 0)));
    let d = derived(&states);
    assert_eq!(d.tally, tally(0, 0, 0));
    assert!(d.fight_votes.is_empty());
    assert!(d.prompts.is_empty(), "{:?}", d.prompts);

    states.push(clear_frame(2, 1, tally(0, 0, 0)));
    let mut run = clear_frame(1, 1, tally(0, 0, 0));
    run.votes = v(0, 4, 0);
    run.flags.main_timer_running = true;
    states.push(run);
    let d = derived(&states);
    assert_eq!(d.tally, tally(0, 0, 0));
    assert!(d.fight_votes.is_empty());
    assert!(d.prompts.is_empty(), "{:?}", d.prompts);
}

#[test]
fn a_press_on_a_cleared_board_counts_for_fight_one() {
    let mut pressed = clear_frame(2, 2, tally(0, 0, 0));
    pressed.red.points[0] = 1;
    pressed.votes = v(1, 3, 0);
    let mut closed = pressed.clone();
    closed.round = 1;
    closed.timer = ClockTime::ZERO;
    closed.flags.in_break = true;
    closed.team = Some(tally(1, 0, 3));
    closed.red.points[4] = 1;
    let d = derived(&[clear_frame(2, 2, tally(0, 0, 0)), pressed, closed]);
    assert_eq!(d.fight_votes, [v(1, 3, 0)]);
    assert_eq!(d.tally, tally(1, 0, 3));
}
