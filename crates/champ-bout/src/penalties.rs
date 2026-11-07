//! Panel buttons: remarks and warnings, and the penalty disqualification.

use serde::{Deserialize, Serialize};

use crate::decision;
use crate::engine::{Engine, Outcome, Phase, WinBy};
use crate::input::{IgnoreReason, Output};
use crate::setup::{BoutSetup, RuleSet};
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

/// Points minus a point per 3 remarks minus a point per warning; may be negative. Ответ заказчика:
/// «так и должны быть, так как 3 замечания дают общий минус 1б, а каждое предупреждение дает минус 1б
/// сразу».
pub fn effective(points: u8, remarks: u8, warnings: u8) -> i16 {
    i16::from(points) - i16::from(remarks / REMARKS_PER_POINT) - i16::from(warnings)
}

/// How sets of three remarks cost points in full-light and light-low: each set, or the first set
/// only. Standard sparring always takes each set. The tournament's choice, champ-core's
/// `FlRemarkDeduction`; `EachTime` by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RemarkDeduction {
    #[default]
    EachTime,
    Once,
}

/// The points a side's penalties take from each of its cards under these rules.
pub fn penalty_points(
    rules: RuleSet,
    deduction: RemarkDeduction,
    remarks: u8,
    warnings: u8,
) -> i16 {
    let sets = remarks / REMARKS_PER_POINT;
    let sets = match (rules, deduction) {
        (RuleSet::FullLight | RuleSet::LightLow, RemarkDeduction::Once) => sets.min(1),
        _ => sets,
    };
    i16::from(sets) + i16::from(warnings)
}

