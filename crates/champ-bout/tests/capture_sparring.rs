//! The sparring flow as the hardware capture of 2026-11-06 recorded it. Values are invented; the
//! shapes follow the recordings named in each section.

use champ_bout::guesses::*;
use champ_bout::*;

fn time(minutes: u8, seconds: u8) -> ClockTime {
    ClockTime { minutes, seconds }
}

fn v(red: u8, draw: u8, blue: u8) -> Votes {
    Votes { red, draw, blue }
}

fn eng() -> Engine {
    Engine::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap()
}

/// 1:00 x 1.
fn one_round() -> Engine {
    Engine::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap()
}

fn team() -> Engine {
    Engine::new(BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring)).unwrap()
}

fn tk(e: &mut Engine, b: TkButton) -> Vec<Output> {
    e.apply(Input::Timekeeper(b))
}

fn pt(e: &mut Engine, judge: u8, side: Side, value: u8) -> Vec<Output> {
    e.apply(Input::Judge {
        judge: JudgeId::new(judge).unwrap(),
        button: JudgeButton::Point { side, value },
    })
}

fn cancel_pt(e: &mut Engine, judge: u8, side: Side, value: u8) -> Vec<Output> {
    e.apply(Input::Judge {
        judge: JudgeId::new(judge).unwrap(),
        button: JudgeButton::Cancel { side, value },
    })
}

fn warn(e: &mut Engine, side: Side) -> Vec<Output> {
    e.apply(Input::Penalty {
        side,
        kind: PenaltyKind::Warning,
        cancel: false,
    })
}

fn unwarn(e: &mut Engine, side: Side) -> Vec<Output> {
    e.apply(Input::Penalty {
        side,
        kind: PenaltyKind::Warning,
        cancel: true,
    })
}

fn remark(e: &mut Engine, side: Side) -> Vec<Output> {
    e.apply(Input::Penalty {
        side,
        kind: PenaltyKind::Remark,
        cancel: false,
    })
}

fn run_for(e: &mut Engine, ticks: u64) -> Vec<Output> {
    let until = Ticks(e.now().0 + ticks);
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

fn ignored(out: &[Output]) -> Option<IgnoreReason> {
    out.iter().find_map(|o| match o {
        Output::Ignored { reason, .. } => Some(*reason),
        _ => None,
    })
}

/// Round end, tied, wait for the extra round on a 1:00 x 1 bout.
fn waiting_for_extra() -> Engine {
    let mut e = one_round();
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 6_000);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
    e
}

fn in_extra() -> Engine {
    let mut e = waiting_for_extra();
    tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Running);
    e
}

fn waiting_for_first_technical() -> Engine {
    let mut e = in_extra();
    run_for(&mut e, 6_000);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
    e
}

fn in_first_technical() -> Engine {
    let mut e = waiting_for_first_technical();
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round_kind, RoundKind::FirstTechnical);
    e
}

// ---- the idle frame (01-start, 02-modes, 03-sparring-5) ----

#[test]
fn idle_frame_shows_the_round_length_and_the_number_of_rounds() {
    let e = eng();
    assert_eq!(e.phase(), Phase::Setup);
    assert_eq!(e.state().timer, time(2, 0));
    assert_eq!(e.state().round, 2);
    assert_eq!(e.state().votes, v(0, 0, 0));

    let e = team();
    assert_eq!(e.state().timer, time(1, 0));
    assert_eq!(e.state().round, 5);

    let e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul)).unwrap();
    assert_eq!(e.state().round, 1);
}

#[test]
fn blank_state_is_not_the_idle_frame() {
    let blank = BoutState::blank(Mode::Sparring);
    assert_eq!(blank.round, 1);
    assert_eq!(blank.timer, ClockTime::ZERO);
}

#[test]
fn f1_updates_the_idle_frame() {
    let mut e = eng();
    tk(&mut e, TkButton::F1);
    assert_eq!(e.state().timer, time(1, 30));
    assert_eq!(e.state().round, 2);
    tk(&mut e, TkButton::F1);
    tk(&mut e, TkButton::F1);
    assert_eq!(e.state().timer, time(2, 0));
    assert_eq!(e.state().round, 1);
}

#[test]
fn start_makes_round_one_and_the_votes_live() {
    let mut e = eng();
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 1);
    assert_eq!(e.state().votes, v(0, 4, 0));
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(sounds(&out), vec![SoundCue::Silence]);
}

