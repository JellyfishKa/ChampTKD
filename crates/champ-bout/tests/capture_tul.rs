//! Tul, team tul and traditional sparring as the hardware capture of 2026-11-06 recorded them. Values
//! are invented; the shapes follow the recordings named in each section.

use champ_bout::*;

fn time(minutes: u8, seconds: u8) -> ClockTime {
    ClockTime { minutes, seconds }
}

fn stage(number: u8) -> ClockTime {
    time(0, number)
}

fn v(red: u8, draw: u8, blue: u8) -> Votes {
    Votes { red, draw, blue }
}

fn setup(mode: Mode, tuls: u8) -> BoutSetup {
    BoutSetup::sparring(ROUND_PRESETS[0])
        .with_mode(mode)
        .with_tuls(tuls)
}

fn eng(mode: Mode, tuls: u8) -> Engine {
    Engine::new(setup(mode, tuls)).unwrap()
}

fn tk(e: &mut Engine, b: TkButton) -> Vec<Output> {
    e.apply(Input::Timekeeper(b))
}

fn press(e: &mut Engine, judge: u8, performer: Side, button: TulButton) -> Vec<Output> {
    e.apply(Input::Judge {
        judge: JudgeId::new(judge).unwrap(),
        button: JudgeButton::Tul { performer, button },
    })
}

fn take_back(e: &mut Engine, judge: u8, performer: Side, button: TulButton) -> Vec<Output> {
    e.apply(Input::Judge {
        judge: JudgeId::new(judge).unwrap(),
        button: JudgeButton::TulCancel { performer, button },
    })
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

fn ignored(out: &[Output]) -> Option<IgnoreReason> {
    out.iter().find_map(|o| match o {
        Output::Ignored { reason, .. } => Some(*reason),
        _ => None,
    })
}

fn changed(out: &[Output]) -> bool {
    out.iter().any(|o| matches!(o, Output::StateChanged(_)))
}

fn by_votes(winner: Side) -> Option<Outcome> {
    Some(Outcome {
        winner,
        by: WinBy::Votes,
    })
}

const TUL_MODES: [Mode; 2] = [Mode::Tul, Mode::TeamTul];

/// A meeting of two tuls with a clean first tul, standing at the second stage.
fn at_stage_two(mode: Mode) -> Engine {
    let mut e = eng(mode, 2);
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().timer, stage(2));
    e
}

// ---- the handset buttons (04-tul-1, 04-tul-2) ----

#[test]
fn every_tul_like_mode_starts_at_ten() {
    for mode in [Mode::Tul, Mode::TeamTul, Mode::TraditionalSparring] {
        let e = eng(mode, 1);
        assert_eq!(e.state().red.points, [100; 5], "{mode:?}");
        assert_eq!(e.state().blue.points, [100; 5], "{mode:?}");
    }
}

#[test]
fn the_error_button_takes_two_tenths() {
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    press(&mut e, 1, Side::Red, TulButton::B1);
    assert_eq!(e.state().red.points, [98, 100, 100, 100, 100]);
}

#[test]
fn the_one_point_button_counts_its_press_and_nothing_else() {
    // 04-tul-2 162.2 to 164.0: the press counters grow, no frame changes.
    for mode in TUL_MODES {
        let mut e = eng(mode, 1);
        tk(&mut e, TkButton::Start);
        let before = e.state().clone();
        let out = press(&mut e, 1, Side::Red, TulButton::B2);
        assert_eq!(ignored(&out), None, "{mode:?}");
        assert!(!changed(&out), "{mode:?}");
        assert_eq!(e.state(), &before, "{mode:?}");
        let card = e.tul().unwrap().current.scores[0][0];
        assert_eq!(card.presses[0], [0, 1, 0], "{mode:?}");

        let out = take_back(&mut e, 1, Side::Red, TulButton::B2);
        assert_eq!(ignored(&out), None, "{mode:?}");
        assert!(!changed(&out), "{mode:?}");
        let card = e.tul().unwrap().current.scores[0][0];
        assert_eq!(card.presses[0], [0, 0, 0], "{mode:?}");
    }
}

#[test]
fn the_one_point_button_is_accepted_on_a_zero_card_too() {
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    press(&mut e, 1, Side::Red, TulButton::B3);
    assert_eq!(e.state().red.points[0], 0);
    let out = press(&mut e, 1, Side::Red, TulButton::B2);
    assert_eq!(ignored(&out), None);
    assert!(!changed(&out));
    let card = e.tul().unwrap().current.scores[0][0];
    assert_eq!(card.presses[0], [0, 1, 1]);
}

