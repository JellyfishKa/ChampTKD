//! Ticks, countdowns and round ends.

use crate::decision::{self, FIRST_TECHNICAL_ROUND_NUMBERS};
use crate::engine::{Awaiting, Engine, ExtraTimerKind, PauseCause, Phase, Resume};
use crate::guesses::{FIRST_TECHNICAL_ROUND_TOGGLE_TICKS, ROUND_END_CUE, TIMED_WIN_END_CUE};
use crate::input::Output;
use crate::team;
use crate::traditional;
use crate::types::{ClockTime, Mode, RoundKind, SoundCue, TICKS_PER_SECOND};

/// True when `tick()` would only increment `e.now` without mutating any timer, state, or output.
pub(crate) fn is_quiescent(e: &Engine) -> bool {
    if e.phase == Phase::Break || is_counting(e) {
        return false;
    }
    match e.phase {
        Phase::Awaiting(Awaiting::ExtraRound) => e.extra_round_zero_ticks.is_none(),
        Phase::Awaiting(Awaiting::FirstTechnical) if e.state.mode == Mode::Sparring => false,
        Phase::Running | Phase::Ready if e.state.round_kind == RoundKind::FirstTechnical => false,
        _ => true,
    }
}

/// One firmware tick. Does nothing but move `now` unless a timer is running (ruling T3a).
pub(crate) fn tick(e: &mut Engine, out: &mut Vec<Output>) {
    e.now.0 += 1;
    if e.phase == Phase::Break && e.break_left == 0 {
        // A break with nothing left (zero-length, or typed to 0:00) has already ended.
        end_break(e);
        return;
    }
    tick_extra_time_waits(e);
    if !is_counting(e) {
        return;
    }
    e.sub_second += 1;
    if u64::from(e.sub_second) < TICKS_PER_SECOND {
        return;
    }
    e.sub_second = 0;
    match e.phase {
        Phase::Running if e.state.mode == Mode::TraditionalSparring => {
            traditional::on_second(e, out)
        }
        Phase::Running => round_second(e, out),
        Phase::Break => break_second(e),
        Phase::Paused {
            cause: PauseCause::Extra(kind),
            resume_to,
        } => extra_second(e, kind, resume_to, out),
        _ => {}
    }
}

/// What counts in ticks around extra time: the zeroing of the board in the wait for the extra round,
/// the alternating number of the wait for the first technical (personal sparring), and the press
/// windows of a first-technical round, also while it stands in `Ready`.
fn tick_extra_time_waits(e: &mut Engine) {
    match e.phase {
        Phase::Awaiting(Awaiting::ExtraRound) => {
            if let Some(left) = e.extra_round_zero_ticks {
                let left = left.saturating_sub(1);
                e.extra_round_zero_ticks = (left > 0).then_some(left);
                if left == 0 {
                    decision::zero_board_in_the_wait(e);
                }
            }
        }
        Phase::Awaiting(Awaiting::FirstTechnical) if e.state.mode == Mode::Sparring => {
            toggle_first_technical_round(e)
        }
        Phase::Running | Phase::Ready if e.state.round_kind == RoundKind::FirstTechnical => {
            decision::tick_first_technical_windows(e)
        }
        _ => {}
    }
}

/// The board alternates the two round numbers while the first technical action waits.
fn toggle_first_technical_round(e: &mut Engine) {
    e.round_toggle_ticks += 1;
    if e.round_toggle_ticks >= FIRST_TECHNICAL_ROUND_TOGGLE_TICKS {
        e.round_toggle_ticks = 0;
        let [nine, zero] = FIRST_TECHNICAL_ROUND_NUMBERS;
        e.state.round = if e.state.round == nine { zero } else { nine };
    }
}

/// Whether a timer runs. A countdown stops at 0:00 and never runs in tul-like modes (ruling T3b),
/// except the count-up of a traditional team's stopwatch; a first-technical round has no clock.
fn is_counting(e: &Engine) -> bool {
    match e.phase {
        Phase::Running if e.state.mode == Mode::TraditionalSparring => traditional::is_running(e),
        Phase::Running => {
            !e.state.mode.is_tul_like()
                && e.state.round_kind != RoundKind::FirstTechnical
                && e.state.timer != ClockTime::ZERO
        }
        Phase::Break => true,
        Phase::Paused {
            cause: PauseCause::Extra(_),
            ..
        } => true,
        _ => false,
    }
}

fn round_second(e: &mut Engine, out: &mut Vec<Output>) {
    let left = e.state.timer.total_seconds().saturating_sub(1);
    e.state.timer = ClockTime::from_seconds(left);
    if left == 0 {
        end_round(e, out);
    }
}

fn break_second(e: &mut Engine) {
    e.break_left = e.break_left.saturating_sub(1);
    if e.break_left == 0 {
        end_break(e);
    }
}

fn extra_second(e: &mut Engine, kind: ExtraTimerKind, resume_to: Resume, out: &mut Vec<Output>) {
    let cue = match kind {
        ExtraTimerKind::Rule(..) => return rule_second(e, resume_to, out),
        ExtraTimerKind::Doctor => SoundCue::DoctorEnd,
        ExtraTimerKind::Equipment => SoundCue::EquipmentEnd,
        ExtraTimerKind::TechPause => SoundCue::TechPauseEnd,
    };
    let Some((_, remaining)) = e.extra.as_mut() else {
        return;
    };
    *remaining = remaining.saturating_sub(1);
    match *remaining {
        1 => out.push(Output::Sound(cue)), // 07-firmware-analysis 4.5: the cue is sent at 0:01
        0 => extra_expired(e, resume_to),
        _ => {}
    }
}