#[test]
fn power_on_and_restart_send_the_idle_frame_and_no_sound() {
    let mut em = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    em.power_on(Ticks(0));
    let idle = em.engine().state().clone();
    assert_eq!(idle.timer, time(2, 0));
    assert_eq!(idle.round, 2);
    assert!(matches!(
        em.poll(),
        Some(DeviceEvent::Link(LinkEvent::Connected(_)))
    ));
    assert_eq!(em.poll(), Some(DeviceEvent::State(idle.clone())));
    assert_eq!(em.poll(), None);

    em.press(Input::Timekeeper(TkButton::Start), Ticks(0));
    while em.poll().is_some() {}
    em.restart(Ticks(100));
    assert_eq!(em.poll(), Some(DeviceEvent::Link(LinkEvent::Restarted)));
    assert_eq!(em.poll(), Some(DeviceEvent::State(idle)));
    assert_eq!(em.poll(), None);
}

#[test]
fn setup_command_sends_no_sound() {
    let mut em = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    em.power_on(Ticks(0));
    while em.poll().is_some() {}
    em.command(DeviceCommand::SetupBout(BoutSetup::sparring(
        ROUND_PRESETS[1],
    )))
    .unwrap();
    let idle = em.engine().state().clone();
    assert_eq!(idle.timer, time(1, 30));
    assert_eq!(em.poll(), Some(DeviceEvent::State(idle)));
    assert_eq!(em.poll(), None);
}

#[test]
fn restoring_the_idle_frame_is_ready_and_start_makes_round_one() {
    let mut e = eng();
    let idle = e.state().clone();
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 500);
    e.restore(idle);
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(e.outcome(), None);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 1);
    assert_eq!(e.state().timer, time(2, 0));
}

// ---- remarks and warnings come from the panel (03-sparring-2) ----

#[test]
fn panel_buttons_give_and_take_back_penalties() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    remark(&mut e, Side::Red);
    warn(&mut e, Side::Blue);
    assert_eq!(e.state().red.remarks, 1);
    assert_eq!(e.state().blue.warnings, 1);
    unwarn(&mut e, Side::Blue);
    assert_eq!(e.state().blue.warnings, 0);
    assert_eq!(
        ignored(&unwarn(&mut e, Side::Blue)),
        Some(IgnoreReason::NothingToCancel)
    );
}

#[test]
fn panel_buttons_follow_the_phase_rules() {
    let mut e = eng();
    remark(&mut e, Side::Red);
    assert_eq!(e.state().red.remarks, 1); // Setup
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::Pause);
    assert_eq!(
        ignored(&remark(&mut e, Side::Red)),
        Some(IgnoreReason::Paused)
    );

    let mut e = waiting_for_extra();
    assert_eq!(
        ignored(&remark(&mut e, Side::Red)),
        Some(IgnoreReason::NotInThisPhase)
    );

    let mut e = eng();
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::Stop);
    assert_eq!(
        ignored(&remark(&mut e, Side::Red)),
        Some(IgnoreReason::Finished)
    );

    let mut e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul)).unwrap();
    assert_eq!(
        ignored(&remark(&mut e, Side::Red)),
        Some(IgnoreReason::NotInThisMode)
    );
}

#[test]
fn handset_five_does_nothing_in_the_sparring_modes() {
    for mut e in [eng(), team()] {
        tk(&mut e, TkButton::Start);
        let before = e.state().clone();
        for out in [
            pt(&mut e, 5, Side::Red, 1),
            pt(&mut e, 5, Side::Red, 2),
            cancel_pt(&mut e, 5, Side::Red, 1),
        ] {
            assert_eq!(ignored(&out), Some(IgnoreReason::NotInThisMode));
        }
        assert_eq!(e.state(), &before);
    }
}

// ---- cues (03-sparring-2, -4, -5) ----

#[test]
fn cues_of_a_personal_bout() {
    assert_eq!(ROUND_START_CUE, Some(SoundCue::Silence));
    assert_eq!(ROUND_END_CUE, Some(SoundCue::Silence));
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    let out = run_for(&mut e, 12_000);
    assert_eq!(sounds(&out), vec![SoundCue::Silence]);
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(
        sounds(&tk(&mut e, TkButton::Start)),
        vec![SoundCue::Silence]
    );
    let out = run_for(&mut e, 12_000);
    assert_eq!(sounds(&out), vec![SoundCue::Silence]);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
}

#[test]
fn a_decided_final_round_sends_the_timed_win_cue() {
    let mut e = one_round();
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red, 1);
    pt(&mut e, 2, Side::Red, 1);
    let out = run_for(&mut e, 6_000);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(
        sounds(&out),
        TIMED_WIN_END_CUE.into_iter().collect::<Vec<_>>()
    );
}