#[test]
fn before_a_start_the_one_point_button_does_not_touch_the_votes_either() {
    let mut e = eng(Mode::Tul, 1);
    assert_eq!(e.state().votes, v(0, 0, 0));
    let out = press(&mut e, 1, Side::Red, TulButton::B2);
    assert_eq!(ignored(&out), None);
    assert!(!changed(&out));
    assert_eq!(e.state().votes, v(0, 0, 0));
}

#[test]
fn level_two_keeps_its_steps() {
    let mut e = eng(Mode::TeamTul, 1);
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::F4);
    press(&mut e, 1, Side::Red, TulButton::B1);
    assert_eq!(e.state().red.points[0], 95);
    press(&mut e, 2, Side::Red, TulButton::B2);
    assert_eq!(e.state().red.points[1], 90);
    press(&mut e, 3, Side::Red, TulButton::B3);
    assert_eq!(e.state().red.points[2], 60);
}

#[test]
fn the_zero_button_gives_zero_at_once_and_the_votes_follow() {
    // 04-tul-1 111.9 to 113.0.
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    for _ in 0..3 {
        press(&mut e, 1, Side::Blue, TulButton::B1);
    }
    assert_eq!(e.state().votes, v(1, 4, 0));
    press(&mut e, 1, Side::Red, TulButton::B3);
    assert_eq!(e.state().red.points[0], 0);
    assert_eq!(e.state().votes, v(0, 4, 1));
    press(&mut e, 1, Side::Blue, TulButton::B3);
    assert_eq!(e.state().votes, v(0, 5, 0));
}

// ---- the stages in the seconds (04-tul-1, 04-tul-2) ----

#[test]
fn the_cleared_board_shows_no_stage() {
    for mode in TUL_MODES {
        let e = eng(mode, 2);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert_eq!(e.state().round, 1);
        assert_eq!(e.state().votes, v(0, 0, 0));
    }
}

#[test]
fn start_makes_the_first_stage() {
    // 04-tul-2 138.9.
    for mode in TUL_MODES {
        let mut e = eng(mode, 2);
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(sounds(&out), vec![SoundCue::TulD], "{mode:?}");
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().timer, stage(1));
        assert_eq!(e.state().round, 1);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().votes, v(0, 5, 0));
        assert!(e.state().flags.main_timer_running);
    }
}

#[test]
fn the_stage_does_not_count_as_time_passes() {
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    assert_eq!(run_for(&mut e, 300), vec![]);
    assert_eq!(e.state().timer, stage(1));
}

#[test]
fn start_at_the_first_stage_of_two_makes_the_second() {
    // 04-tul-2 141.8.
    for mode in TUL_MODES {
        let mut e = eng(mode, 2);
        tk(&mut e, TkButton::Start);
        press(&mut e, 1, Side::Red, TulButton::B1);
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(sounds(&out), vec![SoundCue::TulD], "{mode:?}");
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().timer, stage(2));
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().votes, v(0, 5, 0));
        let run = e.tul().unwrap();
        assert_eq!(run.memory.len(), 1);
        let one = JudgeId::new(1).unwrap();
        assert_eq!(run.memory[0].value(mode, Side::Red, one), 98);
    }
}

#[test]
fn start_at_the_last_stage_clears_this_tul_only() {
    // 04-tul-2 143.0, 144.0: the second stage again, the board back at 10.0.
    let mut e = eng(Mode::Tul, 2);
    tk(&mut e, TkButton::Start);
    press(&mut e, 1, Side::Red, TulButton::B1);
    tk(&mut e, TkButton::Start);
    press(&mut e, 2, Side::Blue, TulButton::B1);
    for _ in 0..2 {
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(sounds(&out), vec![SoundCue::TulD]);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().timer, stage(2));
        assert_eq!(e.state().blue.points, [100; 5]);
        assert_eq!(e.state().votes, v(0, 5, 0));
        assert_eq!(e.tul().unwrap().memory.len(), 1);
        assert_eq!(
            ignored(&take_back(&mut e, 2, Side::Blue, TulButton::B1)),
            Some(IgnoreReason::NothingToCancel)
        );
    }
}

#[test]
fn a_meeting_of_one_tul_stays_on_its_stage() {
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    press(&mut e, 1, Side::Red, TulButton::B1);
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&out), vec![SoundCue::TulD]);
    assert_eq!(e.state().timer, stage(1));
    assert_eq!(e.state().red.points, [100; 5]);
    assert_eq!(e.tul().unwrap().memory.len(), 0);
}

