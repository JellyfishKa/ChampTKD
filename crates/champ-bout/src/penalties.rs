//! Referee handset: remarks and warnings, and the penalty disqualification.

use serde::{Deserialize, Serialize};

use crate::decision;
use crate::engine::{Engine, Outcome, Phase, WinBy};
use crate::guesses::{REFEREE_REMARK_VALUE, REFEREE_WARNING_VALUE};
use crate::input::{IgnoreReason, JudgeButton, Output};
use crate::setup::RuleSet;
use crate::team;
use crate::types::{Mode, Side, SoundCue, Votes};

/// §4.3; in full-light and light-low too: every 3 remarks cost 1 point, every time (owner).
pub const REMARKS_PER_POINT: u8 = 3;
/// §8, T38 c.
pub const WARNINGS_TO_LOSE: u8 = 3;
/// 09 §2.4: every 3 remarks is one unit, each warning is one; 3 units disqualify.
pub const FL_PENALTY_UNITS_TO_LOSE: u8 = 3;
/// §4.3, SP6 d.
pub const VOTES_ON_DISQUALIFICATION: u8 = 4;

const COUNTER_CAP: u8 = 99;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PenaltyKind {
    Remark,
    Warning,
}

/// Points minus a point per 3 remarks minus a point per warning; may be negative.
pub fn effective(points: u8, remarks: u8, warnings: u8) -> i16 {
    i16::from(points) - i16::from(remarks / REMARKS_PER_POINT) - i16::from(warnings)
}

pub fn penalty_disqualifies(rules: RuleSet, remarks: u8, warnings: u8) -> bool {
    match rules {
        RuleSet::Standard => warnings >= WARNINGS_TO_LOSE,
        RuleSet::FullLight | RuleSet::LightLow => {
            u16::from(remarks / REMARKS_PER_POINT) + u16::from(warnings)
                >= u16::from(FL_PENALTY_UNITS_TO_LOSE)
        }
    }
}

pub fn disqualification_reason(_remarks: u8, warnings: u8) -> WinBy {
    if warnings >= WARNINGS_TO_LOSE {
        WinBy::Warnings
    } else {
        WinBy::PenaltySum
    }
}

/// A press of the referee handset in a sparring mode.
pub(crate) fn on_referee(
    e: &mut Engine,
    button: &JudgeButton,
    out: &mut Vec<Output>,
) -> Result<(), IgnoreReason> {
    let (side, value, delta) = match *button {
        JudgeButton::Point { side, value } => (side, value, 1),
        JudgeButton::Cancel { side, value } => (side, value, -1),
        JudgeButton::Tul { .. } | JudgeButton::TulCancel { .. } => {
            return Err(IgnoreReason::NotInThisMode)
        }
    };
    let kind = match value {
        REFEREE_REMARK_VALUE => PenaltyKind::Remark,
        REFEREE_WARNING_VALUE => PenaltyKind::Warning,
        _ => return Err(IgnoreReason::BadValue),
    };
    match e.phase {
        Phase::Paused { .. } => Err(IgnoreReason::Paused),
        Phase::Awaiting(_) => Err(IgnoreReason::NotInThisPhase),
        Phase::Finished => Err(IgnoreReason::Finished),
        Phase::Setup | Phase::Ready | Phase::Running | Phase::Break => {
            penalty(e, side, kind, delta, out)
        }
    }
}

/// Adds (`delta > 0`) or takes back one remark or warning; a disqualifying addition ends the bout.
pub(crate) fn penalty(
    e: &mut Engine,
    side: Side,
    kind: PenaltyKind,
    delta: i8,
    out: &mut Vec<Output>,
) -> Result<(), IgnoreReason> {
    let s = e.state.side_mut(side);
    let counter = match kind {
        PenaltyKind::Remark => &mut s.remarks,
        PenaltyKind::Warning => &mut s.warnings,
    };
    if delta > 0 {
        if *counter >= COUNTER_CAP {
            return Err(IgnoreReason::AtCap);
        }
        *counter += 1;
    } else {
        if *counter == 0 {
            return Err(IgnoreReason::NothingToCancel);
        }
        *counter -= 1;
    }
    let (remarks, warnings) = (s.remarks, s.warnings);
    if delta > 0 && penalty_disqualifies(e.setup.rules, remarks, warnings) {
        let by = disqualification_reason(remarks, warnings);
        if e.state.mode == Mode::TeamSparring {
            team::fighter_lost(e, side, by);
        } else {
            disqualify(e, side, by);
        }
        out.push(Output::Sound(SoundCue::Stop));
    } else {
        decision::after_scoring_change(e, out);
    }
    Ok(())
}

