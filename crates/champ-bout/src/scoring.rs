//! Per-judge sparring points and cancel.

use crate::decision;
use crate::engine::{Engine, Phase};
use crate::guesses::{
    FIRST_TECHNICAL_WINDOW_TICKS, POINTS_ACCEPTED_AFTER_LOSS, POINTS_ACCEPTED_WHEN_TIMER_STOPPED,
};
use crate::input::{IgnoreReason, JudgeButton, Output};
use crate::setup::{RuleSet, MAX_POINTS};
use crate::team;
use crate::tul;
use crate::types::{JudgeId, RoundKind, Side};

/// The handset that gives no points in the sparring modes (`decision::VOTING_JUDGES`).
const NON_VOTING_JUDGE: u8 = 5;

/// `Point` and `Cancel` of judges 1-4 in the sparring modes; tul-like modes go to `tul`.
pub(crate) fn on_judge(
    e: &mut Engine,
    judge: JudgeId,
    button: &JudgeButton,
    out: &mut Vec<Output>,
) -> Result<(), IgnoreReason> {
    if e.state.mode.is_tul_like() {
        return tul::on_judge(e, judge, button);
    }
    // 03-sparring-2: remarks and warnings come from the panel; this handset does nothing here.
    if judge.number() == NON_VOTING_JUDGE {
        return Err(IgnoreReason::NotInThisMode);
    }
    match *button {
        JudgeButton::Point { side, value } => {
            check_value(value)?;
            if e.setup.rules == RuleSet::LightLow && value != 1 {
                return Err(IgnoreReason::NotInTheseRules);
            }
            check_phase(e.phase)?;
            check_team_break(e)?;
            if !POINTS_ACCEPTED_AFTER_LOSS && decision::loss_holds(e) {
                return Err(IgnoreReason::Finished);
            }
            score(e, judge, side, value as i8, out)
        }
        JudgeButton::Cancel { side, value } => {
            check_value(value)?;
            check_phase(e.phase)?;
            check_team_break(e)?;
            score(e, judge, side, -(value as i8), out)
        }
        JudgeButton::Tul { .. } | JudgeButton::TulCancel { .. } => Err(IgnoreReason::NotInThisMode),
    }
}

fn check_value(value: u8) -> Result<(), IgnoreReason> {
    if (1..=3).contains(&value) {
        Ok(())
    } else {
        Err(IgnoreReason::BadValue)
    }
}

fn check_phase(phase: Phase) -> Result<(), IgnoreReason> {
    match phase {
        Phase::Running => Ok(()),
        Phase::Setup | Phase::Ready | Phase::Break if POINTS_ACCEPTED_WHEN_TIMER_STOPPED => Ok(()),
        Phase::Paused { .. } => Err(IgnoreReason::Paused),
        Phase::Finished => Err(IgnoreReason::Finished),
        Phase::Setup | Phase::Ready | Phase::Break | Phase::Awaiting(_) => {
            Err(IgnoreReason::NotInThisPhase)
        }
    }
}

fn check_team_break(e: &Engine) -> Result<(), IgnoreReason> {
    if team::refuses_score(&e.state) {
        Err(IgnoreReason::NotInThisPhase)
    } else {
        Ok(())
    }
}