#[test]
fn the_round_stays_the_number_of_the_performance() {
    let mut e = eng(Mode::Tul, 2);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 1);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 2);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 2);
}

// ---- votes live (04-tul-1 102.9, 04-tul-2 155.0 to 161.6) ----

#[test]
fn votes_follow_every_press_on_the_current_board() {
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().votes, v(0, 5, 0));
    press(&mut e, 3, Side::Red, TulButton::B1);
    assert_eq!(e.state().votes, v(0, 4, 1));
    press(&mut e, 3, Side::Blue, TulButton::B1);
    assert_eq!(e.state().votes, v(0, 5, 0));
    press(&mut e, 3, Side::Blue, TulButton::B1);
    assert_eq!(e.state().votes, v(1, 4, 0));
    take_back(&mut e, 3, Side::Blue, TulButton::B1);
    assert_eq!(e.state().votes, v(0, 5, 0));
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.outcome(), None);
}

#[test]
fn votes_at_the_second_stage_are_on_this_tuls_board() {
    let mut e = eng(Mode::Tul, 2);
    tk(&mut e, TkButton::Start);
    press(&mut e, 1, Side::Red, TulButton::B1);
    assert_eq!(e.state().votes, v(0, 4, 1));
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().votes, v(0, 5, 0));
    press(&mut e, 2, Side::Blue, TulButton::B1);
    assert_eq!(e.state().votes, v(1, 4, 0));
}

#[test]
fn a_typed_score_moves_the_votes_too() {
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    e.edit(Edit::Points {
        side: Side::Blue,
        judge: JudgeId::new(4).unwrap(),
        value: 90,
    })
    .unwrap();
    assert_eq!(e.state().votes, v(1, 4, 0));
}

// ---- Stop at a stage (04-tul-2 144.9, 165.5; 06-team 319.7) ----

#[test]
fn stop_shows_the_sums_with_the_fifth_cell_empty() {
    for mode in TUL_MODES {
        let mut e = eng(mode, 2);
        tk(&mut e, TkButton::Start);
        press(&mut e, 3, Side::Red, TulButton::B1);
        tk(&mut e, TkButton::Start);
        press(&mut e, 3, Side::Blue, TulButton::B1);
        let out = tk(&mut e, TkButton::Stop);
        assert_eq!(sounds(&out), vec![SoundCue::TulC], "{mode:?}");
        assert_eq!(e.state().timer, stage(3));
        assert_eq!(e.state().red.points, [200, 200, 198, 200, 0]);
        assert_eq!(e.state().blue.points, [200, 200, 198, 200, 0]);
        assert_eq!(e.state().votes, v(0, 5, 0));
        assert!(!e.state().flags.main_timer_running);
    }
}

#[test]
fn the_fifth_judge_votes_on_the_sum_in_memory_not_on_the_empty_cell() {
    let mut e = eng(Mode::Tul, 2);
    tk(&mut e, TkButton::Start);
    press(&mut e, 5, Side::Blue, TulButton::B1);
    tk(&mut e, TkButton::Start);
    press(&mut e, 1, Side::Blue, TulButton::B1);
    press(&mut e, 2, Side::Blue, TulButton::B1);
    tk(&mut e, TkButton::Stop);
    assert_eq!(e.state().red.points[4], 0);
    assert_eq!(e.state().blue.points[4], 0);
    assert_eq!(e.state().votes, v(3, 2, 0));
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.outcome(), by_votes(Side::Red));
}

#[test]
fn a_winner_finishes_with_no_stop_cue() {
    for mode in TUL_MODES {
        let mut e = eng(mode, 1);
        tk(&mut e, TkButton::Start);
        for judge in 1..=3 {
            press(&mut e, judge, Side::Red, TulButton::B1);
        }
        let out = tk(&mut e, TkButton::Stop);
        assert_eq!(sounds(&out), vec![SoundCue::TulC], "{mode:?}");
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), by_votes(Side::Blue));
        assert_eq!(e.state().timer, stage(3));
    }
}

#[test]
fn a_tie_waits_for_another_tul_with_no_other_cue() {
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    let out = tk(&mut e, TkButton::Stop);
    assert_eq!(sounds(&out), vec![SoundCue::TulC]);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
    assert_eq!(e.outcome(), None);
    assert_eq!(e.state().timer, stage(3));
    assert_eq!(e.state().votes, v(0, 5, 0));
}