// ---- Stop and the clear sequence (03-sparring-5, 06-team) ----

#[test]
fn stop_finishes_in_every_open_phase_with_the_board_as_it_is() {
    let mut running = eng();
    tk(&mut running, TkButton::Start);
    pt(&mut running, 1, Side::Red, 1);
    run_for(&mut running, 1_000);

    let mut paused = running.clone();
    tk(&mut paused, TkButton::Pause);

    let mut doctor = running.clone();
    tk(&mut doctor, TkButton::Doctor);

    let mut in_break = eng();
    tk(&mut in_break, TkButton::Start);
    run_for(&mut in_break, 12_000);

    let mut ready = running.clone();
    tk(&mut ready, TkButton::RoundAbort);

    let waiting = waiting_for_extra();
    let first = waiting_for_first_technical();

    for mut e in [running, paused, doctor, in_break, ready, waiting, first] {
        let mut board = e.state().clone();
        board.flags.main_timer_running = false;
        board.flags.extra_timer_running = false;
        let out = tk(&mut e, TkButton::Stop);
        assert_eq!(sounds(&out), vec![SoundCue::Stop]);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.state(), &board);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.extra_timer(), None);
        // Nothing keeps counting.
        let until = run_for(&mut e, 10_000);
        assert_eq!(until, vec![]);
    }
}

#[test]
fn stop_in_setup_is_ignored() {
    let mut e = eng();
    assert_eq!(
        ignored(&tk(&mut e, TkButton::Stop)),
        Some(IgnoreReason::NotInThisPhase)
    );
}

#[test]
fn the_first_start_after_a_finish_clears_silently_and_the_second_runs_round_one() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red, 1);
    tk(&mut e, TkButton::Stop);
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&out), vec![]);
    assert_eq!(e.phase(), Phase::Setup);
    assert_eq!(e.state().round, 2);
    assert_eq!(e.state().timer, time(2, 0));
    assert_eq!(e.state().red.points, [0; JUDGE_COUNT]);
    assert_eq!(e.state().votes, v(0, 0, 0));
    tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.state().round, 1);
}

#[test]
fn stop_after_a_finish_by_time_sounds_once_and_clears_on_the_next_press() {
    let mut e = one_round();
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red, 1);
    pt(&mut e, 2, Side::Red, 1);
    run_for(&mut e, 6_000);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(sounds(&tk(&mut e, TkButton::Stop)), vec![SoundCue::Stop]);
    assert_eq!(e.phase(), Phase::Finished);
    assert!(e.outcome().is_some());
    assert_eq!(sounds(&tk(&mut e, TkButton::Stop)), vec![]);
    assert_eq!(e.phase(), Phase::Setup);
    assert_eq!(e.outcome(), None);
}

#[test]
fn stop_after_stop_clears_without_a_cue() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::Stop);
    assert_eq!(sounds(&tk(&mut e, TkButton::Stop)), vec![]);
    assert_eq!(e.phase(), Phase::Setup);
    assert_eq!(e.state().round, 2);
    // The next bout has its own Stop.
    tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&tk(&mut e, TkButton::Stop)), vec![SoundCue::Stop]);
}

// ---- three warnings and the sums (03-sparring-5) ----

#[test]
fn the_third_warning_decides_at_once_and_the_clock_runs_on() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    warn(&mut e, Side::Red);
    let second = warn(&mut e, Side::Red);
    assert_eq!(sounds(&second), vec![]);
    assert_eq!(e.state().votes, v(0, 0, 4)); // signed: the device's floor would read 0-4-0
    let third = warn(&mut e, Side::Red);
    assert_eq!(sounds(&third), vec![]);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(
        e.outcome(),
        Some(Outcome {
            winner: Side::Blue,
            by: WinBy::Warnings
        })
    );
    assert_eq!(e.state().votes, v(0, 0, 4));
    assert!(e.state().flags.main_timer_running);
    run_for(&mut e, 1_000);
    assert_eq!(e.state().timer, time(1, 50));

    assert_eq!(sounds(&tk(&mut e, TkButton::Stop)), vec![SoundCue::Stop]);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(
        e.outcome(),
        Some(Outcome {
            winner: Side::Blue,
            by: WinBy::Warnings
        })
    );
    assert_eq!(e.state().timer, time(1, 50));
}