/// No cue is known for rule timers. The chair decides on expiry, so the bout does not end here.
fn rule_second(e: &mut Engine, resume_to: Resume, out: &mut Vec<Output>) {
    let expired = e.rule_clock.on_second();
    e.extra = e
        .rule_clock
        .active()
        .map(|(kind, side, remaining)| (ExtraTimerKind::Rule(kind, side), remaining));
    if let Some((kind, side)) = expired {
        out.push(Output::RuleTimerExpired { kind, side });
        extra_expired(e, resume_to);
    }
}

fn extra_expired(e: &mut Engine, resume_to: Resume) {
    e.extra = None;
    e.state.flags.extra_timer_running = false;
    e.phase = Phase::Paused {
        cause: PauseCause::Button,
        resume_to,
    };
}

/// The main timer reached 0.
pub(crate) fn end_round(e: &mut Engine, out: &mut Vec<Output>) {
    if e.state.mode == Mode::TeamSparring {
        return team::end_of_fight(e, out);
    }
    if e.outcome.is_some() {
        // A loss by penalties decided earlier: the time only closes it (03-sparring-5).
        e.state.flags.main_timer_running = false;
        e.phase = Phase::Finished;
        out.extend(TIMED_WIN_END_CUE.map(Output::Sound));
        return;
    }
    if e.state.round_kind == RoundKind::Regular && e.state.round < e.setup.rounds {
        out.extend(ROUND_END_CUE.map(Output::Sound));
        to_break(e);
        return;
    }
    let cue = if decision::decide(decision::votes(&e.state)).is_some() {
        TIMED_WIN_END_CUE
    } else {
        ROUND_END_CUE
    };
    out.extend(cue.map(Output::Sound));
    decision::end_of_last_round(e);
}

/// The round is over and more follow. The board shows 0:00 and the same round; the countdown is
/// private (03-sparring-2 198.4 to 204.9).
pub(crate) fn to_break(e: &mut Engine) {
    e.state.timer = ClockTime::ZERO;
    e.break_left = e.setup.break_seconds;
    e.state.flags.in_break = true;
    e.state.flags.main_timer_running = true;
    e.sub_second = 0;
    e.phase = Phase::Break;
}

/// A break is over: the next round's number, waiting for `Start`, and in a team match the next two
/// fighters' clear cards. A tul-like board reaches a break only through a restored snapshot and counts
/// its tuls, not its breaks.
pub(crate) fn end_break(e: &mut Engine) {
    if !e.state.mode.is_tul_like() {
        e.state.round = e.state.round.saturating_add(1);
    }
    if e.state.mode == Mode::TeamSparring {
        team::clear_fighters(e);
    }
    e.break_left = 0;
    to_ready(e);
}

/// Ends a break or an aborted round: wait for `Start` with the round length on the board.
pub(crate) fn to_ready(e: &mut Engine) {
    e.state.timer = e.round_length();
    e.state.flags.in_break = false;
    e.state.flags.main_timer_running = false;
    e.phase = Phase::Ready;
}

#[cfg(test)]
mod tests {
    use crate::engine::*;
    use crate::guesses::{ROUND_END_CUE, ROUND_START_CUE, START_SKIPS_BREAK};
    use crate::input::*;
    use crate::rule_timers::RuleTimerKind;
    use crate::setup::*;
    use crate::test_support::{eng, pt, reason, tk};
    use crate::types::*;

    fn time(minutes: u8, seconds: u8) -> ClockTime {
        ClockTime { minutes, seconds }
    }

    fn after(e: &Engine, dt: u64) -> Ticks {
        Ticks(e.now().0 + dt)
    }

    fn paused_button(resume_to: Resume) -> Phase {
        Phase::Paused {
            cause: PauseCause::Button,
            resume_to,
        }
    }

    fn count_sound(out: &[Output], cue: SoundCue) -> usize {
        out.iter().filter(|o| **o == Output::Sound(cue)).count()
    }

    fn count_state_changes(out: &[Output]) -> usize {
        out.iter()
            .filter(|o| matches!(o, Output::StateChanged(_)))
            .count()
    }