/// The operator's disqualification, also of an injured fighter who cannot continue (SP6 d). Works
/// in a pause too, where such a decision is taken; only a finished bout refuses it.
pub(crate) fn disqualify_fighter(
    e: &mut Engine,
    side: Side,
    out: &mut Vec<Output>,
) -> Result<(), IgnoreReason> {
    if e.phase == Phase::Finished {
        return Err(IgnoreReason::Finished);
    }
    if e.state.mode == Mode::TeamSparring {
        team::fighter_lost(e, side, WinBy::Disqualification);
    } else {
        disqualify(e, side, WinBy::Disqualification);
    }
    out.push(Output::Sound(SoundCue::Stop));
    Ok(())
}

/// The votes of a fight lost by penalties or disqualification.
pub(crate) fn votes_on_disqualification(winner: Side) -> Votes {
    let mut votes = Votes {
        red: 0,
        draw: 0,
        blue: 0,
    };
    match winner {
        Side::Red => votes.red = VOTES_ON_DISQUALIFICATION,
        Side::Blue => votes.blue = VOTES_ON_DISQUALIFICATION,
    }
    votes
}

/// Silent, so that `restore` can use it; a live disqualification adds the cue.
pub(crate) fn disqualify(e: &mut Engine, loser: Side, by: WinBy) {
    let winner = loser.other();
    e.phase = Phase::Finished;
    e.outcome = Some(Outcome { winner, by });
    e.state.votes = votes_on_disqualification(winner);
    e.clear_extra_timer();
    e.state.flags.main_timer_running = false;
    e.state.flags.in_break = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guesses::PENALTY_HANDSET;
    use crate::input::{Input, TkButton};
    use crate::setup::{BoutSetup, ROUND_PRESETS};
    use crate::test_support::{eng, pt, reason, tk};
    use crate::types::JudgeId;

    fn press(e: &mut Engine, button: JudgeButton) -> Vec<Output> {
        e.apply(Input::Judge {
            judge: JudgeId::new(PENALTY_HANDSET).unwrap(),
            button,
        })
    }

    fn rk(e: &mut Engine, side: Side) -> Vec<Output> {
        pt(e, PENALTY_HANDSET, side, REFEREE_REMARK_VALUE)
    }

    fn wn(e: &mut Engine, side: Side) -> Vec<Output> {
        pt(e, PENALTY_HANDSET, side, REFEREE_WARNING_VALUE)
    }

    fn fl() -> Engine {
        let mut e =
            Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::FullLight))
                .unwrap();
        tk(&mut e, TkButton::Start);
        e
    }

    #[test]
    fn effective_score_subtracts_remarks_and_warnings() {
        assert_eq!(effective(5, 2, 0), 5);
        assert_eq!(effective(5, 3, 0), 4);
        assert_eq!(effective(5, 6, 1), 2);
        assert_eq!(effective(0, 3, 2), -3);
    }

    #[test]
    fn every_three_remarks_deduct_a_point_each_time() {
        assert_eq!(effective(10, 3, 0), 9);
        assert_eq!(effective(10, 6, 0), 8);
        assert_eq!(effective(10, 9, 0), 7);
    }

    #[test]
    fn six_remarks_deduct_two_points_in_full_light_and_the_bout_goes_on() {
        let mut e = fl();
        pt(&mut e, 1, Side::Red, 3);
        for _ in 0..6 {
            rk(&mut e, Side::Red);
        }
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().red.remarks, 6);
        let r = &e.state().red;
        assert_eq!(effective(r.points[0], r.remarks, r.warnings), 1);
    }

    #[test]
    fn nine_remarks_deduct_three_points_and_disqualify_in_full_light() {
        assert_eq!(effective(10, 9, 0), 7);
        assert!(penalty_disqualifies(RuleSet::FullLight, 9, 0));
        assert!(penalty_disqualifies(RuleSet::LightLow, 9, 0));
        let mut e = fl();
        for _ in 0..9 {
            rk(&mut e, Side::Blue);
        }
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.state().blue.remarks, 9);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Red,
                by: WinBy::PenaltySum
            })
        );
        assert_eq!(
            e.state().votes,
            Votes {
                red: 4,
                draw: 0,
                blue: 0
            }
        );
    }

    #[test]
    fn full_light_sums_remarks_and_warnings() {
        assert!(penalty_disqualifies(RuleSet::FullLight, 3, 2));
        assert!(penalty_disqualifies(RuleSet::FullLight, 6, 1));
        assert!(!penalty_disqualifies(RuleSet::FullLight, 2, 2));
        assert!(!penalty_disqualifies(RuleSet::FullLight, 5, 1));
        let mut e = fl();
        for _ in 0..3 {
            rk(&mut e, Side::Blue);
        }
        wn(&mut e, Side::Blue);
        assert_eq!(e.phase(), Phase::Running);
        wn(&mut e, Side::Blue);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Red,
                by: WinBy::PenaltySum
            })
        );
    }

    #[test]
    fn standard_rules_do_not_sum() {
        assert!(!penalty_disqualifies(RuleSet::Standard, 9, 0));
        assert!(!penalty_disqualifies(RuleSet::Standard, 3, 2));
        assert!(penalty_disqualifies(RuleSet::Standard, 0, 3));
    }

    #[test]
    fn remark_counts_in_running_and_break_but_not_pause() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        rk(&mut e, Side::Red);
        assert_eq!(e.state().red.remarks, 1);
        e.state_mut().flags.in_break = true;
        e.phase = Phase::Break;
        rk(&mut e, Side::Red);
        assert_eq!(e.state().red.remarks, 2);
        tk(&mut e, TkButton::Pause);
        assert_eq!(reason(&rk(&mut e, Side::Red)), IgnoreReason::Paused);
        assert_eq!(e.state().red.remarks, 2);
    }

    #[test]
    fn referee_cancel_takes_a_penalty_back() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        rk(&mut e, Side::Red);
        let cancel = JudgeButton::Cancel {
            side: Side::Red,
            value: REFEREE_REMARK_VALUE,
        };
        press(&mut e, cancel.clone());
        assert_eq!(e.state().red.remarks, 0);
        assert_eq!(
            reason(&press(&mut e, cancel)),
            IgnoreReason::NothingToCancel
        );
        wn(&mut e, Side::Blue);
        press(
            &mut e,
            JudgeButton::Cancel {
                side: Side::Blue,
                value: REFEREE_WARNING_VALUE,
            },
        );
        assert_eq!(e.state().blue.warnings, 0);
    }

    #[test]
    fn referee_other_value_rejected() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        let before = e.state().clone();
        assert_eq!(
            reason(&pt(&mut e, PENALTY_HANDSET, Side::Red, 3)),
            IgnoreReason::BadValue
        );
        assert_eq!(e.state(), &before);
    }

    #[test]
    fn third_warning_ends_bout_with_four_votes() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        for _ in 0..3 {
            wn(&mut e, Side::Blue);
        }
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Red,
                by: WinBy::Warnings
            })
        );
        assert_eq!(
            e.state().votes,
            Votes {
                red: 4,
                draw: 0,
                blue: 0
            }
        );
        assert!(!e.state().flags.main_timer_running);
        assert!(matches!(
            wn(&mut e, Side::Blue)[0],
            Output::Ignored {
                reason: IgnoreReason::Finished,
                ..
            }
        ));
    }

    #[test]
    fn disqualification_in_break_clears_in_break() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.state_mut().flags.in_break = true;
        e.phase = Phase::Break;
        for _ in 0..3 {
            wn(&mut e, Side::Blue);
        }
        assert_eq!(e.phase(), Phase::Finished);
        assert!(!e.state().flags.in_break);
    }

    #[test]
    fn disqualification_sounds_stop_once() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        wn(&mut e, Side::Red);
        wn(&mut e, Side::Red);
        let out = wn(&mut e, Side::Red);
        let stops = out
            .iter()
            .filter(|o| **o == Output::Sound(SoundCue::Stop))
            .count();
        assert_eq!(stops, 1);
    }

    #[test]
    fn stored_points_untouched_by_remarks() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 2);
        for _ in 0..3 {
            rk(&mut e, Side::Red);
        }
        assert_eq!(e.state().red.points[0], 2);
    }
}