#[test]
fn the_votes_stay_fixed_while_the_loss_holds() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    for _ in 0..3 {
        warn(&mut e, Side::Blue);
    }
    assert_eq!(e.state().votes, v(4, 0, 0));
    for judge in 1..=4 {
        pt(&mut e, judge, Side::Blue, 3);
    }
    assert_eq!(e.state().blue.points, [3, 3, 3, 3, 0]);
    assert_eq!(e.state().votes, v(4, 0, 0));
}

#[test]
fn cancelling_below_the_limit_lifts_the_loss() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    for _ in 0..4 {
        warn(&mut e, Side::Blue);
    }
    unwarn(&mut e, Side::Blue);
    assert_eq!(e.state().blue.warnings, 3);
    assert!(e.outcome().is_some()); // still at the limit
    unwarn(&mut e, Side::Blue);
    assert_eq!(e.outcome(), None);
    assert_eq!(e.state().votes, v(4, 0, 0)); // two warnings on a clean board: live again
    pt(&mut e, 1, Side::Blue, 3);
    assert_eq!(e.state().votes, v(3, 0, 1));
}

#[test]
fn the_winner_cannot_lose_as_well() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    for _ in 0..3 {
        warn(&mut e, Side::Blue);
    }
    warn(&mut e, Side::Red);
    warn(&mut e, Side::Red);
    assert_eq!(
        ignored(&warn(&mut e, Side::Red)),
        Some(IgnoreReason::Finished)
    );
    assert_eq!(e.state().red.warnings, 2);
}

#[test]
fn the_timer_running_out_keeps_the_decided_loss_and_holds_no_break() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    for _ in 0..3 {
        warn(&mut e, Side::Red);
    }
    let out = run_for(&mut e, 12_000);
    assert_eq!(
        sounds(&out),
        TIMED_WIN_END_CUE.into_iter().collect::<Vec<_>>()
    );
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.state().votes, v(0, 0, 4));
    assert_eq!(
        e.outcome(),
        Some(Outcome {
            winner: Side::Blue,
            by: WinBy::Warnings
        })
    );
}

#[test]
fn the_full_light_sum_also_decides_without_stopping() {
    let mut e =
        Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::FullLight)).unwrap();
    tk(&mut e, TkButton::Start);
    for _ in 0..3 {
        remark(&mut e, Side::Blue);
    }
    warn(&mut e, Side::Blue);
    assert_eq!(e.outcome(), None);
    warn(&mut e, Side::Blue);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(
        e.outcome(),
        Some(Outcome {
            winner: Side::Red,
            by: WinBy::PenaltySum
        })
    );
}

#[test]
fn the_operators_disqualification_still_finishes_at_once() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    let out = e.apply(Input::Operator(OperatorInput::DisqualifyFighter {
        side: Side::Red,
    }));
    assert_eq!(sounds(&out), vec![SoundCue::Stop]);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.state().votes, v(0, 0, 4));
}

#[test]
fn the_third_warning_in_a_team_fight_keeps_todays_rule() {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    for _ in 0..3 {
        warn(&mut e, Side::Red);
    }
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.state().team.unwrap().blue, 4);
}

#[test]
fn a_third_warning_on_the_idle_team_board_closes_fight_one() {
    let mut e = team();
    for _ in 0..3 {
        warn(&mut e, Side::Red);
    }
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.fights()[0].fight, 1);
    assert_eq!(e.state().team.unwrap().blue, 4);
}

#[test]
fn a_loss_in_a_team_break_is_the_coming_fights() {
    let mut e = team();
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 6_000);
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.state().round, 1);
    e.apply(Input::Operator(OperatorInput::DisqualifyFighter {
        side: Side::Red,
    }));
    assert_eq!(e.fights()[1].fight, 2);
    assert_eq!(e.state().team.unwrap().blue, 4);
    assert_eq!(e.state().round, 2);
    assert_eq!(e.phase(), Phase::Break);
}

// ---- breaks (03-sparring-2, 06-team) ----

#[test]
fn a_break_shows_zero_and_the_same_round() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 12_000);
    assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.state().timer, ClockTime::ZERO);
    assert_eq!(e.state().round, 1);
    assert!(e.state().flags.in_break);
    assert_eq!(e.break_remaining(), 60);
    let quiet = run_for(&mut e, 1_000);
    assert_eq!(quiet, vec![]); // the private countdown does not touch the board
    assert_eq!(e.break_remaining(), 50);
}

#[test]
fn start_in_a_break_makes_the_next_round() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 12_000);
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.state().round, 2);
    assert_eq!(e.state().timer, time(2, 0));
    assert!(!e.state().flags.in_break);
    assert_eq!(sounds(&out), vec![SoundCue::Silence]);
    assert_eq!(e.break_remaining(), 0);
}