    fn mode_engine(mode: Mode) -> Engine {
        Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(mode)).unwrap()
    }

    fn team_engine() -> Engine {
        Engine::new(BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring))
            .unwrap()
    }

    // ---- new engine ----

    #[test]
    fn new_engine_is_in_setup_with_round_length_on_the_board() {
        let e = eng();
        assert_eq!(e.phase(), Phase::Setup);
        assert_eq!(e.state().timer, time(2, 0));
        assert_eq!(e.outcome(), None);
        assert_eq!(e.now(), Ticks(0));
        assert_eq!(e.extra_timer(), None);
        assert_eq!(e.setup(), &BoutSetup::sparring(ROUND_PRESETS[0]));
    }

    #[test]
    fn new_engine_shows_zero_in_tul_like_modes() {
        assert_eq!(mode_engine(Mode::Tul).state().timer, ClockTime::ZERO);
        assert_eq!(mode_engine(Mode::TeamTul).state().timer, ClockTime::ZERO);
        assert_eq!(
            mode_engine(Mode::TraditionalSparring).state().timer,
            ClockTime::ZERO
        );
    }

    #[test]
    fn new_engine_rejects_invalid_setup() {
        let mut s = BoutSetup::sparring(ROUND_PRESETS[0]);
        s.rounds = 10;
        assert_eq!(Engine::new(s), Err(SetupError::RoundsOutOfRange(10)));
    }

    // ---- start, pause, countdown ----

    #[test]
    fn start_runs_and_counts_down() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert!(e.state().flags.main_timer_running);
        e.advance(Ticks(100));
        assert_eq!(e.state().timer, time(1, 59));
        e.advance(Ticks(150));
        assert_eq!(e.state().timer, time(1, 59)); // half-second: no change
    }

    #[test]
    fn start_sends_the_round_start_cue() {
        let mut e = eng();
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(count_sound(&out, ROUND_START_CUE.unwrap()), 1);
    }

    #[test]
    fn start_while_running_is_ignored_in_sparring_modes() {
        for mut e in [eng(), team_engine()] {
            tk(&mut e, TkButton::Start);
            assert_eq!(
                reason(&tk(&mut e, TkButton::Start)),
                IgnoreReason::NotInThisPhase
            );
            assert_eq!(e.phase(), Phase::Running);
        }
    }

    #[test]
    fn pause_freezes_and_start_resumes() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(500));
        tk(&mut e, TkButton::Pause);
        assert_eq!(e.phase(), paused_button(Resume::Round));
        assert!(!e.state().flags.main_timer_running);
        e.advance(after(&e, 1000));
        assert_eq!(e.state().timer, time(1, 55));
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert!(e.state().flags.main_timer_running);
        assert_eq!(count_sound(&out, ROUND_START_CUE.unwrap()), 0);
        e.advance(Ticks(1600));
        assert_eq!(e.state().timer, time(1, 54));
    }

    #[test]
    fn pause_in_break_and_elsewhere() {
        let mut e = eng();
        assert_eq!(
            reason(&tk(&mut e, TkButton::Pause)),
            IgnoreReason::NotInThisPhase
        );
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        tk(&mut e, TkButton::Pause);
        assert_eq!(e.phase(), paused_button(Resume::Break));
        assert!(!e.state().flags.main_timer_running);
        assert!(e.state().flags.in_break);
        assert_eq!(
            reason(&tk(&mut e, TkButton::Pause)),
            IgnoreReason::NotInThisPhase
        );
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Break);
        assert!(e.state().flags.main_timer_running);
    }

    #[test]
    fn personal_sparring_has_no_last_seconds_cue() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        let out = e.advance(Ticks(120 * 100));
        assert_eq!(count_sound(&out, SoundCue::LastSeconds), 0);
    }

    // ---- round end, break ----

    #[test]
    fn round_end_goes_to_break_then_ready() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        let out = e.advance(Ticks(12_000));
        assert_eq!(count_sound(&out, ROUND_END_CUE.unwrap()), 1);
        assert_eq!(count_sound(&out, SoundCue::Stop), 0);
        assert_eq!(e.phase(), Phase::Break);
        assert_eq!(e.state().round, 1);
        assert!(e.state().flags.in_break);
        assert!(e.state().flags.main_timer_running);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert_eq!(e.break_remaining(), 60);
        e.advance(Ticks(18_000));
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().timer, time(2, 0));
        assert!(!e.state().flags.in_break);
        assert!(!e.state().flags.main_timer_running);
    }

    #[test]
    fn last_round_end_without_points_awaits_the_extra_round() {
        let mut e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap(); // 1:00 x 1
        tk(&mut e, TkButton::Start);
        let out = e.advance(Ticks(6_000));
        assert_eq!(count_sound(&out, ROUND_END_CUE.unwrap()), 1);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().round, 1);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert!(!e.state().flags.main_timer_running);
        assert!(!e.state().flags.in_break);
    }

    #[test]
    fn zero_length_break_does_not_hang() {
        let mut setup = BoutSetup::sparring(ROUND_PRESETS[0]);
        setup.break_seconds = 0;
        let mut e = Engine::new(setup).unwrap();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_001));
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().timer, time(2, 0));
        assert!(!e.state().flags.in_break);
    }

    #[test]
    fn start_in_break_starts_next_round() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(
            e.phase(),
            if START_SKIPS_BREAK {
                Phase::Running
            } else {
                Phase::Break
            }
        );
        assert_eq!(e.state().timer, time(2, 0));
        assert!(!e.state().flags.in_break);
        assert!(e.state().flags.main_timer_running);
        assert_eq!(count_sound(&out, ROUND_START_CUE.unwrap()), 1);
        assert_eq!(e.state().round, 2);
        assert_eq!(count_state_changes(&out), 1);
    }

    #[test]
    fn start_in_finished_begins_a_new_bout() {
        let mut e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        pt(&mut e, 2, Side::Red, 1);
        e.advance(Ticks(6_000));
        assert_eq!(e.phase(), Phase::Finished);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Setup);
        assert_eq!(e.state().timer, time(1, 0));
        assert_eq!(e.now(), Ticks(6_000));
    }

    // ---- stop, round abort ----

    #[test]
    fn stop_cancels_the_bout() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(1_000));
        let out = tk(&mut e, TkButton::Stop);
        assert!(out.contains(&Output::Sound(SoundCue::Stop)));
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().round, 1);
        assert_eq!(e.state().timer, time(1, 50));
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Setup);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().timer, time(2, 0));
        assert!(matches!(
            tk(&mut e, TkButton::Stop)[0],
            Output::Ignored {
                reason: IgnoreReason::NotInThisPhase,
                ..
            }
        ));
    }

    #[test]
    fn stop_works_in_every_phase_but_setup() {
        let mut in_break = eng();
        tk(&mut in_break, TkButton::Start);
        in_break.advance(Ticks(12_000));

        let mut paused = eng();
        tk(&mut paused, TkButton::Start);
        tk(&mut paused, TkButton::Pause);

        let mut extra = eng();
        tk(&mut extra, TkButton::Start);
        tk(&mut extra, TkButton::Doctor);

        let mut ready = eng();
        tk(&mut ready, TkButton::Start);
        tk(&mut ready, TkButton::RoundAbort);

        let mut awaiting = Engine::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap();
        tk(&mut awaiting, TkButton::Start);
        awaiting.advance(Ticks(6_000));

        let mut finished = Engine::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap();
        tk(&mut finished, TkButton::Start);
        pt(&mut finished, 1, Side::Red, 1);
        pt(&mut finished, 2, Side::Red, 1);
        finished.advance(Ticks(6_000));

        for mut e in [in_break, paused, extra, ready, awaiting, finished] {
            let now = e.now();
            let out = tk(&mut e, TkButton::Stop);
            assert_eq!(count_sound(&out, SoundCue::Stop), 1);
            assert_eq!(e.phase(), Phase::Finished);
            assert_eq!(e.extra_timer(), None);
            assert_eq!(e.now(), now);
            let out = tk(&mut e, TkButton::Stop);
            assert_eq!(count_sound(&out, SoundCue::Stop), 0);
            assert_eq!(e.phase(), Phase::Setup);
            assert_eq!(e.state(), &e.fresh_state());
        }
    }

    #[test]
    fn stop_clears_points_and_the_medical_allowance() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.state_mut().red.points[0] = 5;
        e.apply(Input::Operator(OperatorInput::RuleTimer {
            kind: RuleTimerKind::Medical,
            side: Side::Red,
        }));
        e.advance(Ticks(1_000));
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.state().red.points[0], 5); // the board stays until the next press
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.state().red.points, [0; JUDGE_COUNT]);
        e.apply(Input::Operator(OperatorInput::RuleTimer {
            kind: RuleTimerKind::Medical,
            side: Side::Red,
        }));
        assert_eq!(
            e.extra_timer(),
            Some((
                ExtraTimerKind::Rule(RuleTimerKind::Medical, Side::Red),
                RULE_MEDICAL_SECONDS
            ))
        );
    }

    #[test]
    fn round_abort_keeps_points() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(after(&e, 3_000));
        assert_eq!(e.state().timer, time(1, 30));
        e.state_mut().red.points[0] = 2;
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().timer, time(2, 0));
        assert_eq!(e.state().red.points, [2, 0, 0, 0, 0]);
        assert!(!e.state().flags.main_timer_running);
    }

    #[test]
    fn round_abort_in_break_goes_to_ready_at_once() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().timer, time(2, 0));
        assert_eq!(e.state().round, 2);
        assert!(!e.state().flags.in_break);
        assert!(!e.state().flags.main_timer_running);
    }

    #[test]
    fn round_abort_is_ignored_elsewhere() {
        let mut e = eng();
        assert_eq!(
            reason(&tk(&mut e, TkButton::RoundAbort)),
            IgnoreReason::NotInThisPhase
        );
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Pause);
        assert_eq!(
            reason(&tk(&mut e, TkButton::RoundAbort)),
            IgnoreReason::NotInThisPhase
        );
    }

    // ---- extra timers ----

    #[test]
    fn doctor_during_round_pauses_and_counts_extra_timer() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(1000));
        tk(&mut e, TkButton::Doctor);
        assert_eq!(
            e.phase(),
            Phase::Paused {
                cause: PauseCause::Extra(ExtraTimerKind::Doctor),
                resume_to: Resume::Round
            }
        );
        assert_eq!(e.extra_timer(), Some((ExtraTimerKind::Doctor, 60)));
        assert!(e.state().flags.extra_timer_running);
        assert!(!e.state().flags.main_timer_running);
        let out = e.advance(Ticks(1000 + 59 * 100));
        assert!(out.contains(&Output::Sound(SoundCue::DoctorEnd)));
        assert_eq!(e.extra_timer(), Some((ExtraTimerKind::Doctor, 1)));
        e.advance(Ticks(1000 + 60 * 100));
        assert_eq!(e.extra_timer(), None);
        assert_eq!(e.state().timer, time(1, 50));
        assert_eq!(e.phase(), paused_button(Resume::Round));
        assert!(!e.state().flags.extra_timer_running);
    }

    #[test]
    fn doctor_during_break_freezes_break_and_resumes_it() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        e.advance(Ticks(13_000)); // 50 s of break left
        tk(&mut e, TkButton::Doctor);
        e.advance(Ticks(20_000));
        assert_eq!(e.break_remaining(), 50);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert!(e.state().flags.in_break);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Break);
        e.advance(Ticks(24_900));
        assert_eq!(e.phase(), Phase::Break);
        assert_eq!(e.break_remaining(), 1);
        e.advance(Ticks(25_000));
        assert_eq!(e.phase(), Phase::Ready); // 50 s of break remained after the resume at tick 20 000
        assert_eq!(e.state().round, 2);
    }

    #[test]
    fn each_extra_timer_has_its_length_and_cue() {
        let setup = BoutSetup {
            extra_timers: EXTRA_TIMER_PRESETS[1], // equipment 120, doctor 60
            ..BoutSetup::sparring(ROUND_PRESETS[0])
        };
        for (button, kind, seconds, cue) in [
            (
                TkButton::Doctor,
                ExtraTimerKind::Doctor,
                60,
                SoundCue::DoctorEnd,
            ),
            (
                TkButton::Equipment,
                ExtraTimerKind::Equipment,
                120,
                SoundCue::EquipmentEnd,
            ),
            (
                TkButton::TechPause,
                ExtraTimerKind::TechPause,
                crate::guesses::TECH_PAUSE_SECONDS,
                SoundCue::TechPauseEnd,
            ),
        ] {
            let mut e = Engine::new(setup.clone()).unwrap();
            tk(&mut e, TkButton::Start);
            tk(&mut e, button);
            assert_eq!(e.extra_timer(), Some((kind, seconds)));
            let quiet = e.advance(Ticks((u64::from(seconds) - 1) * 100 - 1));
            assert_eq!(count_sound(&quiet, cue), 0);
            let at_one = e.advance(Ticks((u64::from(seconds) - 1) * 100));
            assert_eq!(count_sound(&at_one, cue), 1);
            let at_zero = e.advance(Ticks(u64::from(seconds) * 100));
            assert_eq!(count_sound(&at_zero, cue), 0);
            assert_eq!(e.extra_timer(), None);
        }
    }

    #[test]
    fn extra_timer_needs_running_time() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        tk(&mut e, TkButton::TechPause);
        assert_eq!(
            e.phase(),
            Phase::Paused {
                cause: PauseCause::Extra(ExtraTimerKind::TechPause),
                resume_to: Resume::Break
            }
        );
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        tk(&mut e, TkButton::Pause);
        assert_eq!(
            reason(&tk(&mut e, TkButton::TechPause)),
            IgnoreReason::Paused
        );
        assert_eq!(e.phase(), paused_button(Resume::Break));
    }

    #[test]
    fn start_cancels_a_running_extra_timer() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(1000));
        tk(&mut e, TkButton::Doctor);
        e.advance(Ticks(1500));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.extra_timer(), None);
        assert!(!e.state().flags.extra_timer_running);
        assert!(e.state().flags.main_timer_running);
    }

    #[test]
    fn second_extra_timer_is_ignored_while_one_runs() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Doctor);
        assert_eq!(
            reason(&tk(&mut e, TkButton::Equipment)),
            IgnoreReason::ExtraTimerActive
        );
        assert_eq!(e.extra_timer(), Some((ExtraTimerKind::Doctor, 60)));
    }

    #[test]
    fn extra_timer_buttons_ignored_in_tul() {
        for mode in [Mode::Tul, Mode::TeamTul, Mode::TraditionalSparring] {
            let mut e = mode_engine(mode);
            tk(&mut e, TkButton::Start);
            for b in [TkButton::Doctor, TkButton::Equipment, TkButton::TechPause] {
                assert_eq!(reason(&tk(&mut e, b)), IgnoreReason::NotInThisMode);
            }
        }
    }

    #[test]
    fn extra_timer_works_in_team_sparring() {
        let mut e = team_engine();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Doctor);
        assert_eq!(e.extra_timer(), Some((ExtraTimerKind::Doctor, 60)));
    }

    #[test]
    fn extra_timer_buttons_ignored_outside_their_phases() {
        let mut e = eng();
        assert_eq!(
            reason(&tk(&mut e, TkButton::Doctor)),
            IgnoreReason::NotInThisPhase
        );
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(
            reason(&tk(&mut e, TkButton::Doctor)),
            IgnoreReason::NotInThisPhase
        );
    }

    // ---- sub_second (T3a) ----

    #[test]
    fn stopped_clock_does_not_eat_the_next_second() {
        let mut e = eng();
        e.advance(Ticks(37)); // Setup: nothing runs
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(37 + 99));
        assert_eq!(e.state().timer, time(2, 0));
        e.advance(Ticks(37 + 100));
        assert_eq!(e.state().timer, time(1, 59));
    }

    #[test]
    fn pause_and_resume_keep_the_fraction_of_a_second() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(60));
        tk(&mut e, TkButton::Pause);
        e.advance(Ticks(500));
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(539));
        assert_eq!(e.state().timer, time(2, 0));
        e.advance(Ticks(540)); // 60 + 40 running ticks
        assert_eq!(e.state().timer, time(1, 59));
    }

    #[test]
    fn fraction_is_dropped_when_a_new_timer_begins() {
        // A round abort at 0.6 s: the next round starts on a whole second.
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(60));
        tk(&mut e, TkButton::RoundAbort);
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(60 + 99));
        assert_eq!(e.state().timer, time(2, 0));
        e.advance(Ticks(60 + 100));
        assert_eq!(e.state().timer, time(1, 59));

        // An extra timer begun at 0.6 s runs its first full second.
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(60));
        tk(&mut e, TkButton::Doctor);
        e.advance(Ticks(60 + 99));
        assert_eq!(e.extra_timer(), Some((ExtraTimerKind::Doctor, 60)));
        e.advance(Ticks(60 + 100));
        assert_eq!(e.extra_timer(), Some((ExtraTimerKind::Doctor, 59)));
    }

    #[test]
    fn cancelled_extra_timer_does_not_shorten_the_main_second() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(1000));
        tk(&mut e, TkButton::Doctor);
        e.advance(Ticks(1037));
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(1037 + 99));
        assert_eq!(e.state().timer, time(1, 50));
        e.advance(Ticks(1037 + 100));
        assert_eq!(e.state().timer, time(1, 49));
    }

    // ---- tul-like modes (T3b) ----

    // Traditional sparring counts up (Task 8, see traditional.rs).
    #[test]
    fn tick_never_touches_the_stage_in_tul_like_modes() {
        for mode in [Mode::Tul, Mode::TeamTul] {
            let mut e = mode_engine(mode);
            tk(&mut e, TkButton::Start);
            assert_eq!(e.phase(), Phase::Running);
            assert_eq!(e.state().timer, time(0, 1));
            let out = e.advance(Ticks(50_000));
            assert_eq!(e.phase(), Phase::Running);
            assert_eq!(e.state().timer, time(0, 1));
            assert_eq!(out, vec![]);
            assert_eq!(e.state().round, 1);
        }
    }

    #[test]
    fn tick_never_ends_a_first_technical_round() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.state_mut().round_kind = RoundKind::FirstTechnical;
        e.state_mut().timer = ClockTime::ZERO;
        e.advance(Ticks(50_000));
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().timer, ClockTime::ZERO);
    }

    // ---- F keys (T3c, T3d) ----

    #[test]
    fn f_keys_only_in_setup() {
        let mut e = eng();
        tk(&mut e, TkButton::F1);
        assert_eq!(e.state().timer, time(1, 30));
        assert_eq!(e.setup().round_seconds, 90);

        assert_eq!(e.setup().break_seconds, 60);
        tk(&mut e, TkButton::F4);
        assert_eq!(e.setup().break_seconds, 30);
        tk(&mut e, TkButton::F4);
        assert_eq!(e.setup().break_seconds, 60);

        assert_eq!(e.setup().extra_timers.indicator(), "911");
        tk(&mut e, TkButton::F3);
        assert_eq!(e.setup().extra_timers.indicator(), "921");

        tk(&mut e, TkButton::Start);
        for b in [TkButton::F1, TkButton::F2, TkButton::F3, TkButton::F4] {
            assert_eq!(reason(&tk(&mut e, b)), IgnoreReason::NotInThisPhase);
        }

        let mut e = eng();
        tk(&mut e, TkButton::F2);
        assert_eq!(e.setup().mode, Mode::Tul);
        // Ruling T7a: the fresh state of a tul-like mode is seeded with 10.0.
        let mut seeded = BoutState::blank(Mode::Tul);
        seeded.red.points = [crate::tul::TUL_START_TENTHS; JUDGE_COUNT];
        seeded.blue.points = [crate::tul::TUL_START_TENTHS; JUDGE_COUNT];
        assert_eq!(e.state(), &seeded);
    }

    #[test]
    fn f1_cycles_all_presets_and_wraps() {
        let mut e = eng();
        for preset in ROUND_PRESETS[1..].iter().chain(&ROUND_PRESETS[..1]) {
            tk(&mut e, TkButton::F1);
            assert_eq!(e.setup().round_seconds, preset.seconds);
            assert_eq!(e.setup().rounds, preset.rounds);
            assert_eq!(e.state().timer.total_seconds(), preset.seconds);
        }
    }

    #[test]
    fn f1_from_a_custom_length_goes_to_the_first_preset() {
        let mut setup = BoutSetup::sparring(ROUND_PRESETS[0]);
        setup.round_seconds = 77;
        let mut e = Engine::new(setup).unwrap();
        tk(&mut e, TkButton::F1);
        assert_eq!(e.setup().round_seconds, ROUND_PRESETS[0].seconds);
        assert_eq!(e.setup().rounds, ROUND_PRESETS[0].rounds);
    }

    #[test]
    fn f1_in_team_sparring_uses_team_presets() {
        let mut e = team_engine();
        for preset in [
            TEAM_ROUND_PRESETS[1],
            TEAM_ROUND_PRESETS[2],
            TEAM_ROUND_PRESETS[0],
        ] {
            tk(&mut e, TkButton::F1);
            assert_eq!(e.setup().round_seconds, preset.seconds);
            assert_eq!(e.setup().rounds, 5);
            assert_eq!(e.setup().validate(), Ok(()));
        }
    }

    #[test]
    fn f2_cycles_modes_and_keeps_the_setup_valid() {
        let mut e =
            Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::FullLight))
                .unwrap();
        for mode in [
            Mode::Tul,
            Mode::TeamTul,
            Mode::TraditionalSparring,
            Mode::TeamSparring,
            Mode::Sparring,
        ] {
            tk(&mut e, TkButton::F2);
            assert_eq!(e.setup().mode, mode);
            assert_eq!(e.state().mode, mode);
            assert_eq!(e.setup().rules, RuleSet::Standard);
            assert_eq!(e.setup().validate(), Ok(()));
            match mode {
                Mode::TeamSparring => {
                    assert_eq!(e.setup().round_seconds, TEAM_ROUND_PRESETS[0].seconds);
                    assert_eq!(e.setup().rounds, 5);
                    assert_eq!(e.state().timer.total_seconds(), 60);
                    assert!(e.state().team.is_some());
                }
                Mode::Sparring => {
                    assert_eq!(e.setup().round_seconds, ROUND_PRESETS[0].seconds);
                    assert_eq!(e.setup().rounds, ROUND_PRESETS[0].rounds);
                    assert_eq!(e.state().timer.total_seconds(), 120);
                    assert_eq!(e.state().team, None);
                }
                _ => assert_eq!(e.state().timer, ClockTime::ZERO),
            }
        }
    }

    #[test]
    fn f2_repairs_fields_the_previous_mode_did_not_validate() {
        let mut setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_tuls(3);
        setup.team.red_missing = 4;
        let mut e = Engine::new(setup).unwrap();
        for _ in 0..5 {
            tk(&mut e, TkButton::F2);
            assert_eq!(e.setup().validate(), Ok(()));
        }
    }

    #[test]
    fn f4_depends_on_the_mode() {
        let mut e = team_engine();
        assert_eq!(
            reason(&tk(&mut e, TkButton::F4)),
            IgnoreReason::NotInThisMode
        );
        let mut e = mode_engine(Mode::Tul);
        assert_eq!(tk(&mut e, TkButton::F4), vec![]);
        assert_eq!(e.tul().unwrap().level, TulLevel::Two);
        assert_eq!(e.setup().break_seconds, BREAK_SECONDS_FULL);
    }

    #[test]
    fn stop_keeps_the_setup_changed_by_f_keys() {
        let mut e = eng();
        tk(&mut e, TkButton::F1);
        tk(&mut e, TkButton::F3);
        tk(&mut e, TkButton::F4);
        let changed = e.setup().clone();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.setup(), &changed);
        assert_eq!(e.state().timer, time(1, 30));
    }

    // ---- restore (T3f) ----

    fn restored_state(timer: ClockTime) -> BoutState {
        let mut s = BoutState::blank(Mode::Sparring);
        s.timer = timer;
        s.round = 2;
        s
    }

    #[test]
    fn restore_puts_engine_in_pause() {
        let mut e = eng();
        e.restore(restored_state(time(1, 5)));
        assert_eq!(e.phase(), paused_button(Resume::Round));
        assert_eq!(e.state().round, 2);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        e.advance(after(&e, 100));
        assert_eq!(e.state().timer, time(1, 4));
    }

    #[test]
    fn restore_in_break_pauses_the_break() {
        let mut s = restored_state(time(0, 20));
        s.flags.in_break = true;
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.phase(), paused_button(Resume::Break));
        assert!(e.state().flags.in_break);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Break);
    }

    #[test]
    fn a_restored_break_runs_its_length_and_moves_on() {
        let mut s = restored_state(ClockTime::ZERO);
        s.round = 1;
        s.flags.in_break = true;
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.break_remaining(), 60);
        tk(&mut e, TkButton::Start);
        e.advance(after(&e, 6_000));
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().timer, time(2, 0));
    }

    #[test]
    fn restore_with_zero_timer_is_ready_and_start_takes_the_round_length() {
        let mut s = restored_state(ClockTime::ZERO);
        s.round = 1; // round 2 of 2 at 0:00 would be a concluded bout (ruling T6c)
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.phase(), Phase::Ready);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().timer, time(2, 0));
        assert_eq!(e.phase(), Phase::Running);
    }

    #[test]
    fn restore_normalises_flags_and_clears_timers() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Doctor);
        let mut s = restored_state(time(1, 5));
        s.flags.main_timer_running = true;
        s.flags.extra_timer_running = true;
        e.restore(s);
        assert_eq!(e.extra_timer(), None);
        assert_eq!(e.outcome(), None);
        assert!(!e.state().flags.main_timer_running);
        assert!(!e.state().flags.extra_timer_running);
        assert!(!e.state().flags.in_break);
        // The interrupted rule or extra timer does not keep counting.
        let out = e.advance(after(&e, 10_000));
        assert_eq!(out, vec![]);
    }

    #[test]
    fn restore_stops_an_active_rule_timer() {
        let mut e = eng();
        e.apply(Input::Operator(OperatorInput::RuleTimer {
            kind: RuleTimerKind::NoShow,
            side: Side::Red,
        }));
        e.restore(restored_state(time(1, 5)));
        let out = e.advance(after(&e, 10_000));
        assert_eq!(out, vec![]);
        e.apply(Input::Operator(OperatorInput::RuleTimer {
            kind: RuleTimerKind::NoShow,
            side: Side::Blue,
        }));
        assert_eq!(
            e.extra_timer(),
            Some((ExtraTimerKind::Rule(RuleTimerKind::NoShow, Side::Blue), 60))
        );
    }

    #[test]
    fn restore_drops_a_partial_second() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(60));
        e.restore(restored_state(time(1, 5)));
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(60 + 99));
        assert_eq!(e.state().timer, time(1, 5));
        e.advance(Ticks(60 + 100));
        assert_eq!(e.state().timer, time(1, 4));
    }

    #[test]
    fn restored_extra_round_aborts_to_the_extra_round_length() {
        let mut s = restored_state(time(0, 30));
        s.round_kind = RoundKind::Extra;
        let mut e = eng();
        e.restore(s);
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.state().timer.total_seconds(), EXTRA_ROUND_SECONDS);
    }

    #[test]
    fn restore_of_another_mode_takes_the_snapshots_mode() {
        let mut e =
            Engine::new(BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring))
                .unwrap();
        e.fights.push(crate::team::FightResult {
            fight: 1,
            winner: Some(Side::Red),
            by: None,
            votes: Votes {
                red: 3,
                draw: 0,
                blue: 1,
            },
            red: BoutState::blank(Mode::Sparring).red,
            blue: BoutState::blank(Mode::Sparring).blue,
        });
        e.restore(restored_state(time(1, 5)));
        assert_eq!(e.setup().mode, Mode::Sparring);
        assert_eq!(e.setup().validate(), Ok(()));
        assert_eq!(e.setup().rules, RuleSet::Standard);
        assert_eq!(
            (e.setup().round_seconds, e.setup().rounds),
            (ROUND_PRESETS[0].seconds, ROUND_PRESETS[0].rounds)
        );
        assert!(e.fights.is_empty());
        assert!(e.tul().is_none());
        assert_eq!(e.phase(), paused_button(Resume::Round));
    }

    // ---- outputs ----

    #[test]
    fn advance_backwards_is_noop() {
        let mut e = eng();
        e.advance(Ticks(500));
        assert_eq!(e.advance(Ticks(100)), vec![]);
        assert_eq!(e.now(), Ticks(500));
        assert_eq!(e.advance(Ticks(500)), vec![]);
    }

    #[test]
    fn apply_emits_one_state_change_only_when_state_differs() {
        let mut e = eng();
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(count_state_changes(&out), 1);
        assert!(out.contains(&Output::StateChanged(e.state().clone())));
        let out = tk(&mut e, TkButton::Start); // ignored
        assert_eq!(count_state_changes(&out), 0);
        let out = tk(&mut e, TkButton::Stop); // the running flag and a sound
        assert_eq!(count_state_changes(&out), 1);
        let out = tk(&mut e, TkButton::Stop); // the new bout's board
        assert_eq!(count_state_changes(&out), 1);
        let out = tk(&mut e, TkButton::F3); // setup only: the board is unchanged
        assert_eq!(out, vec![]);
        assert_eq!(e.setup().extra_timers.indicator(), "921");
    }

    #[test]
    fn advance_emits_state_change_after_each_changing_tick() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        let out = e.advance(Ticks(350));
        assert_eq!(count_state_changes(&out), 3);
        assert_eq!(
            out.last(),
            Some(&Output::StateChanged({
                let mut s = BoutState::blank(Mode::Sparring);
                s.timer = time(1, 57);
                s.votes = Votes {
                    red: 0,
                    draw: 4,
                    blue: 0,
                };
                s.flags.main_timer_running = true;
                s
            }))
        );
    }

    #[test]
    fn idle_ticks_emit_nothing() {
        let mut e = eng();
        assert_eq!(e.advance(Ticks(10_000)), vec![]);
        assert_eq!(e.now(), Ticks(10_000));
    }

    #[test]
    fn extra_timer_seconds_do_not_change_the_board() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Doctor);
        assert_eq!(e.advance(Ticks(300)), vec![]);
    }

    #[test]
    fn tul_press_is_not_in_this_mode() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        let judge = Input::Judge {
            judge: JudgeId::new(1).unwrap(),
            button: JudgeButton::Tul {
                performer: Side::Red,
                button: TulButton::B1,
            },
        };
        assert_eq!(
            e.apply(judge.clone()),
            vec![Output::Ignored {
                input: judge,
                reason: IgnoreReason::NotInThisMode
            }]
        );
    }

    #[test]
    fn ignored_output_carries_the_input() {
        let mut e = eng();
        assert_eq!(
            tk(&mut e, TkButton::Stop),
            vec![Output::Ignored {
                input: Input::Timekeeper(TkButton::Stop),
                reason: IgnoreReason::NotInThisPhase
            }]
        );
    }

    #[test]
    fn engine_and_outputs_serde_round_trip() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Doctor);
        let text = serde_json::to_string(&e).unwrap();
        assert_eq!(serde_json::from_str::<Engine>(&text).unwrap(), e);
        let out = Output::RuleTimerExpired {
            kind: RuleTimerKind::Medical,
            side: Side::Blue,
        };
        let text = serde_json::to_string(&out).unwrap();
        assert_eq!(serde_json::from_str::<Output>(&text).unwrap(), out);
    }
}