#[test]
fn stop_at_the_first_stage_of_two_ends_it_on_the_first_tul() {
    // 06-team 319.7 ended a team tul at its first stage; the device showed 0:00, the engine 0:03.
    for mode in TUL_MODES {
        let mut e = eng(mode, 2);
        tk(&mut e, TkButton::Start);
        for _ in 0..3 {
            press(&mut e, 2, Side::Red, TulButton::B1);
        }
        assert_eq!(e.state().red.points[1], 94);
        let out = tk(&mut e, TkButton::Stop);
        assert_eq!(sounds(&out), vec![SoundCue::TulC], "{mode:?}");
        assert_eq!(e.state().timer, stage(3));
        assert_eq!(e.state().red.points, [100, 94, 100, 100, 0]);
        assert_eq!(e.state().blue.points, [100, 100, 100, 100, 0]);
        assert_eq!(e.state().votes, v(0, 4, 1));
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
    }
}

#[test]
fn stop_at_a_stage_stopped_by_pause_ends_it_too() {
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::Pause);
    let out = tk(&mut e, TkButton::Stop);
    assert_eq!(sounds(&out), vec![SoundCue::TulC]);
    assert_eq!(e.state().timer, stage(3));
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
}

#[test]
fn stop_with_no_stage_is_refused() {
    let mut e = eng(Mode::Tul, 1);
    assert_eq!(e.phase(), Phase::Setup);
    assert_eq!(
        ignored(&tk(&mut e, TkButton::Stop)),
        Some(IgnoreReason::NotInThisPhase)
    );
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::RoundAbort);
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(e.state().timer, ClockTime::ZERO);
    assert_eq!(
        ignored(&tk(&mut e, TkButton::Stop)),
        Some(IgnoreReason::NotInThisPhase)
    );
}

// ---- after the result (04-tul-2 146.1, 165.9) ----

#[test]
fn stop_on_a_finished_result_is_a_new_bout() {
    for mode in TUL_MODES {
        let mut e = eng(mode, 2);
        tk(&mut e, TkButton::Start);
        for judge in 1..=3 {
            press(&mut e, judge, Side::Red, TulButton::B1);
        }
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Finished);
        let out = tk(&mut e, TkButton::Stop);
        assert_eq!(sounds(&out), vec![SoundCue::TulC], "{mode:?}");
        assert_eq!(e.phase(), Phase::Setup);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert_eq!(e.state().round, 1);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().votes, v(0, 0, 0));
        assert!(e.tul().unwrap().memory.is_empty());

        // 04-tul-2 147.1: the next Start is the first stage.
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(sounds(&out), vec![SoundCue::TulD]);
        assert_eq!(e.state().timer, stage(1));
    }
}

#[test]
fn start_on_a_finished_result_clears_it_silently() {
    let mut e = eng(Mode::Tul, 1);
    tk(&mut e, TkButton::Start);
    for judge in 1..=3 {
        press(&mut e, judge, Side::Red, TulButton::B1);
    }
    tk(&mut e, TkButton::Stop);
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&out), vec![]);
    assert_eq!(e.phase(), Phase::Setup);
}

#[test]
fn stop_on_a_tie_prepares_the_next_attempt() {
    let mut e = at_stage_two(Mode::Tul);
    tk(&mut e, TkButton::Stop);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
    let out = tk(&mut e, TkButton::Stop);
    assert_eq!(sounds(&out), vec![SoundCue::TulC]);
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(e.state().timer, ClockTime::ZERO);
    assert_eq!(e.state().round, 3);
    assert_eq!(e.state().red.points, [100; 5]);
    assert!(!e.state().flags.main_timer_running);
    let run = e.tul().unwrap();
    assert_eq!(run.current.number, 3);
    assert_eq!(run.memory.len(), 2);
    assert_eq!(run.counted_from, 2);
    assert_eq!(run.tuls_to_count, 1);
    assert_eq!(run.traditional, None);

    let out = tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&out), vec![SoundCue::TulD]);
    assert_eq!(e.state().timer, stage(1));
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.state().votes, v(0, 5, 0));
}

#[test]
fn start_on_a_tie_goes_straight_to_the_first_stage() {
    let mut e = at_stage_two(Mode::TeamTul);
    tk(&mut e, TkButton::Stop);
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&out), vec![SoundCue::TulD]);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.state().timer, stage(1));
    assert_eq!(e.state().round, 3);
    assert_eq!(e.state().votes, v(0, 5, 0));
    assert_eq!(e.state().red.points, [100; 5]);
    assert_eq!(e.tul().unwrap().memory.len(), 2);
}