#[test]
fn a_break_running_out_moves_to_ready_with_the_next_round() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 12_000 + 6_000);
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(e.state().round, 2);
    assert_eq!(e.state().timer, time(2, 0));
    assert!(!e.state().flags.in_break);
}

#[test]
fn doctor_in_a_break_freezes_the_countdown() {
    let mut e = eng();
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 12_000 + 1_000);
    tk(&mut e, TkButton::Doctor);
    assert_eq!(e.extra_timer(), Some((ExtraTimerKind::Doctor, 60)));
    run_for(&mut e, 2_000);
    assert_eq!(e.break_remaining(), 50);
    assert_eq!(e.state().timer, ClockTime::ZERO);
    assert!(e.state().flags.in_break);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Break);
    run_for(&mut e, 100);
    assert_eq!(e.break_remaining(), 49);
}

#[test]
fn extra_timers_run_only_from_running_time() {
    for button in [TkButton::Doctor, TkButton::Equipment, TkButton::TechPause] {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Pause);
        assert_eq!(ignored(&tk(&mut e, button)), Some(IgnoreReason::Paused));

        let mut e = eng();
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 12_000);
        tk(&mut e, TkButton::Pause);
        assert_eq!(ignored(&tk(&mut e, button)), Some(IgnoreReason::Paused));
    }
}

// ---- extra round (03-sparring-4) ----

#[test]
fn the_tied_final_round_waits_with_round_one_and_zeroes_itself() {
    let mut e = one_round();
    tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red, 3);
    remark(&mut e, Side::Blue);
    warn(&mut e, Side::Red);
    warn(&mut e, Side::Blue); // level on every other card
    run_for(&mut e, 6_000);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
    assert_eq!(e.state().timer, ClockTime::ZERO);
    assert_eq!(e.state().round, EXTRA_WAIT_DISPLAY_NUMBER);
    assert_eq!(e.state().round, 1);
    assert_eq!(e.state().red.points[0], 3);
    assert_eq!(e.state().blue.remarks, 1);

    let quiet = run_for(&mut e, EXTRA_ROUND_ZERO_DELAY_TICKS - 1);
    assert_eq!(quiet, vec![]);
    assert_eq!(e.state().red.points[0], 3);
    let cleared = run_for(&mut e, 1);
    assert_eq!(sounds(&cleared), vec![]);
    assert_eq!(e.state().red.points[0], 0);
    assert_eq!(e.state().blue.remarks, 0);
    assert_eq!(e.state().red.warnings, 0);
    assert_eq!(e.state().votes, v(0, 4, 0));
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
    assert_eq!(run_for(&mut e, 5_000), vec![]);
}

#[test]
fn one_start_begins_the_extra_round_at_any_moment_of_the_wait() {
    for wait in [10, EXTRA_ROUND_ZERO_DELAY_TICKS + 100] {
        let mut e = one_round();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 3);
        run_for(&mut e, 6_000 + wait);
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().round_kind, RoundKind::Extra);
        assert_eq!(e.state().round, EXTRA_ROUND_DISPLAY_NUMBER);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().timer, time(1, 0));
        assert_eq!(e.state().red.points[0], 0);
        assert_eq!(e.state().votes, v(0, 4, 0));
        assert_eq!(sounds(&out), vec![SoundCue::Silence]);
        // The pending zeroing does not fire into the extra round.
        pt(&mut e, 1, Side::Red, 1);
        run_for(&mut e, EXTRA_ROUND_ZERO_DELAY_TICKS + 1);
        assert_eq!(e.state().red.points[0], 1);
    }
}

#[test]
fn a_tied_extra_round_moves_to_the_first_technical_wait_by_itself() {
    let mut e = in_extra();
    let out = run_for(&mut e, 6_000);
    assert_eq!(sounds(&out), vec![SoundCue::Silence]);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
    assert_eq!(e.state().timer, ClockTime::ZERO);
}

// ---- first technical (03-sparring-4) ----

#[test]
fn the_wait_alternates_nine_and_zero() {
    assert_eq!(FIRST_TECHNICAL_ROUND_TOGGLE_TICKS, 35);
    let mut e = waiting_for_first_technical();
    assert_eq!(e.state().round, 9);
    run_for(&mut e, 34);
    assert_eq!(e.state().round, 9);
    run_for(&mut e, 1);
    assert_eq!(e.state().round, 0);
    run_for(&mut e, 35);
    assert_eq!(e.state().round, 9);
}

