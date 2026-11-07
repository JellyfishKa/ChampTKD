//! Traditional sparring: two teams perform in turn, each against its own stopwatch, and the five
//! judges' sums decide (09-judging-rules 5.5).

use serde::{Deserialize, Serialize};

use crate::engine::{Awaiting, Edit, Engine, Phase, WinBy};
use crate::guesses::{
    TraditionalStopShape, TRADITIONAL_ABORT_SHAPE, TRADITIONAL_AUTOSTOP_CUE,
    TRADITIONAL_START_STOPS_RUN, TRADITIONAL_STOP_SHAPE,
};
use crate::input::{IgnoreReason, Output};
use crate::tul::{self, TulPerformance};
use crate::types::{BoutState, ClockTime, Mode, Side, SoundCue, TulLevel};

/// A stopwatch below this many whole seconds zeroes the team's score (T50 d-f, manual).
pub const TRADITIONAL_MIN_SECONDS: u16 = 60;
/// The stopwatch stops itself here (T50 d-f, manual). It counts in the seconds field past 59, the
/// minutes stay 0: 0:00 to 0:75 (05-trad).
pub const TRADITIONAL_MAX_SECONDS: u16 = 75;

/// Red always goes first, ответ заказчика: «всегда выступать красная команда первой». Each team has
/// its own run. `05-trad` 101.8 and 251.4, a run on a fresh board that zeroed Blue with Red untouched,
/// stay a device fact and no rule here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TraditionalStage {
    RedReady,
    RedRunning,
    BlueReady,
    BlueRunning,
    Done,
}

pub fn time_is_valid(seconds: u16) -> bool {
    (TRADITIONAL_MIN_SECONDS..=TRADITIONAL_MAX_SECONDS).contains(&seconds)
}

fn stage(e: &Engine) -> Option<TraditionalStage> {
    e.tul.as_ref()?.traditional
}

/// Whether a team's stopwatch is counting.
pub(crate) fn is_running(e: &Engine) -> bool {
    matches!(
        stage(e),
        Some(TraditionalStage::RedRunning | TraditionalStage::BlueRunning)
    )
}

/// A typed score after the votes: a side zeroed by time, or already lifted this way, may be typed in
/// a bout finished by votes and in the wait for another attempt, ответ заказчика: «Разрешить». Blue's
/// stop decides at once, so without this Blue could never be typed. The bout then decides again from
/// the current cards. A finish by disqualification or by the operator takes none.
pub(crate) fn redecides_on_typed_score(e: &Engine, edit: Edit) -> bool {
    let Edit::Points { side, .. } = edit else {
        return false;
    };
    let on_the_votes = e.phase == Phase::Awaiting(Awaiting::AnotherTul)
        || (e.phase == Phase::Finished && e.outcome.is_some_and(|o| o.by == WinBy::Votes));
    e.state.mode == Mode::TraditionalSparring
        && on_the_votes
        && e.tul
            .as_ref()
            .is_some_and(|run| run.current.out_of_time(side))
}

/// A wait reached by typing the side out of time level: the other side's cards stand, as they would
/// in a finished bout, so that it cannot decide on what the operator types next. A tie of two valid
/// runs has no such side and takes a typed cell as before.
pub(crate) fn refuses_valid_side_in_the_wait(e: &Engine, edit: Edit) -> bool {
    let Edit::Points { side, .. } = edit else {
        return false;
    };
    e.state.mode == Mode::TraditionalSparring
        && e.phase == Phase::Awaiting(Awaiting::AnotherTul)
        && e.tul.as_ref().is_some_and(|run| {
            !run.current.out_of_time(side) && run.current.out_of_time(side.other())
        })
}

/// `Start`: starts the team on the mat or stops its stopwatch. Anything else (a resume, a finished
/// bout) is left to the common handling.
pub(crate) fn on_start(e: &mut Engine, out: &mut Vec<Output>) -> Option<Result<(), IgnoreReason>> {
    let stage = stage(e)?;
    match (e.phase, stage) {
        // A round abort leaves a running stage in `Ready`: that team starts again.
        (
            Phase::Setup | Phase::Ready,
            TraditionalStage::RedReady | TraditionalStage::RedRunning,
        ) => start_run(e, Side::Red, out),
        (
            Phase::Setup | Phase::Ready,
            TraditionalStage::BlueReady | TraditionalStage::BlueRunning,
        ) => start_run(e, Side::Blue, out),
        (Phase::Running, TraditionalStage::RedRunning | TraditionalStage::BlueRunning)
            if TRADITIONAL_START_STOPS_RUN =>
        {
            stop_stopwatch(e, false, out);
        }
        (Phase::Running, _) => return Some(Err(IgnoreReason::NotInThisPhase)),
        _ => return None,
    }
    Some(Ok(()))
}