#[test]
fn the_tie_break_votes_on_its_own_tul() {
    let mut e = at_stage_two(Mode::Tul);
    tk(&mut e, TkButton::Stop);
    tk(&mut e, TkButton::Start);
    for judge in 1..=3 {
        press(&mut e, judge, Side::Blue, TulButton::B1);
    }
    tk(&mut e, TkButton::Stop);
    assert_eq!(e.state().red.points, [100, 100, 100, 100, 0]);
    assert_eq!(e.state().blue.points, [98, 98, 98, 100, 0]);
    assert_eq!(e.outcome(), by_votes(Side::Red));
}

#[test]
fn no_cue_of_the_sparring_flow_sounds_in_a_whole_tul_bout() {
    let mut e = eng(Mode::Tul, 2);
    let mut all = Vec::new();
    all.extend(tk(&mut e, TkButton::Start));
    all.extend(tk(&mut e, TkButton::Start));
    all.extend(tk(&mut e, TkButton::Stop));
    all.extend(tk(&mut e, TkButton::Stop));
    all.extend(tk(&mut e, TkButton::Start));
    for judge in 1..=3 {
        all.extend(press(&mut e, judge, Side::Blue, TulButton::B1));
    }
    all.extend(tk(&mut e, TkButton::Stop));
    all.extend(tk(&mut e, TkButton::Stop));
    assert_eq!(
        sounds(&all),
        vec![
            SoundCue::TulD,
            SoundCue::TulD,
            SoundCue::TulC,
            SoundCue::TulC,
            SoundCue::TulD,
            SoundCue::TulC,
            SoundCue::TulC,
        ]
    );
}

// ---- restore of a tul ----

/// A snapshot goes to the engine it came from and to a new one.
fn targets(e: &Engine, snapshot: &BoutState, tuls: u8) -> [Engine; 2] {
    let mut same = e.clone();
    same.restore(snapshot.clone());
    let mut fresh = eng(snapshot.mode, tuls);
    fresh.restore(snapshot.clone());
    [same, fresh]
}

#[test]
fn a_running_stage_with_live_votes_is_not_concluded() {
    let mut e = eng(Mode::Tul, 2);
    tk(&mut e, TkButton::Start);
    press(&mut e, 1, Side::Blue, TulButton::B1);
    press(&mut e, 2, Side::Blue, TulButton::B1);
    press(&mut e, 3, Side::Blue, TulButton::B1);
    let snapshot = e.state().clone();
    assert_eq!(snapshot.votes, v(3, 2, 0));
    for mut target in targets(&e, &snapshot, 2) {
        assert_eq!(target.outcome(), None);
        assert!(matches!(target.phase(), Phase::Paused { .. }));
        assert_eq!(target.state().timer, stage(1));
        assert_eq!(target.state().blue.points, snapshot.blue.points);
        tk(&mut target, TkButton::Start);
        assert_eq!(target.phase(), Phase::Running);
        assert_eq!(target.state().timer, stage(1));
    }
}

#[test]
fn a_decided_result_comes_back_decided() {
    let mut e = eng(Mode::Tul, 2);
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::Start);
    for judge in 1..=3 {
        press(&mut e, judge, Side::Blue, TulButton::B1);
    }
    tk(&mut e, TkButton::Stop);
    let snapshot = e.state().clone();
    assert_eq!(snapshot.timer, stage(3));
    for mut target in targets(&e, &snapshot, 2) {
        assert_eq!(target.phase(), Phase::Finished);
        assert_eq!(target.outcome(), by_votes(Side::Red));
        assert_eq!(target.state(), &snapshot);
        assert_eq!(
            sounds(&tk(&mut target, TkButton::Stop)),
            vec![SoundCue::TulC]
        );
        assert_eq!(target.phase(), Phase::Setup);
    }
}

#[test]
fn a_tied_result_comes_back_waiting() {
    let mut e = at_stage_two(Mode::Tul);
    tk(&mut e, TkButton::Stop);
    let snapshot = e.state().clone();
    for mut target in targets(&e, &snapshot, 2) {
        assert_eq!(target.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        assert_eq!(target.outcome(), None);
        tk(&mut target, TkButton::Start);
        assert_eq!(target.state().timer, stage(1));
        assert_eq!(target.state().round, 3);
        assert_eq!(target.state().red.points, [100; 5]);
    }
}

#[test]
fn a_result_frame_shaped_as_the_device_sends_it_is_concluded() {
    // 04-tul-2 165.6, with its cells invented.
    let mut frame = BoutState::blank(Mode::Tul);
    frame.timer = stage(3);
    frame.red.points = [200, 200, 190, 200, 0];
    frame.blue.points = [198, 200, 192, 198, 0];
    frame.votes = v(2, 1, 2);
    let mut e = eng(Mode::Tul, 2);
    e.restore(frame.clone());
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
    assert_eq!(e.state().votes, frame.votes);
    frame.votes = v(0, 2, 3);
    let mut e = eng(Mode::Tul, 2);
    e.restore(frame);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.outcome(), by_votes(Side::Blue));
}