/// Adds `delta` to the judge's cell, saturating at `0` and `MAX_POINTS`.
fn score(
    e: &mut Engine,
    judge: JudgeId,
    side: Side,
    delta: i8,
    out: &mut Vec<Output>,
) -> Result<(), IgnoreReason> {
    let cell = &mut e.state.side_mut(side).points[judge.index()];
    if delta > 0 {
        if *cell >= MAX_POINTS {
            return Err(IgnoreReason::AtCap);
        }
        *cell = cell.saturating_add(delta.unsigned_abs()).min(MAX_POINTS);
    } else {
        if *cell == 0 {
            return Err(IgnoreReason::NothingToCancel);
        }
        *cell = cell.saturating_sub(delta.unsigned_abs());
    }
    if delta > 0 && e.state.round_kind == RoundKind::FirstTechnical {
        e.first_technical_windows[side.index()][judge.index()] = FIRST_TECHNICAL_WINDOW_TICKS;
    }
    decision::after_scoring_change(e);
    if delta > 0 {
        // Only an accepted point ends a first technical: a cancel or a press clearing itself does not.
        decision::check_first_technical(e, out);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Input, Output, TkButton};
    use crate::setup::{BoutSetup, ROUND_PRESETS};
    use crate::test_support::{eng, pt, reason, tk};
    use crate::types::Mode;

    fn cancel(j: u8, side: Side, value: u8) -> Input {
        Input::Judge {
            judge: JudgeId::new(j).unwrap(),
            button: JudgeButton::Cancel { side, value },
        }
    }

    #[test]
    fn points_add_per_judge_and_side() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 2);
        pt(&mut e, 1, Side::Red, 3);
        pt(&mut e, 3, Side::Blue, 1);
        assert_eq!(e.state().red.points, [5, 0, 0, 0, 0]);
        assert_eq!(e.state().blue.points, [0, 0, 1, 0, 0]);
    }

    #[test]
    fn two_judges_same_tick_both_counted() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        let a = pt(&mut e, 2, Side::Red, 1);
        let b = pt(&mut e, 4, Side::Red, 3);
        assert!(matches!(a[0], Output::StateChanged(_)));
        assert!(matches!(b[0], Output::StateChanged(_)));
        assert_eq!(e.state().red.points, [0, 1, 0, 3, 0]);
    }

    #[test]
    fn cancel_subtracts_and_floors_at_zero() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 2);
        e.apply(cancel(1, Side::Red, 3));
        assert_eq!(e.state().red.points[0], 0);
        let again = cancel(1, Side::Red, 2);
        assert_eq!(
            e.apply(again.clone()),
            vec![Output::Ignored {
                input: again,
                reason: IgnoreReason::NothingToCancel
            }]
        );
    }

    #[test]
    fn cancel_subtracts_part() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 2, Side::Blue, 3);
        e.apply(cancel(2, Side::Blue, 1));
        assert_eq!(e.state().blue.points[1], 2);
    }

    #[test]
    fn points_rejected_during_pause() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Pause);
        assert_eq!(reason(&pt(&mut e, 1, Side::Red, 1)), IgnoreReason::Paused);
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Doctor);
        assert_eq!(reason(&pt(&mut e, 1, Side::Red, 1)), IgnoreReason::Paused);
        assert_eq!(e.state().red.points, [0; 5]);
    }

    #[test]
    fn cancel_rejected_during_pause() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        tk(&mut e, TkButton::Pause);
        let out = e.apply(cancel(1, Side::Red, 1));
        assert_eq!(reason(&out), IgnoreReason::Paused);
        assert_eq!(e.state().red.points[0], 1);
    }

    #[test]
    fn points_capped_at_99() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        for _ in 0..33 {
            pt(&mut e, 1, Side::Red, 3);
        }
        assert_eq!(e.state().red.points[0], 99);
        assert_eq!(reason(&pt(&mut e, 1, Side::Red, 1)), IgnoreReason::AtCap);
        assert_eq!(e.state().red.points[0], 99);
    }

    #[test]
    fn point_near_cap_saturates() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        for _ in 0..32 {
            pt(&mut e, 1, Side::Red, 3);
        }
        pt(&mut e, 1, Side::Red, 2);
        pt(&mut e, 1, Side::Red, 3);
        assert_eq!(e.state().red.points[0], 99);
    }

    #[test]
    fn bad_value_rejected() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        assert_eq!(reason(&pt(&mut e, 1, Side::Red, 0)), IgnoreReason::BadValue);
        assert_eq!(reason(&pt(&mut e, 1, Side::Red, 4)), IgnoreReason::BadValue);
        assert_eq!(
            reason(&e.apply(cancel(1, Side::Red, 0))),
            IgnoreReason::BadValue
        );
        assert_eq!(
            reason(&e.apply(cancel(1, Side::Red, 4))),
            IgnoreReason::BadValue
        );
    }

    #[test]
    fn sparring_buttons_ignored_in_tul_mode() {
        let mut e =
            Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul)).unwrap();
        tk(&mut e, TkButton::Start);
        assert_eq!(
            reason(&pt(&mut e, 1, Side::Red, 1)),
            IgnoreReason::NotInThisMode
        );
        assert_eq!(
            reason(&e.apply(cancel(1, Side::Red, 1))),
            IgnoreReason::NotInThisMode
        );
        assert_eq!(e.state().mode, Mode::Tul);
    }

    #[test]
    fn tul_buttons_ignored_in_sparring() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        for button in [
            JudgeButton::Tul {
                performer: Side::Red,
                button: crate::input::TulButton::B1,
            },
            JudgeButton::TulCancel {
                performer: Side::Red,
                button: crate::input::TulButton::B1,
            },
        ] {
            let out = e.apply(Input::Judge {
                judge: JudgeId::new(1).unwrap(),
                button,
            });
            assert_eq!(reason(&out), IgnoreReason::NotInThisMode);
        }
    }

    #[test]
    fn handset_five_adds_no_points_and_no_penalty() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        assert_eq!(
            reason(&pt(&mut e, 5, Side::Red, 1)),
            IgnoreReason::NotInThisMode
        );
        assert_eq!(e.state().red.points, [0; 5]);
        assert_eq!(e.state().red.remarks, 0);
    }

    #[test]
    fn light_low_scores_only_one_point_actions() {
        let mut e =
            Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::LightLow))
                .unwrap();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        assert_eq!(e.state().red.points[0], 1);
        assert!(matches!(
            pt(&mut e, 1, Side::Red, 2)[0],
            Output::Ignored {
                reason: IgnoreReason::NotInTheseRules,
                ..
            }
        ));
        assert_eq!(e.state().red.points[0], 1);
    }

    #[test]
    fn points_in_ready_and_break_follow_the_guess() {
        let mut e = eng();
        pt(&mut e, 1, Side::Red, 1);
        assert_eq!(e.state().red.points[0], 1);
    }

    #[test]
    fn points_ignored_when_finished_or_awaiting() {
        let mut e = eng();
        e.phase = Phase::Finished;
        assert_eq!(reason(&pt(&mut e, 1, Side::Red, 1)), IgnoreReason::Finished);
        e.phase = Phase::Awaiting(crate::engine::Awaiting::ExtraRound);
        assert_eq!(
            reason(&pt(&mut e, 1, Side::Red, 1)),
            IgnoreReason::NotInThisPhase
        );
    }
}