#[test]
fn start_runs_the_first_technical_with_a_steady_zero() {
    let mut e = waiting_for_first_technical();
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.state().round_kind, RoundKind::FirstTechnical);
    assert_eq!(e.state().round, 0);
    assert_eq!(e.state().timer, ClockTime::ZERO);
    assert_eq!(e.state().votes, v(0, 4, 0));
    assert_eq!(sounds(&out), vec![SoundCue::Silence]);
    assert_eq!(run_for(&mut e, 10_000), vec![]);
    assert_eq!(e.state().round, 0);
    assert_eq!(e.state().timer, ClockTime::ZERO);
}

#[test]
fn a_press_clears_itself_after_the_window() {
    let mut e = in_first_technical();
    pt(&mut e, 1, Side::Red, 1);
    assert_eq!(e.state().red.points[0], 1);
    assert_eq!(e.state().votes, v(1, 3, 0));
    run_for(&mut e, FIRST_TECHNICAL_WINDOW_TICKS - 1);
    assert_eq!(e.state().red.points[0], 1);
    run_for(&mut e, 1);
    assert_eq!(e.state().red.points[0], 0);
    assert_eq!(e.state().votes, v(0, 4, 0));
    assert_eq!(e.phase(), Phase::Running);
}

#[test]
fn two_judges_inside_the_window_end_the_bout() {
    let mut e = in_first_technical();
    pt(&mut e, 1, Side::Blue, 1);
    run_for(&mut e, 30);
    let out = pt(&mut e, 2, Side::Blue, 1);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(
        e.outcome(),
        Some(Outcome {
            winner: Side::Blue,
            by: WinBy::FirstTechnical
        })
    );
    assert_eq!(e.state().votes, v(0, 2, 2));
    assert_eq!(e.state().blue.points, [1, 1, 0, 0, 0]);
    assert_eq!(sounds(&out), vec![SoundCue::Stop]);
    // The cells stay on a finished board.
    assert_eq!(run_for(&mut e, 1_000), vec![]);
}

#[test]
fn two_judges_outside_the_window_do_not() {
    let mut e = in_first_technical();
    pt(&mut e, 1, Side::Blue, 1);
    run_for(&mut e, FIRST_TECHNICAL_WINDOW_TICKS);
    pt(&mut e, 2, Side::Blue, 1);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.outcome(), None);
}

#[test]
fn penalties_cannot_move_the_cards_of_a_first_technical() {
    let mut e = in_first_technical();
    warn(&mut e, Side::Red);
    warn(&mut e, Side::Red);
    assert_eq!(e.state().votes, v(0, 4, 0));
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.outcome(), None);
    for _ in 0..3 {
        remark(&mut e, Side::Blue);
    }
    assert_eq!(e.state().votes, v(0, 4, 0));
    pt(&mut e, 1, Side::Red, 1);
    assert_eq!(e.state().votes, v(1, 3, 0));
}

#[test]
fn a_cancel_never_finishes_a_first_technical() {
    let mut e = in_first_technical();
    pt(&mut e, 1, Side::Blue, 1);
    pt(&mut e, 1, Side::Red, 1); // judge 1 level
    pt(&mut e, 2, Side::Red, 1); // 1-3-0
    assert_eq!(e.state().votes, v(1, 3, 0));
    let out = cancel_pt(&mut e, 1, Side::Blue, 1); // 2-2-0 by a cancel
    assert_eq!(e.state().votes, v(2, 2, 0));
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.outcome(), None);
    assert_eq!(sounds(&out), vec![]);
    // A pause and a resume do not finish it either.
    tk(&mut e, TkButton::Pause);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Running);
}

#[test]
fn restored_cells_of_a_first_technical_get_a_fresh_window() {
    let mut s = BoutState::blank(Mode::Sparring);
    s.round = 0;
    s.round_kind = RoundKind::FirstTechnical;
    s.red.points = [1, 0, 0, 0, 0];
    s.votes = v(1, 3, 0);
    let mut e = one_round();
    e.restore(s);
    assert_ne!(e.phase(), Phase::Finished);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Running);
    run_for(&mut e, FIRST_TECHNICAL_WINDOW_TICKS);
    assert_eq!(e.state().red.points[0], 0);
    assert_eq!(e.state().votes, v(0, 4, 0));
}

#[test]
fn a_restored_majority_of_a_first_technical_stays_finished() {
    let mut s = BoutState::blank(Mode::Sparring);
    s.round = 0;
    s.round_kind = RoundKind::FirstTechnical;
    s.blue.points = [1, 1, 0, 0, 0];
    // Penalties do not count there: this warning does not change who won.
    s.blue.warnings = 2;
    let mut e = one_round();
    e.restore(s);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(
        e.outcome(),
        Some(Outcome {
            winner: Side::Blue,
            by: WinBy::FirstTechnical
        })
    );
    assert_eq!(e.state().votes, v(0, 2, 2));
}