#[test]
fn a_cleared_frame_of_the_device_starts_from_ten() {
    // 04-tul-2 146.3 to 147.3: 0:00, every cell 00, the old votes still up; the first stage shows 64h.
    let mut frame = BoutState::blank(Mode::Tul);
    frame.votes = v(0, 5, 0);
    let mut e = eng(Mode::Tul, 2);
    e.restore(frame);
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(e.outcome(), None);
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&out), vec![SoundCue::TulD]);
    assert_eq!(e.state().timer, stage(1));
    assert_eq!(e.state().red.points, [100; 5]);
    assert_eq!(e.state().blue.points, [100; 5]);
    assert_eq!(e.state().votes, v(0, 5, 0));
    press(&mut e, 1, Side::Red, TulButton::B1);
    assert_eq!(e.state().red.points[0], 98);
}

#[test]
fn four_votes_stay_a_disqualification_at_any_stage() {
    for seconds in [0, 1, 2, 3] {
        let mut frame = eng(Mode::Tul, 2).state().clone();
        frame.timer = stage(seconds);
        frame.votes = v(0, 0, 4);
        let mut e = eng(Mode::Tul, 2);
        e.restore(frame);
        assert_eq!(e.phase(), Phase::Finished, "{seconds}");
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Blue,
                by: WinBy::Disqualification
            })
        );
    }
}

#[test]
fn the_second_stage_comes_back_from_the_seconds() {
    let mut e = eng(Mode::Tul, 2);
    tk(&mut e, TkButton::Start);
    tk(&mut e, TkButton::Start);
    press(&mut e, 1, Side::Red, TulButton::B1);
    let snapshot = e.state().clone();
    for mut target in targets(&e, &snapshot, 2) {
        assert_eq!(target.state().timer, stage(2));
        tk(&mut target, TkButton::Start);
        assert_eq!(target.phase(), Phase::Running);
        // The stage is the last of the meeting: Start clears this tul, the stage stays.
        let out = tk(&mut target, TkButton::Start);
        assert_eq!(sounds(&out), vec![SoundCue::TulD]);
        assert_eq!(target.state().timer, stage(2));
        assert_eq!(target.state().red.points, [100; 5]);
    }
}

// ---- traditional: the clock (05-trad) ----

fn tr() -> Engine {
    eng(Mode::TraditionalSparring, 1)
}

/// Start and let the stopwatch run to the limit.
fn time_out(e: &mut Engine) -> Vec<Output> {
    let mut out = tk(e, TkButton::Start);
    out.extend(run_for(e, u64::from(TRADITIONAL_MAX_SECONDS)));
    out
}

/// A run stopped by `Stop`.
fn perform(e: &mut Engine, seconds: u64) -> Vec<Output> {
    let mut out = tk(e, TkButton::Start);
    out.extend(run_for(e, seconds));
    out.extend(tk(e, TkButton::Stop));
    out
}

#[test]
fn the_stopwatch_counts_in_the_seconds_field_past_fifty_nine() {
    let mut e = tr();
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 59);
    assert_eq!(e.state().timer, time(0, 59));
    run_for(&mut e, 1);
    assert_eq!(e.state().timer, time(0, 60));
    run_for(&mut e, 14);
    assert_eq!(e.state().timer, time(0, 74));
    run_for(&mut e, 1);
    assert_eq!(e.state().timer, time(0, 75));
    run_for(&mut e, 10);
    assert_eq!(e.state().timer, time(0, 75));
}

#[test]
fn a_typed_timer_stays_in_the_seconds_field() {
    let mut e = tr();
    e.edit(Edit::Timer(time(0, 75))).unwrap();
    assert_eq!(e.state().timer, time(0, 75));
    for refused in [time(0, 76), time(1, 0), time(1, 15)] {
        assert_eq!(
            e.edit(Edit::Timer(refused)),
            Err(EditError::TimerAboveRoundLength(refused))
        );
    }
    assert_eq!(e.state().timer, time(0, 75));
}

#[test]
fn a_timer_typed_at_the_limit_stops_at_the_limit() {
    let mut e = tr();
    tk(&mut e, TkButton::Start);
    e.edit(Edit::Timer(time(0, 75))).unwrap();
    run_for(&mut e, 1);
    assert_eq!(e.state().timer, time(0, 75));
    assert_eq!(e.tul().unwrap().current.stopwatch, [75, 0]);
}