/// `Stop` during a run: the stopwatch stops (05-trad 195.9, 250.5).
pub(crate) fn stop_by_press(e: &mut Engine, out: &mut Vec<Output>) -> Result<(), IgnoreReason> {
    if !is_running(e) {
        return Err(IgnoreReason::NotInThisPhase);
    }
    stop_stopwatch(e, false, out);
    Ok(())
}

/// `Stop` with no run on: the performance starts over from Red's run (05-trad 198.1).
pub(crate) fn clear(e: &mut Engine) {
    if let Some(run) = e.tul.as_mut() {
        run.current = TulPerformance::new(run.current.number);
    }
    to_red_ready(e);
    tul::show_current(e);
}

/// One second on the running stopwatch; at the limit it stops itself.
pub(crate) fn on_second(e: &mut Engine, out: &mut Vec<Output>) {
    let seconds = e
        .state
        .timer
        .total_seconds()
        .saturating_add(1)
        .min(TRADITIONAL_MAX_SECONDS);
    e.state.timer = ClockTime {
        minutes: 0,
        seconds: seconds as u8,
    };
    if seconds >= TRADITIONAL_MAX_SECONDS {
        stop_stopwatch(e, true, out);
    }
}

/// The performance (or the bout) goes back to Red's start; scores are not touched here.
pub(crate) fn to_red_ready(e: &mut Engine) {
    if let Some(run) = e.tul.as_mut() {
        run.traditional = Some(TraditionalStage::RedReady);
    }
    e.state.timer = ClockTime::ZERO;
    e.state.flags.main_timer_running = false;
    e.phase = Phase::Ready;
}

/// 05-trad 22.5. The votes are live from here on, on the same board.
fn start_run(e: &mut Engine, side: Side, out: &mut Vec<Output>) {
    tul::run_clock(e);
    tul::votes_follow_the_board(e);
    out.push(Output::Sound(SoundCue::TulA));
    e.state.timer = ClockTime::ZERO;
    if let Some(run) = e.tul.as_mut() {
        run.level = TulLevel::One;
        run.traditional = Some(match side {
            Side::Red => TraditionalStage::RedRunning,
            Side::Blue => TraditionalStage::BlueRunning,
        });
    }
}

/// The clock a stopped run shows in `shape`, from the clock it ran to.
pub fn stopped_clock(shape: TraditionalStopShape, ran_to: ClockTime) -> ClockTime {
    match shape {
        TraditionalStopShape::ClockToZero => ClockTime::ZERO,
        TraditionalStopShape::KeepsSeconds => ran_to,
    }
}

/// The all-zero board at 0:00 a stop passes through before the cards stand (`05-trad` 196.011,
/// 250.602), part of `TraditionalStopShape::ClockToZero`.
pub fn passing_board(state: &BoutState) -> BoutState {
    let mut passing = state.clone();
    passing.timer = ClockTime::ZERO;
    passing.flags.main_timer_running = false;
    passing.red.points = [0; 5];
    passing.blue.points = [0; 5];
    passing
}

/// A round abort in a run: the team runs again, and the board takes `TRADITIONAL_ABORT_SHAPE`, which
/// the rules never read as the run's end. The cards stay.
pub(crate) fn abort(e: &mut Engine) {
    e.state.timer = stopped_clock(TRADITIONAL_ABORT_SHAPE, e.state.timer);
    e.state.flags.main_timer_running = false;
    e.phase = Phase::Ready;
}