// ---- the rules layer on frames shaped like the recordings ----

fn frame(minutes: u8, seconds: u8, round: u8, votes: Votes) -> BoutState {
    let mut s = BoutState::blank(Mode::Sparring);
    s.timer = time(minutes, seconds);
    s.round = round;
    s.votes = votes;
    s
}

fn storage_derive(setup: &BoutSetup, states: &[BoutState]) -> DerivedResult {
    derive(setup, DEVICE_POINT_STORAGE, states)
}

#[test]
fn derive_reads_frames_shaped_like_an_extra_time_recording() {
    assert_eq!(DEVICE_POINT_STORAGE, DevicePointStorage::Raw);
    let setup = BoutSetup::sparring(ROUND_PRESETS[0]);
    // Second round, level cards, ends with round 1 on the board and the cards still there.
    let mut running = frame(0, 37, 2, v(0, 4, 0));
    running.red.points = [7, 3, 0, 0, 0];
    running.blue.points = [7, 3, 0, 0, 0];
    running.flags.main_timer_running = true;
    let mut ended = running.clone();
    ended.timer = ClockTime::ZERO;
    ended.round = 1;
    ended.flags.main_timer_running = false;
    let mut zeroed = frame(0, 0, 1, v(0, 4, 0));
    zeroed.red.points = [0; JUDGE_COUNT];

    let mut states = vec![running.clone()];
    assert_eq!(storage_derive(&setup, &states).verdict, Verdict::Undecided);
    states.push(ended);
    assert_eq!(
        storage_derive(&setup, &states).verdict,
        Verdict::ExtraRoundDue
    );
    states.push(zeroed);
    assert_eq!(
        storage_derive(&setup, &states).verdict,
        Verdict::ExtraRoundDue
    );

    // Extra round running with round 2, then time up and level.
    let mut extra = frame(1, 0, 2, v(0, 4, 0));
    extra.round_kind = RoundKind::Extra;
    extra.flags.main_timer_running = true;
    states.push(extra.clone());
    assert_eq!(storage_derive(&setup, &states).verdict, Verdict::Undecided);
    let mut extra_end = extra;
    extra_end.timer = ClockTime::ZERO;
    extra_end.flags.main_timer_running = false;
    states.push(extra_end);
    assert_eq!(
        storage_derive(&setup, &states).verdict,
        Verdict::FirstTechnicalDue
    );

    // First technical: a press that cleared itself decides nothing, two at once do.
    let mut first = frame(0, 0, 0, v(0, 4, 0));
    first.round_kind = RoundKind::FirstTechnical;
    first.flags.main_timer_running = true;
    states.push(first.clone());
    let mut one = first.clone();
    one.red.points[0] = 1;
    one.votes = v(1, 3, 0);
    states.push(one);
    assert_eq!(storage_derive(&setup, &states).verdict, Verdict::Undecided);
    states.push(first.clone());
    assert_eq!(storage_derive(&setup, &states).votes, v(0, 4, 0));
    let mut two = first;
    two.blue.points = [1, 1, 0, 0, 0];
    two.votes = v(0, 2, 2);
    states.push(two);
    let derived = storage_derive(&setup, &states);
    assert_eq!(
        derived.verdict,
        Verdict::Winner(Outcome {
            winner: Side::Blue,
            by: WinBy::FirstTechnical
        })
    );
    assert_eq!(derived.prompts, vec![]);
}

#[test]
fn derive_keeps_penalties_out_of_a_first_technical_frame() {
    let setup = BoutSetup::sparring(ROUND_PRESETS[0]);
    let mut first = frame(0, 0, 0, v(0, 4, 0));
    first.round_kind = RoundKind::FirstTechnical;
    let mut warned = first.clone();
    warned.red.warnings = 2;
    let derived = storage_derive(&setup, &[first, warned]);
    assert_eq!(derived.votes, v(0, 4, 0));
    assert_eq!(derived.verdict, Verdict::Undecided);
    assert_eq!(derived.true_points[0], [0; 4]);
}