// ---- traditional: the cues (05-trad 22.5, 7.2, 250.5, 338.6) ----

#[test]
fn a_run_starts_with_its_own_cue() {
    let mut e = tr();
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&out), vec![SoundCue::TulA]);
    assert_eq!(e.state().votes, v(0, 5, 0));
    assert_eq!(e.state().timer, ClockTime::ZERO);
}

#[test]
fn stop_stops_the_run_with_its_own_cue() {
    let mut e = tr();
    let out = perform(&mut e, 60);
    assert_eq!(sounds(&out), vec![SoundCue::TulA, SoundCue::TulC]);
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(
        e.tul().unwrap().traditional,
        Some(TraditionalStage::BlueReady)
    );
    assert_eq!(e.tul().unwrap().current.stopwatch, [60, 0]);
    assert_eq!(e.state().red.points, [100; 5]);
}

#[test]
fn start_stops_the_run_the_same_way() {
    let mut e = tr();
    tk(&mut e, TkButton::Start);
    run_for(&mut e, 60);
    let out = tk(&mut e, TkButton::Start);
    assert_eq!(sounds(&out), vec![SoundCue::TulC]);
    assert_eq!(
        e.tul().unwrap().traditional,
        Some(TraditionalStage::BlueReady)
    );
}

#[test]
fn the_limit_has_its_own_cue() {
    let mut e = tr();
    let out = time_out(&mut e);
    assert_eq!(sounds(&out), vec![SoundCue::TulA, SoundCue::TulB]);
    assert_eq!(e.state().timer, time(0, 75));
}

#[test]
fn a_decision_adds_no_cue() {
    // A press decides.
    let mut e = tr();
    perform(&mut e, 60);
    let out = perform(&mut e, 59);
    assert_eq!(sounds(&out), vec![SoundCue::TulA, SoundCue::TulC]);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.outcome(), by_votes(Side::Red));

    // The limit decides.
    let mut e = tr();
    perform(&mut e, 60);
    let out = time_out(&mut e);
    assert_eq!(sounds(&out), vec![SoundCue::TulA, SoundCue::TulB]);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.outcome(), by_votes(Side::Red));
}

#[test]
fn a_tie_adds_no_cue() {
    let mut e = tr();
    perform(&mut e, 60);
    let out = perform(&mut e, 60);
    assert_eq!(sounds(&out), vec![SoundCue::TulA, SoundCue::TulC]);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));

    let mut e = tr();
    time_out(&mut e);
    let out = time_out(&mut e);
    assert_eq!(sounds(&out), vec![SoundCue::TulA, SoundCue::TulB]);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
}

// ---- traditional: out of time (05-trad 7.1, 101.8, 338.5) ----

#[test]
fn red_out_of_time_alone_shows_at_once_and_blue_still_runs() {
    let mut e = tr();
    time_out(&mut e);
    assert_eq!(e.state().red.points, [0; 5]);
    assert_eq!(e.state().blue.points, [100; 5]);
    assert_eq!(e.state().votes, v(0, 0, 5));
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(e.outcome(), None);

    tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.state().timer, ClockTime::ZERO);
    assert_eq!(e.state().votes, v(0, 0, 5));
    run_for(&mut e, 60);
    assert_eq!(e.phase(), Phase::Running);
    assert_eq!(e.outcome(), None);

    tk(&mut e, TkButton::Stop);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.outcome(), by_votes(Side::Blue));
    assert_eq!(e.state().votes, v(0, 0, 5));
}

#[test]
fn blue_out_of_time_alone_gets_zero_and_loses() {
    let mut e = tr();
    perform(&mut e, 60);
    time_out(&mut e);
    assert_eq!(e.state().red.points, [100; 5]);
    assert_eq!(e.state().blue.points, [0; 5]);
    assert_eq!(e.state().votes, v(5, 0, 0));
    assert_eq!(e.outcome(), by_votes(Side::Red));
}

#[test]
fn both_out_of_time_get_zero_and_tie() {
    let mut e = tr();
    time_out(&mut e);
    time_out(&mut e);
    assert_eq!(e.state().red.points, [0; 5]);
    assert_eq!(e.state().blue.points, [0; 5]);
    assert_eq!(e.state().votes, v(0, 5, 0));
    assert_eq!(e.outcome(), None);
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
    assert_eq!(e.tul().unwrap().current.time_zeroed, [true, true]);
}

