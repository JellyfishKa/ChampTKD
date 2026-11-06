//! Manual mode: the operator drives the same engine by hand, with validated edits on top of the
//! presses of the box.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::device::{
    output_events, Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, DeviceKind,
    JudgingDevice, LinkEvent,
};
use crate::engine::{Edit, EditError, Engine};
use crate::input::{Input, Output};
use crate::setup::{BoutSetup, SetupError};
use crate::types::Ticks;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManualAction {
    Press(Input),
    Edit(Edit),
}

/// A device with no hardware behind it: always connected, and the operator may also type the
/// board in. It is the operator's emergency tool, so a new setup replaces the bout in any phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualDevice {
    engine: Engine,
    queue: VecDeque<DeviceEvent>,
    now: Ticks,
}

impl ManualDevice {
    /// Connected at once: the queue holds the link event and the power-on frame (ruling T12a).
    pub fn new(setup: BoutSetup) -> Result<ManualDevice, SetupError> {
        let engine = Engine::new(setup)?;
        let mut device = ManualDevice {
            engine,
            queue: VecDeque::new(),
            now: Ticks(0),
        };
        device
            .queue
            .push_back(DeviceEvent::Link(LinkEvent::Connected(device.info())));
        device
            .queue
            .push_back(DeviceEvent::State(device.engine.power_on_frame()));
        Ok(device)
    }

    /// Advances to `at`, then presses or edits. A refused edit still leaves the clock at `at`.
    pub fn act(&mut self, action: ManualAction, at: Ticks) -> Result<Vec<Output>, EditError> {
        let mut out = self.advance(at);
        let applied = match action {
            ManualAction::Press(input) => self.engine.apply(input),
            ManualAction::Edit(edit) => self.engine.edit(edit)?,
        };
        self.queue.extend(output_events(&applied));
        out.extend(applied);
        Ok(out)
    }

    pub fn advance(&mut self, until: Ticks) -> Vec<Output> {
        self.now = self.now.max(until);
        let out = self.engine.advance(until);
        self.queue.extend(output_events(&out));
        out
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }
}