/// `effective` under the setup's rules and remark deduction.
pub fn effective_in(setup: &BoutSetup, points: u8, remarks: u8, warnings: u8) -> i16 {
    i16::from(points) - penalty_points(setup.rules, setup.remark_deduction, remarks, warnings)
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

/// A + or − panel button (03-sparring-2).
pub(crate) fn on_panel(
    e: &mut Engine,
    side: Side,
    kind: PenaltyKind,
    cancel: bool,
    out: &mut Vec<Output>,
) -> Result<(), IgnoreReason> {
    if e.state.mode.is_tul_like() {
        return Err(IgnoreReason::NotInThisMode);
    }
    match e.phase {
        Phase::Paused { .. } => Err(IgnoreReason::Paused),
        Phase::Awaiting(_) => Err(IgnoreReason::NotInThisPhase),
        Phase::Finished => Err(IgnoreReason::Finished),
        Phase::Break if team::refuses_score(&e.state) => Err(IgnoreReason::NotInThisPhase),
        Phase::Setup | Phase::Ready | Phase::Running | Phase::Break => {
            penalty(e, side, kind, if cancel { -1 } else { 1 }, out)
        }
    }
}

/// Adds (`delta > 0`) or takes back one remark or warning. In a team fight a disqualifying addition
/// closes the fight (the third warning was not recorded there); in personal sparring it decides the
/// bout at once and the clock runs on until `Stop` (03-sparring-5). While that loss holds, a penalty
/// that would take the winner over the limit too is refused, ответ заказчика: «тут уже председатель
/// сам останавливает, как только хотя бы 1 из них получил 3 и присуждает победу». So one side only is
/// ever over the limit, and the rules layer reads the loss from a single frame.
pub(crate) fn penalty(
    e: &mut Engine,
    side: Side,
    kind: PenaltyKind,
    delta: i8,
    out: &mut Vec<Output>,
) -> Result<(), IgnoreReason> {
    let s = e.state.side(side);
    let (mut remarks, mut warnings) = (s.remarks, s.warnings);
    let counter = match kind {
        PenaltyKind::Remark => &mut remarks,
        PenaltyKind::Warning => &mut warnings,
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
    let disqualifies = delta > 0 && penalty_disqualifies(e.setup.rules, remarks, warnings);
    let the_winner = decision::loss_holds(e) && e.outcome.is_some_and(|o| o.winner == side);
    if the_winner && disqualifies {
        return Err(IgnoreReason::Finished);
    }
    let s = e.state.side_mut(side);
    s.remarks = remarks;
    s.warnings = warnings;
    if e.state.mode == Mode::TeamSparring && disqualifies {
        team::fighter_lost(e, side, disqualification_reason(remarks, warnings));
        out.push(Output::Sound(SoundCue::Stop));
    } else {
        decision::after_scoring_change(e);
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

/// The winner whose disqualification votes these are, if they are exactly those.
pub(crate) fn disqualification_winner(votes: Votes) -> Option<Side> {
    Side::BOTH
        .into_iter()
        .find(|side| votes == votes_on_disqualification(*side))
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
    use crate::engine::{Awaiting, PauseCause, Resume};
    use crate::input::{Input, OperatorInput, TkButton};
    use crate::setup::{BoutSetup, ROUND_PRESETS};
    use crate::test_support::{eng, pt, reason, rk, tk, wn};
    use crate::types::{BoutState, ClockTime, RoundKind, Ticks};

    /// Ответ заказчика: «так и должны быть, так как 3 замечания дают общий минус 1б, а каждое
    /// предупреждение дает минус 1б сразу».
    #[test]
    fn three_remarks_take_one_point_and_each_warning_takes_one_at_once() {
        for (remarks, warnings, taken) in [
            (2, 0, 0),
            (3, 0, 1),
            (6, 0, 2),
            (0, 1, 1),
            (0, 2, 2),
            (6, 2, 4),
        ] {
            for points in [0u8, 1, 5] {
                assert_eq!(
                    effective(points, remarks, warnings),
                    i16::from(points) - taken,
                    "{points} {remarks} {warnings}"
                );
            }
        }
        assert_eq!(effective(0, 3, 0), -1);
        assert_eq!(effective(1, 6, 2), -3);

        // On the cards: Red has 1 on the first, 0 on the others; the cells stay raw.
        let votes = |red, draw, blue| Votes { red, draw, blue };
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        rk(&mut e, Side::Red);
        rk(&mut e, Side::Red);
        assert_eq!(e.state().votes, votes(1, 3, 0));
        rk(&mut e, Side::Red);
        assert_eq!(e.state().votes, votes(0, 1, 3));
        for _ in 0..3 {
            rk(&mut e, Side::Red);
        }
        assert_eq!(e.state().votes, votes(0, 0, 4));
        assert_eq!(e.state().red.points[0], 1);

        let mut e = eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        wn(&mut e, Side::Red);
        assert_eq!(e.state().votes, votes(0, 1, 3));
        wn(&mut e, Side::Red);
        assert_eq!(e.state().votes, votes(0, 0, 4));
        assert_eq!(e.state().red.points[0], 1);
    }

    fn take_back(e: &mut Engine, side: Side, kind: PenaltyKind) -> Vec<Output> {
        e.apply(Input::Penalty {
            side,
            kind,
            cancel: true,
        })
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
    fn nine_remarks_deduct_three_points_and_decide_in_full_light() {
        assert_eq!(effective(10, 9, 0), 7);
        assert!(penalty_disqualifies(RuleSet::FullLight, 9, 0));
        assert!(penalty_disqualifies(RuleSet::LightLow, 9, 0));
        let mut e = fl();
        for _ in 0..9 {
            rk(&mut e, Side::Blue);
        }
        assert_eq!(e.phase(), Phase::Running);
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
    fn the_minus_button_takes_a_penalty_back() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        rk(&mut e, Side::Red);
        take_back(&mut e, Side::Red, PenaltyKind::Remark);
        assert_eq!(e.state().red.remarks, 0);
        assert_eq!(
            reason(&take_back(&mut e, Side::Red, PenaltyKind::Remark)),
            IgnoreReason::NothingToCancel
        );
        wn(&mut e, Side::Blue);
        take_back(&mut e, Side::Blue, PenaltyKind::Warning);
        assert_eq!(e.state().blue.warnings, 0);
    }

    #[test]
    fn third_warning_decides_with_four_votes_and_stop_ends_it() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        for _ in 0..3 {
            wn(&mut e, Side::Blue);
        }
        assert_eq!(e.phase(), Phase::Running);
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
        assert!(e.state().flags.main_timer_running);
        tk(&mut e, TkButton::Stop);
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
        e.advance(Ticks(12_000));
        e.apply(Input::Operator(OperatorInput::DisqualifyFighter {
            side: Side::Blue,
        }));
        assert_eq!(e.phase(), Phase::Finished);
        assert!(!e.state().flags.in_break);
    }

    #[test]
    fn a_decided_loss_in_a_break_keeps_the_break() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        for _ in 0..3 {
            wn(&mut e, Side::Blue);
        }
        assert_eq!(e.phase(), Phase::Break);
        assert!(e.state().flags.in_break);
        assert!(e.outcome().is_some());
    }

    #[test]
    fn the_operators_disqualification_sounds_stop_once_and_a_third_warning_none() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        let count = |out: &[Output]| {
            out.iter()
                .filter(|o| **o == Output::Sound(SoundCue::Stop))
                .count()
        };
        wn(&mut e, Side::Red);
        wn(&mut e, Side::Red);
        assert_eq!(count(&wn(&mut e, Side::Red)), 0);
        let out = e.apply(Input::Operator(OperatorInput::DisqualifyFighter {
            side: Side::Red,
        }));
        assert_eq!(count(&out), 1);
    }

    // ---- restore of an operator's disqualification (T9c) ----

    fn dq(e: &mut Engine, side: Side) {
        e.apply(Input::Operator(OperatorInput::DisqualifyFighter { side }));
    }

    /// 1:00 x 1.
    fn one_round() -> Engine {
        Engine::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap()
    }

    fn assert_stays_disqualified(state: BoutState, fresh: Engine, winner: Side) {
        let mut e = fresh;
        e.restore(state);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner,
                by: WinBy::Disqualification
            })
        );
        assert!(!e.state().flags.main_timer_running);
        assert_eq!(e.advance(Ticks(e.now().0 + 10_000)), vec![]);
    }

    #[test]
    fn restored_disqualification_stays_finished_in_every_sparring_phase() {
        let mut setup = one_round();
        dq(&mut setup, Side::Blue);

        let mut running = one_round();
        tk(&mut running, TkButton::Start);
        running.advance(Ticks(1_000));
        pt(&mut running, 1, Side::Red, 1);
        dq(&mut running, Side::Blue);

        let mut ready_at_zero = eng();
        tk(&mut ready_at_zero, TkButton::Start);
        ready_at_zero.state_mut().timer = ClockTime::ZERO;
        ready_at_zero.phase = Phase::Ready;
        dq(&mut ready_at_zero, Side::Blue);

        let mut in_break = eng();
        tk(&mut in_break, TkButton::Start);
        in_break.advance(Ticks(12_000));
        dq(&mut in_break, Side::Blue);

        let mut paused = one_round();
        tk(&mut paused, TkButton::Start);
        tk(&mut paused, TkButton::Doctor);
        dq(&mut paused, Side::Blue);

        for original in [setup, running, ready_at_zero, in_break, paused] {
            assert_stays_disqualified(original.state().clone(), eng(), Side::Red);
            assert_stays_disqualified(original.state().clone(), original, Side::Red);
        }
    }

    #[test]
    fn restored_disqualification_stays_finished_in_extra_time() {
        let mut waiting = one_round();
        tk(&mut waiting, TkButton::Start);
        waiting.advance(Ticks(6_000));
        assert_eq!(waiting.phase(), Phase::Awaiting(Awaiting::ExtraRound));

        let mut extra = waiting.clone();
        tk(&mut extra, TkButton::Start);

        let mut first_action = extra.clone();
        first_action.advance(Ticks(12_000));
        tk(&mut first_action, TkButton::Start);
        assert_eq!(first_action.state().round_kind, RoundKind::FirstTechnical);

        let mut forced = eng();
        tk(&mut forced, TkButton::Start);
        tk(&mut forced, TkButton::FirstTechnical);

        for mut original in [waiting, extra, first_action, forced] {
            dq(&mut original, Side::Red);
            assert_stays_disqualified(original.state().clone(), eng(), Side::Blue);
        }
    }

    #[test]
    fn restored_disqualification_with_the_same_cards_cannot_be_told_and_resumes() {
        // The cards already read 4-0-0, the votes a disqualification writes, so the snapshot equals
        // a round in progress. The journal is the authority on such a bout's result.
        let mut e = one_round();
        tk(&mut e, TkButton::Start);
        for judge in 1..=4 {
            pt(&mut e, judge, Side::Red, 1);
        }
        dq(&mut e, Side::Blue);
        assert_eq!(e.phase(), Phase::Finished);
        let snapshot = e.state().clone();
        let mut restored = one_round();
        restored.restore(snapshot);
        assert_eq!(
            restored.phase(),
            Phase::Paused {
                cause: PauseCause::Button,
                resume_to: Resume::Round
            }
        );
        assert_eq!(restored.outcome(), None);
    }

    #[test]
    fn other_votes_differing_from_the_cards_are_not_a_disqualification() {
        let mut s = BoutState::blank(Mode::Sparring);
        s.timer = ClockTime {
            minutes: 0,
            seconds: 30,
        };
        s.votes = Votes {
            red: 3,
            draw: 1,
            blue: 0,
        };
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.outcome(), None);
        assert!(matches!(e.phase(), Phase::Paused { .. }));
    }

    #[test]
    fn restored_disqualification_stays_finished_in_tul_like_modes() {
        for mode in [Mode::Tul, Mode::TeamTul, Mode::TraditionalSparring] {
            let fresh =
                || Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(mode)).unwrap();
            let mut e = fresh();
            tk(&mut e, TkButton::Start);
            dq(&mut e, Side::Red);
            let snapshot = e.state().clone();
            assert_stays_disqualified(snapshot.clone(), fresh(), Side::Blue);
            assert_stays_disqualified(snapshot, e, Side::Blue);
        }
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

    // ---- the tournament's remark deduction ----

    #[test]
    fn once_takes_the_first_three_remarks_only_and_only_in_full_light() {
        use RemarkDeduction::{EachTime, Once};
        for (rules, deduction, remarks, warnings, taken) in [
            (RuleSet::FullLight, Once, 2, 0, 0),
            (RuleSet::FullLight, Once, 3, 0, 1),
            (RuleSet::FullLight, Once, 6, 1, 2),
            (RuleSet::LightLow, Once, 9, 0, 1),
            (RuleSet::FullLight, EachTime, 6, 1, 3),
            (RuleSet::Standard, Once, 6, 0, 2),
        ] {
            assert_eq!(
                penalty_points(rules, deduction, remarks, warnings),
                taken,
                "{rules:?} {deduction:?} {remarks} {warnings}"
            );
        }
        // The disqualification counts every set whatever the deduction (core's
        // `penalties_disqualify`).
        assert!(penalty_disqualifies(RuleSet::FullLight, 9, 0));
    }

    /// Red 2 on judge 1 and six remarks: under `Once` judge 1 stays Red's, under `EachTime` level.
    fn full_light_cards(deduction: RemarkDeduction) -> (Votes, crate::DerivedResult) {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_rules(RuleSet::FullLight)
            .with_remark_deduction(deduction);
        let mut e = Engine::new(setup.clone()).unwrap();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 2);
        for _ in 0..6 {
            rk(&mut e, Side::Red);
        }
        assert_eq!(e.phase(), Phase::Running);
        let states = vec![e.state().clone()];
        let derived = crate::derive(&setup, crate::DevicePointStorage::Raw, &states);
        (e.state().votes, derived)
    }

    /// The engine models the box, whose firmware knows no rules: its votes take every set. The
    /// rules layer, which writes the result, follows the tournament.
    #[test]
    fn once_is_the_rules_layers_and_the_engine_keeps_each_time() {
        let votes = |red, draw, blue| Votes { red, draw, blue };
        let (engine, derived) = full_light_cards(RemarkDeduction::Once);
        assert_eq!(engine, votes(0, 1, 3));
        assert_eq!(derived.votes, votes(1, 0, 3));
        assert_eq!(derived.true_points[0], [1, -1, -1, -1]);
        assert_eq!(derived.raw_points[0], [2, 0, 0, 0]);
        let (engine, derived) = full_light_cards(RemarkDeduction::EachTime);
        assert_eq!(engine, votes(0, 1, 3));
        assert_eq!(derived.votes, votes(0, 1, 3));
    }

    #[test]
    fn a_setup_written_before_the_deduction_reads_as_each_time() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::FullLight);
        let mut json = serde_json::to_value(&setup).unwrap();
        json.as_object_mut().unwrap().remove("remark_deduction");
        let back: BoutSetup = serde_json::from_value(json).unwrap();
        assert_eq!(back.remark_deduction, RemarkDeduction::EachTime);
        assert_eq!(back, setup);
    }
}
