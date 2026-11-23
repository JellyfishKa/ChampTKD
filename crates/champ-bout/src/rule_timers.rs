//! Rule timers of 09-judging-rules 2.6. Knows nothing of `Engine`, so stage 3 can run a
//! `RuleClock` beside a real device.

use serde::{Deserialize, Serialize};

use crate::input::IgnoreReason;
use crate::setup::{
    RULE_COACH_SECONDS, RULE_EQUIPMENT_SECONDS, RULE_MEDICAL_SECONDS, RULE_NO_SHOW_SECONDS,
};
use crate::types::Side;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuleTimerKind {
    NoShow,
    CoachReplacement,
    Medical,
    Equipment,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleClock {
    active: Option<(RuleTimerKind, Side, u16)>,
    /// Seconds of medical time spent per side (Red, Blue); cumulative per bout, ответ заказчика: «на
    /// бой у каждого спортсмена (у каждого есть 3мин на врача)».
    medical_used: [u16; 2],
    #[serde(default)]
    paused: bool,
}

impl RuleClock {
    pub fn new() -> RuleClock {
        RuleClock::default()
    }

    /// Returns the seconds on the clock. Medical continues from what is left for that side;
    /// none left → `RuleTimerExhausted`; a timer already active → `ExtraTimerActive`.
    pub fn start(&mut self, kind: RuleTimerKind, side: Side) -> Result<u16, IgnoreReason> {
        if self.active.is_some() {
            return Err(IgnoreReason::ExtraTimerActive);
        }
        let seconds = match kind {
            RuleTimerKind::NoShow => RULE_NO_SHOW_SECONDS,
            RuleTimerKind::CoachReplacement => RULE_COACH_SECONDS,
            RuleTimerKind::Equipment => RULE_EQUIPMENT_SECONDS,
            RuleTimerKind::Medical => self.medical_remaining(side),
        };
        if seconds == 0 {
            return Err(IgnoreReason::RuleTimerExhausted);
        }
        self.active = Some((kind, side, seconds));
        self.paused = false;
        Ok(seconds)
    }

    /// One second passed. `Some` when the active timer reaches 0.
    pub fn on_second(&mut self) -> Option<(RuleTimerKind, Side)> {
        if self.paused {
            return None;
        }
        let (kind, side, remaining) = self.active.as_mut()?;
        let (kind, side) = (*kind, *side);
        *remaining = remaining.saturating_sub(1);
        let expired = *remaining == 0;
        if kind == RuleTimerKind::Medical {
            self.medical_used[side.index()] += 1;
        }
        if expired {
            self.active = None;
            return Some((kind, side));
        }
        None
    }

    /// Keeps the medical remainder.
    pub fn stop(&mut self) {
        self.active = None;
        self.paused = false;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = self.active.is_some() && paused;
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn active(&self) -> Option<(RuleTimerKind, Side, u16)> {
        self.active
    }

    pub fn medical_remaining(&self, side: Side) -> u16 {
        RULE_MEDICAL_SECONDS.saturating_sub(self.medical_used[side.index()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::*;
    use crate::input::*;
    use crate::test_support::{eng, reason, tk};
    use crate::types::*;

    fn rule_input(kind: RuleTimerKind, side: Side) -> Input {
        Input::Operator(OperatorInput::RuleTimer { kind, side })
    }

    #[test]
    fn rule_timer_durations() {
        let mut c = RuleClock::new();
        assert_eq!(c.start(RuleTimerKind::NoShow, Side::Red), Ok(60));
        c.stop();
        assert_eq!(c.start(RuleTimerKind::CoachReplacement, Side::Red), Ok(120));
        c.stop();
        assert_eq!(c.start(RuleTimerKind::Equipment, Side::Red), Ok(180));
        assert_eq!(
            c.start(RuleTimerKind::Medical, Side::Blue),
            Err(IgnoreReason::ExtraTimerActive)
        );
    }

    #[test]
    fn medical_is_cumulative_per_side_and_continues_from_remainder() {
        let mut c = RuleClock::new();
        c.start(RuleTimerKind::Medical, Side::Red).unwrap();
        for _ in 0..100 {
            assert_eq!(c.on_second(), None);
        }
        c.stop();
        assert_eq!(c.medical_remaining(Side::Red), 80);
        assert_eq!(c.medical_remaining(Side::Blue), 180);
        assert_eq!(c.start(RuleTimerKind::Medical, Side::Red), Ok(80));
        for _ in 0..79 {
            assert_eq!(c.on_second(), None);
        }
        assert_eq!(c.on_second(), Some((RuleTimerKind::Medical, Side::Red)));
        assert_eq!(
            c.start(RuleTimerKind::Medical, Side::Red),
            Err(IgnoreReason::RuleTimerExhausted)
        );
    }

    #[test]
    fn active_reports_the_running_timer() {
        let mut c = RuleClock::new();
        assert_eq!(c.active(), None);
        c.start(RuleTimerKind::Equipment, Side::Blue).unwrap();
        assert_eq!(
            c.active(),
            Some((RuleTimerKind::Equipment, Side::Blue, 180))
        );
        c.on_second();
        assert_eq!(
            c.active(),
            Some((RuleTimerKind::Equipment, Side::Blue, 179))
        );
        c.stop();
        assert_eq!(c.active(), None);
    }

    #[test]
    fn expired_timer_is_no_longer_active_and_a_new_one_can_start() {
        let mut c = RuleClock::new();
        c.start(RuleTimerKind::NoShow, Side::Red).unwrap();
        for _ in 0..59 {
            assert_eq!(c.on_second(), None);
        }
        assert_eq!(c.on_second(), Some((RuleTimerKind::NoShow, Side::Red)));
        assert_eq!(c.active(), None);
        assert_eq!(c.on_second(), None);
        assert_eq!(c.start(RuleTimerKind::NoShow, Side::Red), Ok(60));
    }

    #[test]
    fn only_medical_spends_the_medical_allowance() {
        let mut c = RuleClock::new();
        c.start(RuleTimerKind::Equipment, Side::Red).unwrap();
        c.on_second();
        c.stop();
        assert_eq!(c.medical_remaining(Side::Red), RULE_MEDICAL_SECONDS);
    }

    #[test]
    fn rule_timer_pauses_engine_and_does_not_end_the_bout() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(1000));
        e.apply(rule_input(RuleTimerKind::CoachReplacement, Side::Blue));
        assert_eq!(
            e.phase(),
            Phase::Paused {
                cause: PauseCause::Extra(ExtraTimerKind::Rule(
                    RuleTimerKind::CoachReplacement,
                    Side::Blue
                )),
                resume_to: Resume::Round
            }
        );
        assert_eq!(
            e.extra_timer(),
            Some((
                ExtraTimerKind::Rule(RuleTimerKind::CoachReplacement, Side::Blue),
                120
            ))
        );
        assert!(e.state().flags.extra_timer_running);
        assert!(!e.state().flags.main_timer_running);
        let out = e.advance(Ticks(1000 + 120 * 100));
        assert!(out.contains(&Output::RuleTimerExpired {
            kind: RuleTimerKind::CoachReplacement,
            side: Side::Blue
        }));
        assert_eq!(e.outcome(), None);
        assert_eq!(
            e.state().timer,
            ClockTime {
                minutes: 1,
                seconds: 50
            }
        );
        assert_eq!(
            e.phase(),
            Phase::Paused {
                cause: PauseCause::Button,
                resume_to: Resume::Round
            }
        );
        assert_eq!(e.extra_timer(), None);
        assert!(!e.state().flags.extra_timer_running);
    }

    #[test]
    fn no_show_timer_runs_before_the_bout() {
        let mut e = eng();
        e.apply(rule_input(RuleTimerKind::NoShow, Side::Red));
        assert_eq!(
            e.phase(),
            Phase::Paused {
                cause: PauseCause::Extra(ExtraTimerKind::Rule(RuleTimerKind::NoShow, Side::Red)),
                resume_to: Resume::Ready
            }
        );
        assert_eq!(
            e.extra_timer(),
            Some((ExtraTimerKind::Rule(RuleTimerKind::NoShow, Side::Red), 60))
        );
        let out = e.advance(Ticks(60 * 100));
        assert!(out.contains(&Output::RuleTimerExpired {
            kind: RuleTimerKind::NoShow,
            side: Side::Red
        }));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Ready);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
    }

    #[test]
    fn rule_timer_durations_ignore_the_setup_presets() {
        let mut e = eng(); // 9 11: equipment 60 s
        e.apply(rule_input(RuleTimerKind::Equipment, Side::Red));
        assert_eq!(
            e.extra_timer(),
            Some((
                ExtraTimerKind::Rule(RuleTimerKind::Equipment, Side::Red),
                RULE_EQUIPMENT_SECONDS
            ))
        );
    }

    #[test]
    fn rule_timer_expiry_has_no_cue() {
        let mut e = eng();
        e.apply(rule_input(RuleTimerKind::NoShow, Side::Red));
        let out = e.advance(Ticks(60 * 100));
        assert!(!out.iter().any(|o| matches!(o, Output::Sound(_))));
    }

    #[test]
    fn rule_timer_runs_in_any_mode() {
        for mode in [
            Mode::Sparring,
            Mode::Tul,
            Mode::TeamTul,
            Mode::TraditionalSparring,
        ] {
            let mut e = Engine::new(
                crate::setup::BoutSetup::sparring(crate::setup::ROUND_PRESETS[0]).with_mode(mode),
            )
            .unwrap();
            tk(&mut e, TkButton::Start);
            e.apply(rule_input(RuleTimerKind::CoachReplacement, Side::Red));
            let out = e.advance(Ticks(120 * 100));
            assert!(out.contains(&Output::RuleTimerExpired {
                kind: RuleTimerKind::CoachReplacement,
                side: Side::Red
            }));
        }
    }

    #[test]
    fn rule_timer_in_break_and_button_pause_keeps_the_resume_target() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        e.apply(rule_input(RuleTimerKind::NoShow, Side::Red));
        let breaking = Phase::Paused {
            cause: PauseCause::Extra(ExtraTimerKind::Rule(RuleTimerKind::NoShow, Side::Red)),
            resume_to: Resume::Break,
        };
        assert_eq!(e.phase(), breaking);

        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        tk(&mut e, TkButton::Pause);
        e.apply(rule_input(RuleTimerKind::NoShow, Side::Red));
        assert_eq!(e.phase(), breaking);
    }

    #[test]
    fn rule_timer_from_ready_returns_to_ready() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::RoundAbort);
        e.apply(rule_input(RuleTimerKind::Equipment, Side::Red));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Ready);
    }

    #[test]
    fn rule_timer_ignored_while_an_extra_timer_runs_and_in_finished() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Doctor);
        assert_eq!(
            reason(&e.apply(rule_input(RuleTimerKind::NoShow, Side::Red))),
            IgnoreReason::NotInThisPhase
        );

        let mut e = eng();
        e.apply(rule_input(RuleTimerKind::NoShow, Side::Red));
        assert_eq!(
            reason(&e.apply(rule_input(RuleTimerKind::Equipment, Side::Red))),
            IgnoreReason::NotInThisPhase
        );

        let mut e = Engine::new(crate::setup::BoutSetup::sparring(
            crate::setup::ROUND_PRESETS[5],
        ))
        .unwrap();
        tk(&mut e, TkButton::Start);
        crate::test_support::pt(&mut e, 1, Side::Red, 1);
        crate::test_support::pt(&mut e, 2, Side::Red, 1);
        e.advance(Ticks(6_000));
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(
            reason(&e.apply(rule_input(RuleTimerKind::NoShow, Side::Red))),
            IgnoreReason::NotInThisPhase
        );
    }

    #[test]
    fn doctor_button_ignored_while_a_rule_timer_runs() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.apply(rule_input(RuleTimerKind::NoShow, Side::Red));
        assert_eq!(
            reason(&tk(&mut e, TkButton::Doctor)),
            IgnoreReason::ExtraTimerActive
        );
    }

    #[test]
    fn start_stops_a_medical_timer_and_the_remainder_carries_on() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.apply(rule_input(RuleTimerKind::Medical, Side::Red));
        e.advance(Ticks(10 * 100));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.extra_timer(), None);
        e.apply(rule_input(RuleTimerKind::Medical, Side::Red));
        assert_eq!(
            e.extra_timer(),
            Some((ExtraTimerKind::Rule(RuleTimerKind::Medical, Side::Red), 170))
        );
    }

    #[test]
    fn a_new_bout_restores_the_medical_allowance_of_both() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.apply(rule_input(RuleTimerKind::Medical, Side::Red));
        e.advance(Ticks(10 * 100));
        tk(&mut e, TkButton::Start);
        e.apply(rule_input(RuleTimerKind::Medical, Side::Blue));
        e.advance(Ticks(30 * 100));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.rule_clock.medical_remaining(Side::Red), 170);
        assert_eq!(e.rule_clock.medical_remaining(Side::Blue), 160);
        e.apply(Input::Operator(OperatorInput::DisqualifyFighter {
            side: Side::Red,
        }));
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Setup);
        for side in Side::BOTH {
            assert_eq!(e.rule_clock.medical_remaining(side), RULE_MEDICAL_SECONDS);
        }
    }

    #[test]
    fn exhausted_medical_allowance_is_ignored_and_changes_nothing() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.apply(rule_input(RuleTimerKind::Medical, Side::Red));
        let out = e.advance(Ticks(180 * 100));
        assert!(out.contains(&Output::RuleTimerExpired {
            kind: RuleTimerKind::Medical,
            side: Side::Red
        }));
        tk(&mut e, TkButton::Start);
        assert_eq!(
            reason(&e.apply(rule_input(RuleTimerKind::Medical, Side::Red))),
            IgnoreReason::RuleTimerExhausted
        );
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.extra_timer(), None);
        e.apply(rule_input(RuleTimerKind::Medical, Side::Blue));
        assert_eq!(
            e.extra_timer(),
            Some((
                ExtraTimerKind::Rule(RuleTimerKind::Medical, Side::Blue),
                180
            ))
        );
    }
}