impl JudgingDevice for ManualDevice {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Manual,
            description: "Manual entry".to_string(),
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: true,
        }
    }

    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
        match cmd {
            DeviceCommand::SetupBout(setup) => {
                let mut engine = Engine::new(setup)?;
                engine.advance(self.now);
                self.engine = engine;
                self.queue
                    .push_back(DeviceEvent::State(self.engine.power_on_frame()));
            }
            DeviceCommand::RestoreState(state) => {
                self.engine.restore(state.clone());
                let normalised = self.engine.state().clone();
                self.queue.push_back(DeviceEvent::State(state.clone()));
                if normalised != state {
                    self.queue.push_back(DeviceEvent::State(normalised));
                }
            }
        }
        Ok(())
    }

    fn poll(&mut self) -> Option<DeviceEvent> {
        self.queue.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Phase, WinBy};
    use crate::input::{JudgeButton, OperatorInput, TkButton};
    use crate::rule_timers::RuleTimerKind;
    use crate::setup::{RuleSet, ROUND_PRESETS, RULE_NO_SHOW_SECONDS};
    use crate::tul::TUL_START_TENTHS;
    use crate::types::{BoutState, ClockTime, JudgeId, Mode, SoundCue, Votes, TICKS_PER_SECOND};
    use crate::Side;

    fn sparring() -> ManualDevice {
        ManualDevice::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap()
    }

    fn press(m: &mut ManualDevice, input: Input, at: u64) -> Vec<Output> {
        m.act(ManualAction::Press(input), Ticks(at)).unwrap()
    }

    fn start(m: &mut ManualDevice, at: u64) {
        press(m, Input::Timekeeper(TkButton::Start), at);
    }

    fn edit(m: &mut ManualDevice, e: Edit) -> Result<Vec<Output>, EditError> {
        m.act(ManualAction::Edit(e), Ticks(0))
    }

    fn judge(n: u8) -> JudgeId {
        JudgeId::new(n).unwrap()
    }

    fn drain(m: &mut ManualDevice) -> Vec<DeviceEvent> {
        std::iter::from_fn(|| m.poll()).collect()
    }

    #[test]
    fn new_is_connected_and_shows_the_power_on_frame() {
        let mut m = sparring();
        assert_eq!(
            drain(&mut m),
            vec![
                DeviceEvent::Link(LinkEvent::Connected(m.info())),
                DeviceEvent::State(BoutState::blank(Mode::Sparring)),
            ]
        );
        assert_eq!(m.info().kind, DeviceKind::Manual);
        assert_eq!(
            m.capabilities(),
            Capabilities {
                accepts_setup: true,
                accepts_restore: true
            }
        );
    }

    #[test]
    fn manual_presses_drive_same_engine() {
        let mut m = sparring();
        start(&mut m, 0);
        press(
            &mut m,
            Input::Judge {
                judge: judge(1),
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 3,
                },
            },
            5,
        );
        assert_eq!(m.engine().state().red.points, [3, 0, 0, 0, 0]);
        assert_eq!(m.engine().phase(), Phase::Running);
        let states = drain(&mut m)
            .into_iter()
            .filter(|e| matches!(e, DeviceEvent::State(_)))
            .count();
        // The power-on frame, Start (the timer flag lights) and the press.
        assert_eq!(states, 3);
    }

    #[test]
    fn edit_points_and_timer() {
        let mut m = sparring();
        edit(
            &mut m,
            Edit::Points {
                side: Side::Blue,
                judge: judge(2),
                value: 7,
            },
        )
        .unwrap();
        edit(
            &mut m,
            Edit::Timer(ClockTime {
                minutes: 0,
                seconds: 45,
            }),
        )
        .unwrap();
        assert_eq!(m.engine().state().blue.points[1], 7);
        assert_eq!(
            m.engine().state().timer,
            ClockTime {
                minutes: 0,
                seconds: 45
            }
        );
        assert_eq!(
            m.engine().state().votes,
            Votes {
                red: 0,
                draw: 3,
                blue: 1
            }
        );
        let events = drain(&mut m);
        assert_eq!(
            events.last(),
            Some(&DeviceEvent::State(m.engine().state().clone()))
        );
    }

    #[test]
    fn edit_rejections() {
        let mut m = sparring();
        let before = m.engine().state().clone();
        let points = Edit::Points {
            side: Side::Red,
            judge: judge(1),
            value: 100,
        };
        assert_eq!(edit(&mut m, points), Err(EditError::PointsAboveCap(100)));
        assert_eq!(
            edit(&mut m, Edit::Round(3)),
            Err(EditError::RoundOutOfRange(3))
        );
        assert_eq!(
            edit(&mut m, Edit::Round(0)),
            Err(EditError::RoundOutOfRange(0))
        );
        let long = ClockTime {
            minutes: 2,
            seconds: 1,
        };
        assert_eq!(
            edit(&mut m, Edit::Timer(long)),
            Err(EditError::TimerAboveRoundLength(long))
        );
        assert_eq!(
            edit(
                &mut m,
                Edit::Warnings {
                    side: Side::Red,
                    value: 3
                }
            ),
            Err(EditError::PenaltiesWouldEndBout)
        );
        assert_eq!(m.engine().state(), &before);
        assert_eq!(m.engine().phase(), Phase::Setup);
        // The boundary values are fine.
        edit(&mut m, Edit::Round(2)).unwrap();
        edit(
            &mut m,
            Edit::Timer(ClockTime {
                minutes: 2,
                seconds: 0,
            }),
        )
        .unwrap();
    }

    #[test]
    fn break_timer_is_limited_by_the_break_length() {
        let mut m = sparring();
        start(&mut m, 0);
        m.advance(Ticks(120 * TICKS_PER_SECOND + 1));
        assert_eq!(m.engine().phase(), Phase::Break);
        let break_seconds = m.engine().setup().break_seconds;
        let long = ClockTime::from_seconds(break_seconds + 1);
        assert_eq!(
            edit(&mut m, Edit::Timer(long)),
            Err(EditError::TimerAboveRoundLength(long))
        );
        edit(&mut m, Edit::Timer(ClockTime::from_seconds(break_seconds))).unwrap();
    }

    #[test]
    fn full_light_edit_cannot_skip_the_sum_rule() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::FullLight);
        let mut m = ManualDevice::new(setup).unwrap();
        edit(
            &mut m,
            Edit::Warnings {
                side: Side::Red,
                value: 2,
            },
        )
        .unwrap();
        assert_eq!(
            edit(
                &mut m,
                Edit::Remarks {
                    side: Side::Red,
                    value: 3
                }
            ),
            Err(EditError::PenaltiesWouldEndBout)
        );
        assert_eq!(m.engine().state().red.remarks, 0);
        edit(
            &mut m,
            Edit::Remarks {
                side: Side::Red,
                value: 2,
            },
        )
        .unwrap();
        assert_eq!(m.engine().state().red.remarks, 2);
        assert_eq!(m.engine().state().red.warnings, 2);
    }

    #[test]
    fn tul_score_can_be_typed() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul);
        let mut m = ManualDevice::new(setup).unwrap();
        edit(
            &mut m,
            Edit::Points {
                side: Side::Red,
                judge: judge(1),
                value: 96,
            },
        )
        .unwrap();
        assert_eq!(m.engine().state().red.points[0], 96);
        assert_eq!(
            m.engine().state().red.points[1],
            TUL_START_TENTHS,
            "the other cards keep their start score"
        );
        assert_eq!(
            edit(
                &mut m,
                Edit::Points {
                    side: Side::Red,
                    judge: judge(1),
                    value: 101
                }
            ),
            Err(EditError::PointsAboveCap(101))
        );
        // The typed score is what the engine goes on from: a deduction press lowers it.
        press(&mut m, Input::Timekeeper(TkButton::Start), 0);
        press(
            &mut m,
            Input::Judge {
                judge: judge(1),
                button: JudgeButton::Tul {
                    performer: Side::Red,
                    button: crate::input::TulButton::B1,
                },
            },
            1,
        );
        assert!(m.engine().state().red.points[0] < 96);
    }

    #[test]
    fn tul_round_may_go_past_the_meeting() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul);
        let mut m = ManualDevice::new(setup).unwrap();
        edit(&mut m, Edit::Round(3)).unwrap();
        assert_eq!(m.engine().state().round, 3);
        assert_eq!(m.engine().tul().unwrap().current.number, 3);
        assert_eq!(
            edit(&mut m, Edit::Round(100)),
            Err(EditError::RoundOutOfRange(100))
        );
    }

    #[test]
    fn declare_winner_finishes_bout() {
        let mut m = sparring();
        start(&mut m, 0);
        let votes = m.engine().state().votes;
        let out = edit(
            &mut m,
            Edit::DeclareWinner {
                winner: Side::Blue,
                by: WinBy::Operator,
            },
        )
        .unwrap();
        assert_eq!(m.engine().phase(), Phase::Finished);
        assert_eq!(
            m.engine().outcome(),
            Some(crate::Outcome {
                winner: Side::Blue,
                by: WinBy::Operator
            })
        );
        assert_eq!(m.engine().state().votes, votes);
        assert!(!m.engine().state().flags.main_timer_running);
        assert!(out.contains(&Output::Sound(SoundCue::Stop)));
        assert!(matches!(out.last(), Some(Output::StateChanged(_))));
        assert_eq!(edit(&mut m, Edit::Round(1)), Err(EditError::Finished));
        assert_eq!(
            edit(
                &mut m,
                Edit::DeclareWinner {
                    winner: Side::Red,
                    by: WinBy::Operator
                }
            ),
            Err(EditError::Finished)
        );
    }

    #[test]
    fn rule_timer_reasons_can_be_declared() {
        let mut m = sparring();
        press(
            &mut m,
            Input::Operator(OperatorInput::RuleTimer {
                kind: RuleTimerKind::NoShow,
                side: Side::Blue,
            }),
            0,
        );
        let out = m.advance(Ticks(u64::from(RULE_NO_SHOW_SECONDS) * TICKS_PER_SECOND));
        assert!(out.contains(&Output::RuleTimerExpired {
            kind: RuleTimerKind::NoShow,
            side: Side::Blue
        }));
        assert_ne!(m.engine().phase(), Phase::Finished);
        assert_eq!(
            edit(
                &mut m,
                Edit::DeclareWinner {
                    winner: Side::Red,
                    by: WinBy::Votes
                }
            ),
            Err(EditError::NotDeclarable(WinBy::Votes))
        );
        edit(
            &mut m,
            Edit::DeclareWinner {
                winner: Side::Red,
                by: WinBy::NoShow,
            },
        )
        .unwrap();
        assert_eq!(
            m.engine().outcome(),
            Some(crate::Outcome {
                winner: Side::Red,
                by: WinBy::NoShow
            })
        );
    }

    #[test]
    fn only_the_chairs_grounds_are_operator_declared() {
        let declared = [
            WinBy::Disqualification,
            WinBy::NoShow,
            WinBy::EquipmentNotReplaced,
            WinBy::CoachNotReplaced,
            WinBy::MedicalTimeExceeded,
            WinBy::CannotContinueOpponentAtFault,
            WinBy::CannotContinueOwnFault,
            WinBy::BothInjuredOnPoints,
            WinBy::RefusedOfficials,
            WinBy::ProtestDecision,
            WinBy::Operator,
        ];
        let engine_decided = [
            WinBy::Votes,
            WinBy::ExtraRound,
            WinBy::FirstTechnical,
            WinBy::Warnings,
            WinBy::PenaltySum,
            WinBy::MatchScore,
        ];
        assert!(declared.iter().all(|by| by.is_operator_declared()));
        assert!(engine_decided.iter().all(|by| !by.is_operator_declared()));
    }

    #[test]
    fn rule_timers_and_disqualification_are_presses() {
        let mut m = sparring();
        start(&mut m, 0);
        let out = press(
            &mut m,
            Input::Operator(OperatorInput::DisqualifyFighter { side: Side::Red }),
            1,
        );
        assert!(out.contains(&Output::Sound(SoundCue::Stop)));
        assert_eq!(m.engine().phase(), Phase::Finished);
    }

    #[test]
    fn setup_command_allowed_mid_bout_in_manual_mode() {
        let mut m = sparring();
        start(&mut m, 0);
        press(
            &mut m,
            Input::Judge {
                judge: judge(1),
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 2,
                },
            },
            10,
        );
        drain(&mut m);
        m.command(DeviceCommand::SetupBout(BoutSetup::sparring(
            ROUND_PRESETS[1],
        )))
        .unwrap();
        let state = m.engine().state();
        assert_eq!(m.engine().phase(), Phase::Setup);
        assert_eq!(state.red.points, [0; 5]);
        assert_eq!(state.blue.points, [0; 5]);
        assert_eq!(state.round, 1);
        assert_eq!(m.engine().setup().round_seconds, ROUND_PRESETS[1].seconds);
        assert_eq!(
            drain(&mut m),
            vec![DeviceEvent::State(BoutState::blank(Mode::Sparring))]
        );
    }

    #[test]
    fn restore_command_loads_the_state() {
        let mut m = sparring();
        drain(&mut m);
        let mut state = BoutState::blank(Mode::Sparring);
        state.timer = ClockTime {
            minutes: 1,
            seconds: 0,
        };
        state.red.points[0] = 4;
        m.command(DeviceCommand::RestoreState(state.clone()))
            .unwrap();
        assert_eq!(m.engine().state().red.points[0], 4);
        assert_eq!(drain(&mut m).first(), Some(&DeviceEvent::State(state)));
    }
}