#[test]
fn a_run_stopped_under_the_minute_gets_zero() {
    // 05-trad 250.5 to 251.4: stopped at 0:30, the team is at zero, the other keeps its cards.
    let mut e = tr();
    perform(&mut e, 30);
    assert_eq!(e.state().red.points, [0; 5]);
    assert_eq!(e.state().blue.points, [100; 5]);
    assert_eq!(e.state().votes, v(0, 0, 5));
}

// ---- traditional: Stop outside a run (05-trad 198.1) ----

#[test]
fn stop_with_no_run_clears_the_performance() {
    let mut e = tr();
    time_out(&mut e);
    let out = tk(&mut e, TkButton::Stop);
    assert_eq!(sounds(&out), vec![SoundCue::TulC]);
    assert_eq!(e.state().red.points, [100; 5]);
    assert_eq!(e.state().blue.points, [100; 5]);
    assert_eq!(e.state().votes, v(0, 5, 0));
    assert_eq!(e.state().timer, ClockTime::ZERO);
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(
        e.tul().unwrap().traditional,
        Some(TraditionalStage::RedReady)
    );
}

#[test]
fn stop_after_the_decision_is_a_new_bout() {
    let mut e = tr();
    perform(&mut e, 60);
    perform(&mut e, 59);
    let out = tk(&mut e, TkButton::Stop);
    assert_eq!(sounds(&out), vec![SoundCue::TulC]);
    assert_eq!(e.phase(), Phase::Setup);
    assert_eq!(e.outcome(), None);
    assert_eq!(e.state().red.points, [100; 5]);
}

#[test]
fn stop_or_start_on_a_tie_prepares_the_next_attempt() {
    for (button, cues) in [
        (TkButton::Stop, vec![SoundCue::TulC]),
        (TkButton::Start, vec![]),
    ] {
        let mut e = tr();
        time_out(&mut e);
        time_out(&mut e);
        let out = tk(&mut e, button);
        assert_eq!(sounds(&out), cues, "{button:?}");
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(
            e.tul().unwrap().traditional,
            Some(TraditionalStage::RedReady)
        );
        assert_eq!(e.tul().unwrap().memory.len(), 1);
    }
}

// ---- traditional: restore ----

#[test]
fn a_board_at_zero_on_both_sides_waits_for_the_redo() {
    let mut e = tr();
    time_out(&mut e);
    time_out(&mut e);
    let snapshot = e.state().clone();
    for target in targets(&e, &snapshot, 1) {
        assert_eq!(target.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        assert_eq!(target.outcome(), None);
        assert_eq!(
            target.tul().unwrap().traditional,
            Some(TraditionalStage::Done)
        );
    }
}

#[test]
fn a_zero_board_with_the_clock_running_is_not_concluded() {
    let mut frame = BoutState::blank(Mode::TraditionalSparring);
    frame.timer = time(0, 20);
    frame.votes = v(0, 5, 0);
    frame.flags.main_timer_running = true;
    let mut e = tr();
    e.restore(frame);
    assert_eq!(e.phase(), Phase::Ready);
    assert_eq!(
        e.tul().unwrap().traditional,
        Some(TraditionalStage::RedReady)
    );
}

#[test]
fn a_decided_board_cannot_say_blue_has_stopped_and_goes_back_to_red() {
    let mut e = tr();
    perform(&mut e, 60);
    perform(&mut e, 59);
    assert_eq!(e.phase(), Phase::Finished);
    let snapshot = e.state().clone();
    assert_eq!(snapshot.votes, v(5, 0, 0));
    for target in targets(&e, &snapshot, 1) {
        assert_eq!(target.phase(), Phase::Ready);
        assert_eq!(target.outcome(), None);
        assert_eq!(
            target.tul().unwrap().traditional,
            Some(TraditionalStage::RedReady)
        );
        assert_eq!(target.state().votes, snapshot.votes);
    }
}

#[test]
fn red_out_of_time_comes_back_not_concluded() {
    let mut e = tr();
    time_out(&mut e);
    let snapshot = e.state().clone();
    assert_eq!(snapshot.votes, v(0, 0, 5));
    for target in targets(&e, &snapshot, 1) {
        assert_eq!(target.phase(), Phase::Ready);
        assert_eq!(target.outcome(), None);
    }
}

#[test]
fn four_votes_stay_a_disqualification_in_traditional() {
    let mut frame = tr().state().clone();
    frame.votes = v(4, 0, 0);
    let mut e = tr();
    e.restore(frame);
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(
        e.outcome(),
        Some(Outcome {
            winner: Side::Red,
            by: WinBy::Disqualification
        })
    );
    assert_eq!(e.tul().unwrap().traditional, Some(TraditionalStage::Done));
}