#[test]
fn derive_reads_frames_shaped_like_a_three_warnings_recording() {
    let setup = BoutSetup::sparring(ROUND_PRESETS[0]);
    let idle = frame(2, 0, 2, v(0, 0, 0));
    let mut w1 = frame(1, 47, 1, v(0, 4, 0));
    w1.flags.main_timer_running = true;
    w1.red.warnings = 1;
    let mut w3 = w1.clone();
    w3.timer = time(1, 44);
    w3.red.warnings = 3;
    w3.votes = v(0, 0, 4);
    let derived = storage_derive(&setup, &[idle.clone(), w1.clone(), w3.clone()]);
    assert_eq!(
        derived.verdict,
        Verdict::Winner(Outcome {
            winner: Side::Blue,
            by: WinBy::Warnings
        })
    );
    // The device has not stopped: the rules still prompt.
    assert!(derived
        .prompts
        .iter()
        .any(|p| matches!(p, Prompt::DisqualifyNow { .. })));
    // After Stop the frame shows the same board with the clock still.
    let mut stopped = w3;
    stopped.flags.main_timer_running = false;
    let derived = storage_derive(&setup, &[idle, w1, stopped]);
    assert!(!derived
        .prompts
        .iter()
        .any(|p| matches!(p, Prompt::DisqualifyNow { .. })));
}

#[test]
fn the_idle_frame_is_not_concluded_by_derive_or_restore() {
    let setup = BoutSetup::sparring(ROUND_PRESETS[5]); // 1:00 x 1
    let idle = Engine::new(setup.clone()).unwrap().state().clone();
    assert_eq!(idle.round, 1);
    assert_eq!(
        storage_derive(&setup, std::slice::from_ref(&idle)).verdict,
        Verdict::Undecided
    );
    let mut e = Engine::new(setup).unwrap();
    e.restore(idle);
    assert_eq!(e.phase(), Phase::Ready);
}

#[test]
fn a_regular_frame_at_zero_in_a_break_is_not_concluded() {
    let setup = BoutSetup::sparring(ROUND_PRESETS[0]);
    let mut s = frame(0, 0, 1, v(2, 2, 0));
    s.red.points = [1, 1, 0, 0, 0];
    s.flags.in_break = true;
    s.flags.main_timer_running = true;
    assert_eq!(
        storage_derive(&setup, &[s.clone()]).verdict,
        Verdict::Undecided
    );
    let mut e = Engine::new(setup).unwrap();
    e.restore(s);
    assert_eq!(e.outcome(), None);
    assert!(matches!(
        e.phase(),
        Phase::Paused {
            resume_to: Resume::Break,
            ..
        }
    ));
    assert_eq!(e.state().timer, ClockTime::ZERO);
}

#[test]
fn a_regular_frame_at_zero_with_round_one_is_concluded() {
    let mut s = frame(0, 0, 1, v(2, 2, 0));
    s.red.points = [1, 1, 0, 0, 0];
    let mut e = eng();
    e.restore(s);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.outcome().map(|o| o.by), Some(WinBy::Votes));
}

// ---- presets and indicators (journal 16:17, 07 section 7) ----

#[test]
fn extra_timer_presets_cycle_as_the_box_does() {
    assert_eq!(EXTRA_TIMER_DEFAULT_INDEX, 0);
    assert_eq!(
        EXTRA_TIMER_PRESETS.map(|p| p.indicator()),
        ["911", "921", "912", "922"]
    );
    assert_eq!(
        EXTRA_TIMER_PRESETS.map(|p| (p.equipment_seconds, p.doctor_seconds)),
        [(60, 60), (120, 60), (60, 120), (120, 120)]
    );
    assert_eq!(
        BoutSetup::sparring(ROUND_PRESETS[0]).extra_timers,
        EXTRA_TIMER_PRESETS[0]
    );
}

#[test]
fn mode_indicators_have_no_space() {
    assert_eq!(Mode::Sparring.indicator(), "000");
    assert_eq!(Mode::Tul.indicator(), "717");
    assert_eq!(Mode::TeamTul.indicator(), "818");
    assert_eq!(Mode::TraditionalSparring.indicator(), "919");
    assert_eq!(Mode::TeamSparring.indicator(), "9 60");
}

#[test]
fn f4_shows_nothing_on_the_service_board_but_still_toggles_the_break() {
    let mut em = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    em.power_on(Ticks(0));
    assert_eq!(em.service_indicator(), "000");
    em.press(Input::Timekeeper(TkButton::F4), Ticks(0));
    assert_eq!(em.service_indicator(), "000");
    assert_eq!(em.engine().setup().break_seconds, BREAK_SECONDS_HALF);
    em.press(Input::Timekeeper(TkButton::F3), Ticks(0));
    assert_eq!(em.service_indicator(), "921");
}