/// The stopwatch stops, by a press or by itself at the limit. A team out of time gets 0 at once, and
/// both out of time tie and perform again (05-trad 7.1, 338.5). After Blue's stop the five judges
/// vote on the sums, with no cue of their own.
fn stop_stopwatch(e: &mut Engine, autostop: bool, out: &mut Vec<Output>) {
    let seconds = e.state.timer.total_seconds();
    let Some(run) = e.tul.as_mut() else {
        return;
    };
    let (side, next) = match run.traditional {
        Some(TraditionalStage::RedRunning) => (Side::Red, TraditionalStage::BlueReady),
        Some(TraditionalStage::BlueRunning) => (Side::Blue, TraditionalStage::Done),
        _ => return,
    };
    run.current.stopwatch[side.index()] = seconds;
    run.current.time_zeroed[side.index()] = autostop || !time_is_valid(seconds);
    run.traditional = Some(next);
    if !autostop {
        e.state.timer = stopped_clock(TRADITIONAL_STOP_SHAPE, e.state.timer);
    }
    e.state.flags.main_timer_running = false;
    if !autostop && TRADITIONAL_STOP_SHAPE == TraditionalStopShape::ClockToZero {
        out.push(Output::StateChanged(passing_board(&e.state)));
    }
    e.phase = Phase::Ready;
    tul::show_current(e);
    let cue = if autostop {
        TRADITIONAL_AUTOSTOP_CUE
    } else {
        Some(SoundCue::TulC)
    };
    out.extend(cue.map(Output::Sound));
    if next == TraditionalStage::Done {
        tul::conclude_on_sums(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::*;
    use crate::input::*;
    use crate::setup::*;
    use crate::test_support::{reason, tk};
    use crate::types::*;

    fn tr() -> Engine {
        Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring))
            .unwrap()
    }

    fn stage(e: &Engine) -> TraditionalStage {
        e.tul().unwrap().traditional.unwrap()
    }

    /// Advances `seconds` firmware seconds from now.
    fn run_for(e: &mut Engine, seconds: u64) -> Vec<Output> {
        e.advance(Ticks(e.now().0 + seconds * 100))
    }

    /// Start, `seconds`, Start: one team's whole run.
    fn perform(e: &mut Engine, seconds: u64) {
        tk(e, TkButton::Start);
        run_for(e, seconds);
        tk(e, TkButton::Start);
    }

    fn td(e: &mut Engine, judge: u8, performer: Side, button: TulButton) -> Vec<Output> {
        e.apply(Input::Judge {
            judge: JudgeId::new(judge).unwrap(),
            button: JudgeButton::Tul { performer, button },
        })
    }

    fn time(minutes: u8, seconds: u8) -> ClockTime {
        ClockTime { minutes, seconds }
    }

    fn votes(red: u8, draw: u8, blue: u8) -> Votes {
        Votes { red, draw, blue }
    }

    fn count_sound(out: &[Output], cue: SoundCue) -> usize {
        out.iter().filter(|o| **o == Output::Sound(cue)).count()
    }

    fn won(winner: Side) -> Option<Outcome> {
        Some(Outcome {
            winner,
            by: WinBy::Votes,
        })
    }

    #[test]
    fn red_goes_first_with_its_own_stopwatch() {
        let mut e = tr();
        assert_eq!(stage(&e), TraditionalStage::RedReady);
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(6_100));
        assert_eq!(e.state().timer, time(0, 61));
        tk(&mut e, TkButton::Start);
        assert_eq!(stage(&e), TraditionalStage::BlueReady);
        assert_eq!(e.tul().unwrap().current.stopwatch, [61, 0]);
        // The stop shape: the clock back at 0:00, the seconds kept in the stopwatch.
        assert_eq!(e.state().timer, ClockTime::ZERO);
        e.advance(Ticks(7_000));
        assert_eq!(e.state().timer, ClockTime::ZERO); // stopped
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        e.advance(Ticks(7_100));
        assert_eq!(e.state().timer, time(0, 1));
    }

    #[test]
    fn a_run_is_running_and_a_stop_is_ready() {
        let mut e = tr();
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(stage(&e), TraditionalStage::RedRunning);
        assert!(e.state().flags.main_timer_running);
        run_for(&mut e, 60);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Ready);
        assert!(!e.state().flags.main_timer_running);
    }

    #[test]
    fn a_fraction_of_a_second_does_not_count() {
        let mut e = tr();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(5_999)); // 59.99 s
        tk(&mut e, TkButton::Start);
        assert_eq!(e.tul().unwrap().current.stopwatch, [59, 0]);
        assert_eq!(e.tul().unwrap().current.time_zeroed, [true, false]);
    }

    #[test]
    fn the_next_stopwatch_does_not_inherit_the_fraction() {
        let mut e = tr();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(5_050)); // 50 ticks into a second when red stops
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 10); // idle between the runs
        tk(&mut e, TkButton::Start);
        let start = e.now().0;
        e.advance(Ticks(start + 99));
        assert_eq!(e.state().timer, ClockTime::ZERO);
        e.advance(Ticks(start + 100));
        assert_eq!(e.state().timer, time(0, 1));
    }

    #[test]
    fn under_sixty_seconds_zeroes_that_team_only() {
        let mut e = tr();
        perform(&mut e, 59);
        assert_eq!(e.state().red.points, [0; 5]);
        assert_eq!(e.state().blue.points, [100; 5]);
        assert_eq!(e.tul().unwrap().current.time_zeroed, [true, false]);
        // A deduction on the zeroed team changes nothing.
        td(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points, [0; 5]);
        td(&mut e, 1, Side::Blue, TulButton::B1);
        assert_eq!(e.state().blue.points, [98, 100, 100, 100, 100]);
    }

    #[test]
    fn exactly_sixty_and_seventy_four_are_valid() {
        for seconds in [60, 74] {
            let mut e = tr();
            perform(&mut e, seconds);
            assert_eq!(e.state().red.points, [100; 5], "{seconds} s");
            assert_eq!(e.tul().unwrap().current.time_zeroed, [false, false]);
        }
    }

    #[test]
    fn time_is_valid_from_sixty_to_seventy_five() {
        assert!(!time_is_valid(0));
        assert!(!time_is_valid(TRADITIONAL_MIN_SECONDS - 1));
        assert!(time_is_valid(TRADITIONAL_MIN_SECONDS));
        assert!(time_is_valid(TRADITIONAL_MAX_SECONDS));
        assert!(!time_is_valid(TRADITIONAL_MAX_SECONDS + 1));
    }

    #[test]
    fn system_stops_itself_at_seventy_five() {
        let mut e = tr();
        tk(&mut e, TkButton::Start);
        let out = e.advance(Ticks(7_500));
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().timer, time(0, 75));
        assert_eq!(stage(&e), TraditionalStage::BlueReady);
        assert_eq!(e.tul().unwrap().current.stopwatch, [75, 0]);
        assert!(!e.state().flags.main_timer_running);
        assert_eq!(e.state().red.points, [0; 5]);
        assert_eq!(count_sound(&out, SoundCue::TulB), 1);
        e.advance(Ticks(8_000));
        assert_eq!(e.state().timer, time(0, 75));
    }

    #[test]
    fn blue_also_stops_itself_and_is_zeroed_alone() {
        let mut e = tr();
        perform(&mut e, 60);
        tk(&mut e, TkButton::Start);
        let out = run_for(&mut e, 75);
        assert_eq!(e.state().timer, time(0, 75));
        assert_eq!(e.tul().unwrap().current.stopwatch, [60, 75]);
        assert_eq!(stage(&e), TraditionalStage::Done);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().blue.points, [0; 5]);
        assert_eq!(e.state().votes, votes(5, 0, 0));
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), won(Side::Red));
        // The automatic stop has its cue, the decision none.
        assert_eq!(count_sound(&out, SoundCue::TulB), 1);
        assert_eq!(count_sound(&out, SoundCue::Stop), 0);
    }

    #[test]
    fn two_levels_with_919_and_929() {
        let mut e = tr();
        let indicator = |e: &Engine| {
            e.state()
                .mode
                .level_indicator(e.tul().unwrap().level)
                .unwrap()
        };
        tk(&mut e, TkButton::Start);
        assert_eq!(indicator(&e), "919");
        tk(&mut e, TkButton::F4);
        assert_eq!(indicator(&e), "929");
        td(&mut e, 1, Side::Red, TulButton::B1); // level two: 0.5
        assert_eq!(e.state().red.points[0], 95);
        tk(&mut e, TkButton::F4);
        assert_eq!(indicator(&e), "919");
        td(&mut e, 2, Side::Red, TulButton::B1); // level one: 0.2
        assert_eq!(e.state().red.points[1], 98);
        // The next team starts on level one again.
        tk(&mut e, TkButton::F4);
        assert_eq!(indicator(&e), "929");
        run_for(&mut e, 60);
        tk(&mut e, TkButton::Start);
        assert_eq!(indicator(&e), "929");
        tk(&mut e, TkButton::Start);
        assert_eq!(indicator(&e), "919");
    }

    #[test]
    fn winner_by_votes_over_five_judges() {
        let mut e = tr();
        perform(&mut e, 60);
        tk(&mut e, TkButton::Start);
        td(&mut e, 1, Side::Blue, TulButton::B1);
        td(&mut e, 2, Side::Blue, TulButton::B1);
        run_for(&mut e, 60);
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(e.state().votes, votes(2, 3, 0));
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), won(Side::Red));
        assert_eq!(count_sound(&out, SoundCue::TulC), 1);
        assert_eq!(count_sound(&out, SoundCue::Stop), 0);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().blue.points, [98, 98, 100, 100, 100]);
    }

    #[test]
    fn both_zeroed_is_a_tie_and_they_perform_again() {
        let mut e = tr();
        perform(&mut e, 30);
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 30);
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().votes, votes(0, 5, 0));
        assert_eq!(count_sound(&out, SoundCue::TulC), 1);
        assert_eq!(count_sound(&out, SoundCue::Stop), 0);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(stage(&e), TraditionalStage::RedReady);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().blue.points, [100; 5]);
        assert_eq!(e.state().votes, votes(0, 0, 0));
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert!(!e.state().flags.main_timer_running);
        assert_eq!(e.tul().unwrap().memory.len(), 1);
        assert_eq!(e.tul().unwrap().current.stopwatch, [0, 0]);
    }

    #[test]
    fn the_second_performance_decides_alone() {
        let mut e = tr();
        perform(&mut e, 30);
        perform(&mut e, 30);
        tk(&mut e, TkButton::Start);
        perform(&mut e, 60);
        perform(&mut e, 59);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), won(Side::Red));
        assert_eq!(e.state().votes, votes(5, 0, 0));
        assert_eq!(e.state().red.points, [100; 5]);
    }

    #[test]
    fn tuls_per_meeting_is_ignored() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::TraditionalSparring)
            .with_tuls(2);
        let mut e = Engine::new(setup).unwrap();
        perform(&mut e, 60);
        perform(&mut e, 59);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), won(Side::Red));
    }

    #[test]
    fn stop_clears_scores_and_stopwatches() {
        let mut e = tr();
        perform(&mut e, 59);
        td(&mut e, 1, Side::Blue, TulButton::B1);
        tk(&mut e, TkButton::Stop);
        assert_eq!(stage(&e), TraditionalStage::RedReady);
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().blue.points, [100; 5]);
        assert_eq!(e.tul().unwrap().current.stopwatch, [0, 0]);
        assert_eq!(e.tul().unwrap().current.time_zeroed, [false, false]);
        assert_eq!(e.state().timer, ClockTime::ZERO);
    }

    #[test]
    fn stop_keeps_the_memory() {
        let mut e = tr();
        perform(&mut e, 30);
        perform(&mut e, 30);
        tk(&mut e, TkButton::Start);
        perform(&mut e, 60);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.tul().unwrap().memory.len(), 1);
        assert_eq!(e.state().round, 2);
        assert_eq!(stage(&e), TraditionalStage::RedReady);
    }

    #[test]
    fn stop_in_a_run_stops_the_stopwatch() {
        let mut e = tr();
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 10);
        let out = tk(&mut e, TkButton::Stop);
        assert_eq!(count_sound(&out, SoundCue::TulC), 1);
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(stage(&e), TraditionalStage::BlueReady);
        assert!(!e.state().flags.main_timer_running);
        assert_eq!(e.state().timer, ClockTime::ZERO, "TRADITIONAL_STOP_SHAPE");
        assert_eq!(e.tul().unwrap().current.stopwatch, [10, 0]);
        run_for(&mut e, 10);
        assert_eq!(e.state().timer, ClockTime::ZERO);
    }

    #[test]
    fn stop_in_finished_begins_a_new_bout() {
        let mut e = tr();
        perform(&mut e, 60);
        perform(&mut e, 59);
        assert_eq!(e.phase(), Phase::Finished);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Setup);
        assert_eq!(e.outcome(), None);
        assert_eq!(stage(&e), TraditionalStage::RedReady);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().votes, votes(0, 0, 0));
        assert!(e.tul().unwrap().memory.is_empty());
    }

    #[test]
    fn start_in_finished_begins_a_new_bout() {
        let mut e = tr();
        perform(&mut e, 60);
        perform(&mut e, 59);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Setup);
        assert_eq!(stage(&e), TraditionalStage::RedReady);
    }

    #[test]
    fn pause_freezes_the_stopwatch() {
        let mut e = tr();
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 30);
        tk(&mut e, TkButton::Pause);
        assert!(matches!(e.phase(), Phase::Paused { .. }));
        run_for(&mut e, 100);
        assert_eq!(e.state().timer, time(0, 30));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(stage(&e), TraditionalStage::RedRunning);
        run_for(&mut e, 30);
        assert_eq!(e.state().timer, time(0, 60));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.tul().unwrap().current.time_zeroed, [false, false]);
        assert_eq!(e.tul().unwrap().current.stopwatch, [60, 0]);
    }

    #[test]
    fn judges_press_for_both_sides_at_any_time() {
        let mut e = tr();
        let out = td(&mut e, 1, Side::Blue, TulButton::B1);
        assert!(!out.iter().any(|o| matches!(o, Output::Ignored { .. })));
        tk(&mut e, TkButton::Start);
        td(&mut e, 2, Side::Blue, TulButton::B1);
        run_for(&mut e, 60);
        tk(&mut e, TkButton::Start);
        td(&mut e, 3, Side::Red, TulButton::B1);
        assert_eq!(e.state().blue.points, [98, 98, 100, 100, 100]);
        assert_eq!(e.state().red.points, [100, 100, 98, 100, 100]);
    }

    #[test]
    fn a_zeroed_team_stays_zero_for_the_rest_of_the_performance() {
        let mut e = tr();
        perform(&mut e, 59);
        tk(&mut e, TkButton::Start);
        td(&mut e, 4, Side::Red, TulButton::B2);
        run_for(&mut e, 60);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().red.points, [0; 5]);
    }

    #[test]
    fn doctor_and_equipment_are_not_in_this_mode() {
        let mut e = tr();
        tk(&mut e, TkButton::Start);
        for button in [TkButton::Doctor, TkButton::Equipment] {
            assert_eq!(reason(&tk(&mut e, button)), IgnoreReason::NotInThisMode);
        }
        assert_eq!(e.phase(), Phase::Running);
    }

    #[test]
    fn round_abort_lets_the_team_start_again() {
        let mut e = tr();
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 20);
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.phase(), Phase::Ready);
        assert!(!e.state().flags.main_timer_running);
        // `TRADITIONAL_ABORT_SHAPE`: the seconds stand, which no rule reads as the run's end.
        assert_eq!(e.state().timer, time(0, 20));
        perform(&mut e, 60);
        assert_eq!(stage(&e), TraditionalStage::BlueReady);
        assert_eq!(e.state().red.points, [100; 5]);
    }

    #[test]
    fn a_stop_and_an_abort_take_the_two_shapes() {
        use crate::guesses::TraditionalStopShape::{ClockToZero, KeepsSeconds};
        let ran_to = time(0, 65);
        assert_eq!(stopped_clock(ClockToZero, ran_to), ClockTime::ZERO);
        assert_eq!(stopped_clock(KeepsSeconds, ran_to), ran_to);
        for shape in [ClockToZero, KeepsSeconds] {
            assert_ne!(
                stopped_clock(shape, ran_to),
                stopped_clock(shape.other(), ran_to)
            );
        }
        assert_eq!(TRADITIONAL_ABORT_SHAPE, TRADITIONAL_STOP_SHAPE.other());
    }

    #[test]
    fn restore_waits_for_reds_run_and_keeps_a_zeroed_board_zero() {
        let mut e = tr();
        perform(&mut e, 59);
        let snapshot = e.state().clone();
        assert_eq!(snapshot.timer, ClockTime::ZERO);
        for mut target in [e, tr()] {
            target.restore(snapshot.clone());
            assert_eq!(target.phase(), Phase::Ready);
            assert_eq!(stage(&target), TraditionalStage::RedReady);
            assert_eq!(target.state().timer, ClockTime::ZERO);
            assert_eq!(target.state().red.points, [0; 5]);
            perform(&mut target, 60);
            assert_eq!(stage(&target), TraditionalStage::BlueReady);
            assert_eq!(target.state().red.points, [0; 5]);
            assert_eq!(target.state().blue.points, [100; 5]);
        }
    }

    #[test]
    fn a_restored_decision_goes_back_to_red_and_a_tie_awaits() {
        let mut won_bout = tr();
        perform(&mut won_bout, 60);
        perform(&mut won_bout, 59);
        let mut tied = tr();
        perform(&mut tied, 30);
        perform(&mut tied, 30);
        let cases = [
            (won_bout, Phase::Ready, TraditionalStage::RedReady),
            (
                tied,
                Phase::Awaiting(Awaiting::AnotherTul),
                TraditionalStage::Done,
            ),
        ];
        for (e, phase, expected) in cases {
            let snapshot = e.state().clone();
            for mut target in [e.clone(), tr()] {
                target.restore(snapshot.clone());
                assert_eq!(target.phase(), phase);
                assert_eq!(target.outcome(), None);
                assert_eq!(stage(&target), expected);
                assert_eq!(target.state().timer, snapshot.timer);
            }
        }
    }

    #[test]
    fn restored_tie_performs_again_from_red() {
        let mut e = tr();
        perform(&mut e, 30);
        perform(&mut e, 30);
        let snapshot = e.state().clone();
        let mut fresh = tr();
        fresh.restore(snapshot);
        tk(&mut fresh, TkButton::Start);
        assert_eq!(fresh.phase(), Phase::Ready);
        assert_eq!(stage(&fresh), TraditionalStage::RedReady);
        perform(&mut fresh, 60);
        perform(&mut fresh, 59);
        assert_eq!(fresh.outcome(), won(Side::Red));
    }

    #[test]
    fn the_stage_survives_a_serde_round_trip() {
        let mut e = tr();
        tk(&mut e, TkButton::Start);
        let json = serde_json::to_string(&e).unwrap();
        let back: Engine = serde_json::from_str(&json).unwrap();
        assert_eq!(back, e);
        assert_eq!(stage(&back), TraditionalStage::RedRunning);
    }

    /// Start and let the stopwatch run to the limit: the team is out of time.
    fn time_out(e: &mut Engine) -> Vec<Output> {
        tk(e, TkButton::Start);
        run_for(e, u64::from(TRADITIONAL_MAX_SECONDS))
    }

    #[test]
    fn both_out_of_time_get_zero_and_redo() {
        let mut e = tr();
        time_out(&mut e);
        let out = time_out(&mut e);
        assert_eq!(e.state().red.points, [0; 5]);
        assert_eq!(e.state().blue.points, [0; 5]);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        assert_eq!(e.state().votes, votes(0, 5, 0));
        assert_eq!(count_sound(&out, SoundCue::TulB), 1);
        assert_eq!(count_sound(&out, SoundCue::Stop), 0);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(stage(&e), TraditionalStage::RedReady);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().blue.points, [100; 5]);
        assert_eq!(e.tul().unwrap().memory.len(), 1);
        assert_eq!(e.tul().unwrap().current.time_zeroed, [false, false]);
    }

    #[test]
    fn redo_repeats_until_a_winner() {
        let mut e = tr();
        for attempt in 1..=2 {
            time_out(&mut e);
            time_out(&mut e);
            assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
            assert_eq!(e.outcome(), None, "attempt {attempt}");
            tk(&mut e, TkButton::Start);
        }
        assert_eq!(e.state().round, 3);
        assert_eq!(e.tul().unwrap().memory.len(), 2);
        perform(&mut e, 60);
        tk(&mut e, TkButton::Start);
        td(&mut e, 1, Side::Blue, TulButton::B1);
        td(&mut e, 2, Side::Blue, TulButton::B1);
        run_for(&mut e, 60);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), won(Side::Red));
        assert_eq!(e.state().votes, votes(2, 3, 0));
    }

    #[test]
    fn one_team_out_of_time_still_decides_at_once() {
        let mut e = tr();
        perform(&mut e, 60);
        time_out(&mut e);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), won(Side::Red));
        assert_eq!(e.state().blue.points, [0; 5]);
        assert_eq!(e.state().red.points, [100; 5]);

        let mut e = tr();
        time_out(&mut e);
        perform(&mut e, 60);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), won(Side::Blue));
        assert_eq!(e.state().red.points, [0; 5]);
        assert_eq!(e.state().blue.points, [100; 5]);
    }

    #[test]
    fn typed_red_then_blue_out_of_time_is_not_a_redo() {
        let mut e = tr();
        time_out(&mut e);
        for judge in JudgeId::ALL {
            e.edit(Edit::Points {
                side: Side::Red,
                judge,
                value: 100,
            })
            .unwrap();
        }
        assert_eq!(e.state().red.points, [100; 5]);
        time_out(&mut e);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), won(Side::Red));
        assert_eq!(e.state().votes, votes(5, 0, 0));
        assert_eq!(e.state().blue.points, [0; 5]);
    }

    /// The Awaiting frame after both teams ran out of time.
    fn double_time_out() -> Engine {
        let mut e = tr();
        time_out(&mut e);
        time_out(&mut e);
        e
    }

    /// A snapshot goes to the engine it came from and to a new one.
    fn restore_targets(e: &Engine, snapshot: &BoutState) -> [Engine; 2] {
        let mut same = e.clone();
        same.restore(snapshot.clone());
        let mut fresh = tr();
        fresh.restore(snapshot.clone());
        [same, fresh]
    }

    #[test]
    fn restore_at_the_redo_wait() {
        let e = double_time_out();
        let snapshot = e.state().clone();
        assert_eq!(snapshot.votes, votes(0, 5, 0));
        assert_eq!(snapshot.red.points, [0; 5]);
        for mut target in restore_targets(&e, &snapshot) {
            assert_eq!(target.phase(), Phase::Awaiting(Awaiting::AnotherTul));
            assert_eq!(target.outcome(), None);
            tk(&mut target, TkButton::Start);
            assert_eq!(target.phase(), Phase::Ready);
            assert_eq!(stage(&target), TraditionalStage::RedReady);
            assert_eq!(target.state().round, 2);
            assert_eq!(target.state().red.points, [100; 5]);
            assert_eq!(target.state().blue.points, [100; 5]);
        }
    }

    #[test]
    fn restore_during_a_redo_run() {
        let mut e = double_time_out();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 10);
        let snapshot = e.state().clone();
        assert_eq!(snapshot.round, 2);
        for mut target in restore_targets(&e, &snapshot) {
            assert_eq!(stage(&target), TraditionalStage::RedReady);
            assert_eq!(target.phase(), Phase::Ready);
            assert_eq!(target.state().round, 2);
            assert_eq!(target.state().red.points, snapshot.red.points);
            assert_eq!(target.state().blue.points, snapshot.blue.points);
            time_out(&mut target);
            time_out(&mut target);
            assert_eq!(target.phase(), Phase::Awaiting(Awaiting::AnotherTul));
            assert_eq!(target.outcome(), None);
            tk(&mut target, TkButton::Start);
            assert_eq!(target.state().round, 3);
        }
    }

    #[test]
    fn restore_after_red_timed_out_in_a_redo() {
        let mut e = double_time_out();
        tk(&mut e, TkButton::Start);
        time_out(&mut e);
        assert_eq!(stage(&e), TraditionalStage::BlueReady);
        let snapshot = e.state().clone();
        assert_eq!(snapshot.round, 2);
        assert_eq!(snapshot.red.points, [0; 5]);
        assert_eq!(snapshot.blue.points, [100; 5]);
        for mut target in restore_targets(&e, &snapshot) {
            // The snapshot holds no stage: Red's run is repeated, its cards stay 0.
            assert_eq!(stage(&target), TraditionalStage::RedReady);
            assert_eq!(target.state().round, 2);
            assert_eq!(target.state().red.points, [0; 5]);
            assert_eq!(target.state().blue.points, [100; 5]);
            perform(&mut target, 60);
            assert_eq!(target.state().red.points, [0; 5]);
            time_out(&mut target);
            // Blue's zero against Red's carried zero: a tie, a further redo, no winner.
            assert_eq!(target.outcome(), None);
            assert_eq!(target.phase(), Phase::Awaiting(Awaiting::AnotherTul));
            assert_eq!(target.state().votes, votes(0, 5, 0));
            tk(&mut target, TkButton::Start);
            assert_eq!(target.state().round, 3);
            assert_eq!(stage(&target), TraditionalStage::RedReady);
        }
    }
}
