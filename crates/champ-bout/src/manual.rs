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
use crate::journal::Journal;
use crate::rules::{tul_stage, TulCards};
use crate::setup::{BoutSetup, SetupError};
use crate::types::{BoutState, Mode, Ticks};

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
    /// What the clock produced before a refused edit, for the next successful return.
    held: Vec<Output>,
}

impl ManualDevice {
    /// Connected at once: the queue holds the link event and the idle frame.
    pub fn new(setup: BoutSetup) -> Result<ManualDevice, SetupError> {
        let engine = Engine::new(setup)?;
        let mut device = ManualDevice {
            engine,
            queue: VecDeque::new(),
            now: Ticks(0),
            held: Vec::new(),
        };
        device
            .queue
            .push_back(DeviceEvent::Link(LinkEvent::Connected(device.info())));
        device
            .queue
            .push_back(DeviceEvent::State(device.engine.state().clone()));
        Ok(device)
    }

    /// Primary path after a power cut: the same setup; the scores, penalties, round and kind of the
    /// bout's last state, paused; first-tul cards in the engine's memory. The last journalled time
    /// stands on the board as the starting value of the time the operator is asked to set
    /// (`Edit::Timer`). None before a setup.
    pub fn take_over(journal: &Journal) -> Option<Result<ManualDevice, SetupError>> {
        let setup = journal.setup()?.clone();
        Some(ManualDevice::new(setup).map(|mut device| {
            if let Some(state) = journal.state_before_restart() {
                device.engine.restore(state.clone());
                device
                    .engine
                    .seed_tul_memory(&finished_tuls(journal, state));
                device
                    .queue
                    .push_back(DeviceEvent::State(device.engine.state().clone()));
            }
            device
        }))
    }

    /// Advances to `at`, then presses or edits. A refused edit still leaves the clock at `at`, and
    /// what the clock produced comes with the next successful `act` or `advance`.
    pub fn act(&mut self, action: ManualAction, at: Ticks) -> Result<Vec<Output>, EditError> {
        let mut out = self.advance(at);
        let applied = match action {
            ManualAction::Press(input) => self.engine.apply(input),
            ManualAction::Edit(edit) => match self.engine.edit(edit) {
                Ok(applied) => applied,
                Err(refused) => {
                    self.held = out;
                    return Err(refused);
                }
            },
        };
        self.queue.extend(output_events(&applied));
        out.extend(applied);
        Ok(out)
    }

    pub fn advance(&mut self, until: Ticks) -> Vec<Output> {
        self.now = self.now.max(until);
        let fresh = self.engine.advance(until);
        self.queue.extend(output_events(&fresh));
        let mut out = std::mem::take(&mut self.held);
        out.extend(fresh);
        out
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }
}

/// The performances of the open attempt that came before the stage on `state`: the first tul in a
/// second one. A result's board is restored as it stands, and traditional has one board.
fn finished_tuls(journal: &Journal, state: &BoutState) -> Vec<TulCards> {
    if !matches!(state.mode, Mode::Tul | Mode::TeamTul) {
        return Vec::new();
    }
    let before = match tul_stage(state.timer) {
        stage @ 1..=2 => usize::from(stage - 1),
        _ => return Vec::new(),
    };
    journal
        .derived_tul()
        .and_then(|meeting| meeting.attempts.into_iter().last())
        .filter(|attempt| !attempt.concluded)
        .map(|attempt| attempt.performances.into_iter().take(before).collect())
        .unwrap_or_default()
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
                self.held.clear();
                self.queue
                    .push_back(DeviceEvent::State(self.engine.state().clone()));
            }
            DeviceCommand::RestoreState(state) => {
                self.engine.restore(state.clone());
                self.held.clear();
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
    use crate::engine::{Awaiting, Outcome, Phase, Resume, WinBy};
    use crate::guesses::ROUND_END_CUE;
    use crate::input::{JudgeButton, OperatorInput, TkButton, TulButton};
    use crate::journal::{Journal, OperatorAction, RecordBody, UnixMillis};
    use crate::rule_timers::RuleTimerKind;
    use crate::rules::{derive, DevicePointStorage, Verdict};
    use crate::setup::{
        RuleSet, EXTRA_ROUND_SECONDS, ROUND_PRESETS, RULE_NO_SHOW_SECONDS, TEAM_ROUND_PRESETS,
    };
    use crate::tul::TUL_START_TENTHS;
    use crate::types::{
        BoutState, ClockTime, JudgeId, Mode, RoundKind, SoundCue, TeamTally, Votes,
        TICKS_PER_SECOND,
    };
    use crate::Side;

    /// Two tuls through a journal of a manual device: blue 94 in stage 1, red 98 in stage 2 is Red's on
    /// the sums, though stage 2 alone would be Blue's. The second meeting ties, and waits as the engine
    /// does. Its protocol rows hold the engine's number as it stood, and split nothing.
    #[test]
    fn a_journal_of_two_tuls_derives_what_the_engine_decided() {
        let press = |judge: u8, performer: Side| {
            ManualAction::Press(Input::Judge {
                judge: JudgeId::new(judge).unwrap(),
                button: JudgeButton::Tul {
                    performer,
                    button: TulButton::B1,
                },
            })
        };
        let tk = |button: TkButton| ManualAction::Press(Input::Timekeeper(button));
        let meeting = |blue_presses: usize| {
            let setup = BoutSetup::sparring(ROUND_PRESETS[0])
                .with_mode(Mode::Tul)
                .with_tuls(2);
            let mut device = ManualDevice::new(setup.clone()).unwrap();
            let mut journal = Journal::new();
            journal.record_setup(UnixMillis(0), setup);
            let mut actions = vec![tk(TkButton::Start)];
            for judge in 1..=5 {
                actions.extend((0..blue_presses).map(|_| press(judge, Side::Blue)));
            }
            actions.push(tk(TkButton::Start));
            actions.extend((1..=5).map(|judge| press(judge, Side::Red)));
            actions.push(tk(TkButton::Stop));
            for (at, action) in actions.into_iter().enumerate() {
                device.act(action, Ticks(at as u64)).unwrap();
            }
            while let Some(event) = device.poll() {
                if let DeviceEvent::State(state) = event {
                    journal.record_snapshot(UnixMillis(1), state);
                }
            }
            (device, journal)
        };

        let (device, journal) = meeting(3);
        assert_eq!(device.engine().outcome().map(|o| o.winner), Some(Side::Red));
        let derived = journal.derived_tul().unwrap();
        assert_eq!(derived.winner, Some(Side::Red));
        assert!(!derived.another_tul_due);
        assert!(derived.prompts.is_empty(), "{:?}", derived.prompts);
        assert_eq!(derived.attempts.len(), 1);
        assert_eq!(derived.attempts[0].sums, [[198; 5], [194; 5]]);
        let rows = journal.protocol().rows;
        assert_eq!(rows.first().unwrap().round, 1);
        assert_eq!(rows.last().unwrap().round, 2);

        let (device, journal) = meeting(1);
        assert_eq!(
            device.engine().phase(),
            Phase::Awaiting(Awaiting::AnotherTul)
        );
        let derived = journal.derived_tul().unwrap();
        assert_eq!(derived.winner, None);
        assert!(derived.another_tul_due);
        assert_eq!(derived.attempts.len(), 1);
    }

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
    fn new_is_connected_and_shows_the_idle_frame() {
        let mut m = sparring();
        assert_eq!(
            drain(&mut m),
            vec![
                DeviceEvent::Link(LinkEvent::Connected(m.info())),
                DeviceEvent::State(crate::engine::start_of_bout_state(m.engine().setup())),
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
        // The idle frame, Start (the timer flag lights) and the press.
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
        assert_eq!(state.round, ROUND_PRESETS[1].rounds);
        assert_eq!(m.engine().setup().round_seconds, ROUND_PRESETS[1].seconds);
        let idle = state.clone();
        assert_eq!(drain(&mut m), vec![DeviceEvent::State(idle)]);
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

    // ---- a timer typed down to 0:00 ----

    /// 1:00 x 1.
    fn one_round() -> ManualDevice {
        ManualDevice::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap()
    }

    fn team() -> ManualDevice {
        ManualDevice::new(BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring))
            .unwrap()
    }

    fn tk(m: &mut ManualDevice, button: TkButton) -> Vec<Output> {
        let now = m.engine().now().0;
        press(m, Input::Timekeeper(button), now)
    }

    fn point(m: &mut ManualDevice, j: u8, side: Side) {
        let now = m.engine().now().0;
        let input = Input::Judge {
            judge: judge(j),
            button: JudgeButton::Point { side, value: 1 },
        };
        press(m, input, now);
    }

    fn run_for(m: &mut ManualDevice, ticks: u64) -> Vec<Output> {
        let until = m.engine().now().0 + ticks;
        m.advance(Ticks(until))
    }

    fn type_zero(m: &mut ManualDevice) -> Vec<Output> {
        edit(m, Edit::Timer(ClockTime::ZERO)).unwrap()
    }

    fn end_cues(out: &[Output]) -> usize {
        let cue = Output::Sound(ROUND_END_CUE.unwrap());
        out.iter().filter(|o| **o == cue).count()
    }

    fn sounds(out: &[Output]) -> usize {
        out.iter().filter(|o| matches!(o, Output::Sound(_))).count()
    }

    fn won(winner: Side, by: WinBy) -> Option<Outcome> {
        Some(Outcome { winner, by })
    }

    #[test]
    fn a_timer_typed_to_zero_ends_a_running_last_round() {
        let mut m = one_round();
        start(&mut m, 0);
        run_for(&mut m, 5_300);
        let out = type_zero(&mut m);
        assert_eq!(end_cues(&out), 1);
        assert_eq!(m.engine().phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(m.engine().state().timer, ClockTime::ZERO);
        assert!(!m.engine().state().flags.main_timer_running);

        let mut m = one_round();
        start(&mut m, 0);
        point(&mut m, 1, Side::Red);
        point(&mut m, 2, Side::Red);
        let out = type_zero(&mut m);
        assert_eq!(end_cues(&out), 1);
        assert_eq!(m.engine().phase(), Phase::Finished);
        assert_eq!(m.engine().outcome(), won(Side::Red, WinBy::Votes));
    }

    #[test]
    fn a_timer_typed_to_zero_in_an_earlier_round_goes_to_the_break() {
        let mut m = sparring();
        start(&mut m, 0);
        let out = type_zero(&mut m);
        assert_eq!(end_cues(&out), 1);
        assert_eq!(m.engine().phase(), Phase::Break);
        assert_eq!(m.engine().state().round, 1);
    }

    #[test]
    fn a_timer_typed_to_zero_ends_an_extra_round() {
        let mut m = one_round();
        start(&mut m, 0);
        run_for(&mut m, 6_000);
        tk(&mut m, TkButton::Start);
        assert_eq!(m.engine().state().round_kind, RoundKind::Extra);
        let out = type_zero(&mut m);
        assert_eq!(end_cues(&out), 1);
        assert_eq!(
            m.engine().phase(),
            Phase::Awaiting(Awaiting::FirstTechnical)
        );
    }

    #[test]
    fn a_timer_typed_to_zero_closes_a_team_fight() {
        let mut m = team();
        start(&mut m, 0);
        point(&mut m, 1, Side::Red);
        let out = type_zero(&mut m);
        assert_eq!(end_cues(&out), 1);
        assert_eq!(m.engine().phase(), Phase::Break);
        assert_eq!(
            m.engine().state().team,
            Some(TeamTally {
                red: 1,
                blue: 0,
                draws: 3
            })
        );
        assert_eq!(m.engine().fights().len(), 1);
        // The closed fight's cards and votes stay through the break.
        assert_eq!(
            m.engine().state().votes,
            Votes {
                red: 1,
                draw: 3,
                blue: 0
            }
        );
    }

    #[test]
    fn a_pause_at_zero_ends_the_round_when_start_resumes_it() {
        let paused: [fn(&mut ManualDevice); 2] = [
            |m| {
                tk(m, TkButton::Pause);
            },
            |m| {
                tk(m, TkButton::Doctor);
            },
        ];
        for pause in paused {
            let mut m = one_round();
            start(&mut m, 0);
            pause(&mut m);
            let out = type_zero(&mut m);
            assert_eq!(end_cues(&out), 0);
            assert!(matches!(m.engine().phase(), Phase::Paused { .. }));
            let out = tk(&mut m, TkButton::Start);
            assert_eq!(end_cues(&out), 1);
            assert_eq!(m.engine().phase(), Phase::Awaiting(Awaiting::ExtraRound));
            assert_eq!(m.engine().extra_timer(), None);
        }
    }

    #[test]
    fn an_aborted_extra_round_typed_to_zero_gets_its_length_back() {
        let mut m = one_round();
        start(&mut m, 0);
        run_for(&mut m, 6_000);
        tk(&mut m, TkButton::Start);
        tk(&mut m, TkButton::RoundAbort);
        assert_eq!(m.engine().phase(), Phase::Ready);
        type_zero(&mut m);
        tk(&mut m, TkButton::Start);
        assert_eq!(m.engine().phase(), Phase::Running);
        assert_eq!(
            m.engine().state().timer.total_seconds(),
            EXTRA_ROUND_SECONDS
        );
    }

    #[test]
    fn zero_on_a_clock_that_is_no_countdown_ends_nothing() {
        // The first action.
        let mut m = sparring();
        tk(&mut m, TkButton::FirstTechnical);
        tk(&mut m, TkButton::Start);
        assert_eq!(end_cues(&type_zero(&mut m)), 0);
        assert_eq!(m.engine().phase(), Phase::Running);
        tk(&mut m, TkButton::Pause);
        assert_eq!(end_cues(&tk(&mut m, TkButton::Start)), 0);
        assert_eq!(m.engine().phase(), Phase::Running);
        // The stopwatch of traditional sparring counts up. Tul and team tul refuse a typed time.
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring);
        let mut m = ManualDevice::new(setup).unwrap();
        start(&mut m, 0);
        run_for(&mut m, 3_000);
        assert_eq!(end_cues(&type_zero(&mut m)), 0);
        assert_eq!(m.engine().phase(), Phase::Running);
    }

    // ---- a card corrected after the horn ----

    /// Out of time at 1-2-1.
    fn tied_one_two_one() -> ManualDevice {
        let mut m = one_round();
        start(&mut m, 0);
        point(&mut m, 1, Side::Red);
        point(&mut m, 4, Side::Blue);
        run_for(&mut m, 6_000);
        assert_eq!(m.engine().phase(), Phase::Awaiting(Awaiting::ExtraRound));
        m
    }

    fn cell(side: Side, j: u8, value: u8) -> Edit {
        Edit::Points {
            side,
            judge: judge(j),
            value,
        }
    }

    #[test]
    fn a_corrected_card_after_the_last_round_reruns_the_decision() {
        let mut m = tied_one_two_one();
        let out = edit(&mut m, cell(Side::Red, 2, 1)).unwrap();
        assert_eq!(sounds(&out), 0);
        assert!(matches!(out.last(), Some(Output::StateChanged(_))));
        assert_eq!(m.engine().phase(), Phase::Finished);
        assert_eq!(m.engine().outcome(), won(Side::Red, WinBy::Votes));
        let derived = derive(
            m.engine().setup(),
            DevicePointStorage::Raw,
            std::slice::from_ref(m.engine().state()),
        );
        assert_eq!(
            derived.verdict,
            Verdict::Winner(won(Side::Red, WinBy::Votes).unwrap())
        );
    }

    #[test]
    fn a_corrected_card_that_stays_level_keeps_the_wait() {
        let mut m = tied_one_two_one();
        edit(&mut m, cell(Side::Red, 1, 0)).unwrap();
        assert_eq!(m.engine().phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(
            m.engine().state().votes,
            Votes {
                red: 0,
                draw: 3,
                blue: 1
            }
        );
        assert_eq!(m.engine().outcome(), None);
    }

    #[test]
    fn a_corrected_card_after_the_extra_round_reruns_its_decision() {
        let mut m = one_round();
        start(&mut m, 0);
        run_for(&mut m, 6_000);
        tk(&mut m, TkButton::Start);
        tk(&mut m, TkButton::Start);
        point(&mut m, 1, Side::Blue);
        run_for(&mut m, 6_000);
        assert_eq!(
            m.engine().phase(),
            Phase::Awaiting(Awaiting::FirstTechnical)
        );
        let out = edit(&mut m, cell(Side::Blue, 3, 1)).unwrap();
        assert_eq!(sounds(&out), 0);
        assert_eq!(m.engine().outcome(), won(Side::Blue, WinBy::ExtraRound));
    }

    #[test]
    fn a_first_action_sent_by_button_is_not_taken_back_by_a_correction() {
        // From the wait after the last round, and from a stopped first action.
        let mut waiting = tied_one_two_one();
        tk(&mut waiting, TkButton::FirstTechnical);
        let mut stopped = sparring();
        tk(&mut stopped, TkButton::FirstTechnical);
        tk(&mut stopped, TkButton::Start);
        tk(&mut stopped, TkButton::RoundAbort);
        tk(&mut stopped, TkButton::FirstTechnical);
        for mut m in [waiting, stopped] {
            edit(&mut m, cell(Side::Red, 3, 1)).unwrap();
            assert_eq!(
                m.engine().phase(),
                Phase::Awaiting(Awaiting::FirstTechnical)
            );
            assert_eq!(m.engine().outcome(), None);
        }
    }

    #[test]
    fn a_corrected_card_does_not_reopen_a_closed_team_tally() {
        let mut m = team();
        for _ in 0..5 {
            if m.engine().phase() == Phase::Break {
                run_for(&mut m, 100 * TICKS_PER_SECOND);
            }
            tk(&mut m, TkButton::Start);
            run_for(&mut m, 60 * TICKS_PER_SECOND);
        }
        assert_eq!(m.engine().phase(), Phase::Awaiting(Awaiting::ExtraRound));
        let tally = m.engine().state().team;
        edit(&mut m, cell(Side::Red, 1, 1)).unwrap();
        edit(&mut m, cell(Side::Red, 2, 1)).unwrap();
        assert_eq!(m.engine().phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(m.engine().outcome(), None);
        assert_eq!(m.engine().state().team, tally);
    }

    // ---- a typed traditional score ----

    fn traditional_run(m: &mut ManualDevice, seconds: u64) {
        tk(m, TkButton::Start);
        run_for(m, seconds * TICKS_PER_SECOND);
        tk(m, TkButton::Start);
    }

    fn traditional() -> ManualDevice {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring);
        ManualDevice::new(setup).unwrap()
    }

    #[test]
    fn typed_scores_of_a_team_zeroed_on_time_count_in_the_decision() {
        let mut m = traditional();
        traditional_run(&mut m, 59);
        assert_eq!(m.engine().state().red.points, [0; 5]);
        let typed = [90, 91, 92, 93, 94];
        for (j, value) in (1..=5).zip(typed) {
            edit(&mut m, cell(Side::Red, j, value)).unwrap();
        }
        assert_eq!(
            m.engine().tul().unwrap().current.time_zeroed,
            [false, false]
        );
        // Blue under the minute too, so that only the typed scores can win.
        traditional_run(&mut m, 59);
        assert_eq!(m.engine().state().red.points, typed);
        assert_eq!(m.engine().state().blue.points, [0; 5]);
        assert_eq!(m.engine().outcome(), won(Side::Red, WinBy::Votes));
        assert_eq!(
            m.engine().state().votes,
            Votes {
                red: 5,
                draw: 0,
                blue: 0
            }
        );
    }

    #[test]
    fn one_typed_score_leaves_the_other_cards_of_a_zeroed_team_at_zero() {
        let mut m = traditional();
        traditional_run(&mut m, 59);
        edit(&mut m, cell(Side::Red, 1, 90)).unwrap();
        traditional_run(&mut m, 59);
        assert_eq!(m.engine().state().red.points, [90, 0, 0, 0, 0]);
        assert_eq!(
            m.engine().state().votes,
            Votes {
                red: 1,
                draw: 4,
                blue: 0
            }
        );
    }

    // ---- a typed score after the decision (ответ заказчика: «Разрешить») ----

    fn deduct(m: &mut ManualDevice, side: Side, judges: std::ops::RangeInclusive<u8>) {
        for j in judges {
            let now = m.engine().now().0;
            press(
                m,
                Input::Judge {
                    judge: judge(j),
                    button: JudgeButton::Tul {
                        performer: side,
                        button: TulButton::B1,
                    },
                },
                now,
            );
        }
    }

    fn tally_of(red: u8, draw: u8, blue: u8) -> Votes {
        Votes { red, draw, blue }
    }

    fn assert_decided(m: &ManualDevice, winner: Side, votes: Votes) {
        assert_eq!(m.engine().phase(), Phase::Finished);
        assert_eq!(m.engine().outcome(), won(winner, WinBy::Votes));
        assert_eq!(m.engine().state().votes, votes);
    }

    fn assert_tied(m: &ManualDevice, votes: Votes) {
        assert_eq!(m.engine().phase(), Phase::Awaiting(Awaiting::AnotherTul));
        assert_eq!(m.engine().outcome(), None);
        assert_eq!(m.engine().state().votes, votes);
    }

    /// Accepted with no cue of its own.
    fn type_cell(m: &mut ManualDevice, side: Side, j: u8, value: u8) {
        let out = edit(m, cell(side, j, value)).unwrap();
        assert!(
            !out.iter().any(|o| matches!(o, Output::Sound(_))),
            "{out:?}"
        );
        assert_eq!(
            m.engine().state().side(side).points[usize::from(j) - 1],
            value
        );
    }

    /// Red valid at 9.8 on every card, Blue out of time alone.
    fn blue_out_alone() -> ManualDevice {
        let mut m = traditional();
        traditional_run(&mut m, 60);
        deduct(&mut m, Side::Red, 1..=5);
        traditional_run(&mut m, 59);
        assert_decided(&m, Side::Red, tally_of(5, 0, 0));
        assert_eq!(m.engine().state().blue.points, [0; 5]);
        m
    }

    /// Red out of time alone, Blue valid at 9.8 on every card.
    fn red_out_alone() -> ManualDevice {
        let mut m = traditional();
        traditional_run(&mut m, 59);
        deduct(&mut m, Side::Blue, 1..=5);
        traditional_run(&mut m, 60);
        assert_decided(&m, Side::Blue, tally_of(0, 0, 5));
        m
    }

    fn both_out() -> ManualDevice {
        let mut m = traditional();
        traditional_run(&mut m, 59);
        traditional_run(&mut m, 59);
        assert_tied(&m, tally_of(0, 5, 0));
        m
    }

    /// Neither team out of time, Red ahead.
    fn both_valid() -> ManualDevice {
        let mut m = traditional();
        traditional_run(&mut m, 60);
        deduct(&mut m, Side::Blue, 1..=2);
        traditional_run(&mut m, 60);
        assert_decided(&m, Side::Red, tally_of(2, 3, 0));
        m
    }

    #[test]
    fn blue_typed_after_blue_stopped_moves_the_outcome_when_a_majority_turns() {
        let mut m = blue_out_alone();
        type_cell(&mut m, Side::Blue, 1, 99);
        assert_decided(&m, Side::Red, tally_of(4, 0, 1));
        type_cell(&mut m, Side::Blue, 2, 99);
        assert_decided(&m, Side::Red, tally_of(3, 0, 2));
        type_cell(&mut m, Side::Blue, 3, 99);
        assert_decided(&m, Side::Blue, tally_of(2, 0, 3));
        type_cell(&mut m, Side::Blue, 4, 99);
        type_cell(&mut m, Side::Blue, 5, 99);
        assert_decided(&m, Side::Blue, tally_of(0, 0, 5));
        assert_eq!(m.engine().state().blue.points, [99; 5]);
        assert_eq!(m.engine().state().red.points, [98; 5]);
    }

    #[test]
    fn a_later_card_can_turn_the_outcome_back() {
        let mut m = blue_out_alone();
        for j in 1..=5 {
            type_cell(&mut m, Side::Blue, j, 99);
        }
        type_cell(&mut m, Side::Blue, 3, 90);
        type_cell(&mut m, Side::Blue, 4, 90);
        assert_decided(&m, Side::Blue, tally_of(2, 0, 3));
        type_cell(&mut m, Side::Blue, 5, 90);
        assert_decided(&m, Side::Red, tally_of(3, 0, 2));
    }

    #[test]
    fn untyped_cards_of_a_zeroed_blue_stay_zero() {
        let mut m = blue_out_alone();
        type_cell(&mut m, Side::Blue, 2, 99);
        assert_eq!(m.engine().state().blue.points, [0, 99, 0, 0, 0]);
        assert_eq!(
            m.engine().tul().unwrap().current.time_zeroed,
            [false, false]
        );
    }

    #[test]
    fn red_typed_after_blue_stopped_moves_the_outcome_too() {
        let mut m = red_out_alone();
        type_cell(&mut m, Side::Red, 1, 99);
        type_cell(&mut m, Side::Red, 2, 99);
        assert_decided(&m, Side::Blue, tally_of(2, 0, 3));
        type_cell(&mut m, Side::Red, 3, 99);
        assert_decided(&m, Side::Red, tally_of(3, 0, 2));
    }

    #[test]
    fn red_lifted_before_blue_stopped_stays_typable_after_it() {
        let mut m = traditional();
        traditional_run(&mut m, 59);
        type_cell(&mut m, Side::Red, 1, 90);
        traditional_run(&mut m, 59);
        assert_tied(&m, tally_of(1, 4, 0));
        type_cell(&mut m, Side::Red, 2, 90);
        assert_decided(&m, Side::Red, tally_of(2, 3, 0));
        type_cell(&mut m, Side::Red, 3, 90);
        assert_decided(&m, Side::Red, tally_of(3, 2, 0));
    }

    #[test]
    fn both_out_type_blue_from_the_wait_then_red_moves_it_back() {
        let mut m = both_out();
        type_cell(&mut m, Side::Blue, 1, 90);
        assert_tied(&m, tally_of(0, 4, 1));
        type_cell(&mut m, Side::Blue, 2, 90);
        assert_decided(&m, Side::Blue, tally_of(0, 3, 2));
        type_cell(&mut m, Side::Red, 1, 95);
        assert_tied(&m, tally_of(1, 3, 1));
        type_cell(&mut m, Side::Red, 2, 95);
        assert_decided(&m, Side::Red, tally_of(2, 3, 0));
        type_cell(&mut m, Side::Blue, 3, 90);
        assert_decided(&m, Side::Red, tally_of(2, 2, 1));
    }

    #[test]
    fn a_side_never_zeroed_is_refused_in_a_finished_bout() {
        for (mut m, side) in [
            (blue_out_alone(), Side::Red),
            (red_out_alone(), Side::Blue),
            (both_valid(), Side::Red),
            (both_valid(), Side::Blue),
        ] {
            let before = m.engine().clone();
            assert_eq!(edit(&mut m, cell(side, 1, 50)), Err(EditError::Finished));
            assert_eq!(m.engine(), &before);
        }
    }

    #[test]
    fn every_other_edit_stays_refused_in_a_finished_bout() {
        let mut m = blue_out_alone();
        type_cell(&mut m, Side::Blue, 1, 99);
        let before = m.engine().clone();
        for refused in [
            Edit::Round(2),
            Edit::Timer(ClockTime::ZERO),
            Edit::Remarks {
                side: Side::Blue,
                value: 1,
            },
            Edit::Warnings {
                side: Side::Blue,
                value: 1,
            },
            Edit::DeclareWinner {
                winner: Side::Blue,
                by: WinBy::Operator,
            },
        ] {
            assert_eq!(
                edit(&mut m, refused),
                Err(EditError::Finished),
                "{refused:?}"
            );
        }
        assert_eq!(m.engine(), &before);
    }

    #[test]
    fn a_typed_score_keeps_the_limit_of_a_cell() {
        let mut m = blue_out_alone();
        let before = m.engine().clone();
        assert_eq!(
            edit(&mut m, cell(Side::Blue, 1, TUL_START_TENTHS + 1)),
            Err(EditError::PointsAboveCap(TUL_START_TENTHS + 1))
        );
        assert_eq!(m.engine(), &before);
    }

    #[test]
    fn a_bout_finished_by_disqualification_or_operator_takes_no_typed_score() {
        let mut disqualified = both_out();
        press(
            &mut disqualified,
            Input::Operator(OperatorInput::DisqualifyFighter { side: Side::Red }),
            0,
        );
        let mut declared = both_out();
        edit(
            &mut declared,
            Edit::DeclareWinner {
                winner: Side::Blue,
                by: WinBy::Operator,
            },
        )
        .unwrap();
        for mut m in [disqualified, declared] {
            assert_eq!(m.engine().phase(), Phase::Finished);
            for side in Side::BOTH {
                assert_eq!(edit(&mut m, cell(side, 1, 90)), Err(EditError::Finished));
            }
        }
    }

    #[test]
    fn a_new_bout_clears_the_marker() {
        for button in [TkButton::Start, TkButton::Stop] {
            let mut m = blue_out_alone();
            type_cell(&mut m, Side::Blue, 1, 99);
            tk(&mut m, button);
            assert_eq!(m.engine().phase(), Phase::Setup, "{button:?}");
            traditional_run(&mut m, 60);
            deduct(&mut m, Side::Blue, 1..=2);
            traditional_run(&mut m, 60);
            assert_decided(&m, Side::Red, tally_of(2, 3, 0));
            assert_eq!(
                edit(&mut m, cell(Side::Blue, 1, 99)),
                Err(EditError::Finished),
                "{button:?}"
            );
        }
    }

    #[test]
    fn the_next_attempt_clears_the_marker() {
        for button in [TkButton::Start, TkButton::Stop] {
            let mut m = both_out();
            type_cell(&mut m, Side::Blue, 1, 99);
            assert_tied(&m, tally_of(0, 4, 1));
            tk(&mut m, button);
            assert_eq!(m.engine().phase(), Phase::Ready, "{button:?}");
            assert_eq!(m.engine().state().round, 2);
            traditional_run(&mut m, 60);
            deduct(&mut m, Side::Blue, 1..=2);
            traditional_run(&mut m, 60);
            assert_decided(&m, Side::Red, tally_of(2, 3, 0));
            assert_eq!(
                edit(&mut m, cell(Side::Blue, 1, 99)),
                Err(EditError::Finished),
                "{button:?}"
            );
        }
    }

    #[test]
    fn the_marker_survives_a_serde_round_trip() {
        let mut m = blue_out_alone();
        type_cell(&mut m, Side::Blue, 1, 99);
        let text = serde_json::to_string(&m).unwrap();
        let mut back: ManualDevice = serde_json::from_str(&text).unwrap();
        assert_eq!(back, m);
        type_cell(&mut back, Side::Blue, 2, 99);
        assert_decided(&back, Side::Red, tally_of(3, 0, 2));
    }

    #[test]
    fn a_side_never_zeroed_cannot_decide_through_the_wait() {
        for (out, valid, mut m) in [
            (Side::Blue, Side::Red, blue_out_alone()),
            (Side::Red, Side::Blue, red_out_alone()),
        ] {
            for j in 1..=5 {
                type_cell(&mut m, out, j, 98);
            }
            assert_tied(&m, tally_of(0, 5, 0));
            for j in 1..=2 {
                assert_eq!(edit(&mut m, cell(valid, j, 50)), Err(EditError::Finished));
            }
            assert_eq!(m.engine().state().side(valid).points, [98; 5]);
            type_cell(&mut m, out, 1, 98);
            assert_tied(&m, tally_of(0, 5, 0));
        }
    }

    #[test]
    fn a_plain_tie_of_valid_runs_takes_a_typed_cell_as_before() {
        let mut m = traditional();
        traditional_run(&mut m, 60);
        traditional_run(&mut m, 60);
        assert_tied(&m, tally_of(0, 5, 0));
        type_cell(&mut m, Side::Red, 1, 90);
        assert_tied(&m, tally_of(0, 5, 0));
    }

    #[test]
    fn a_typed_score_on_a_tie_break_attempt_with_both_out_again() {
        let mut m = both_out();
        tk(&mut m, TkButton::Start);
        traditional_run(&mut m, 59);
        traditional_run(&mut m, 59);
        assert_tied(&m, tally_of(0, 5, 0));
        assert_eq!(m.engine().state().round, 2);
        type_cell(&mut m, Side::Blue, 1, 90);
        assert_tied(&m, tally_of(0, 4, 1));
        type_cell(&mut m, Side::Blue, 2, 90);
        assert_decided(&m, Side::Blue, tally_of(0, 3, 2));
        type_cell(&mut m, Side::Red, 1, 95);
        assert_tied(&m, tally_of(1, 3, 1));
        assert_eq!(m.engine().state().round, 2);
    }

    // ---- a restored tie by time ----

    fn restore(m: &mut ManualDevice, frame: BoutState) {
        m.command(DeviceCommand::RestoreState(frame)).unwrap();
    }

    fn the_typed_sequence_decides(m: &mut ManualDevice) {
        assert_tied(m, tally_of(0, 5, 0));
        type_cell(m, Side::Blue, 1, 90);
        assert_tied(m, tally_of(0, 4, 1));
        type_cell(m, Side::Blue, 2, 90);
        assert_decided(m, Side::Blue, tally_of(0, 3, 2));
        type_cell(m, Side::Red, 1, 95);
        assert_tied(m, tally_of(1, 3, 1));
        type_cell(m, Side::Red, 2, 95);
        assert_decided(m, Side::Red, tally_of(2, 3, 0));
    }

    #[test]
    fn a_tie_restored_on_a_new_engine_decides_again_on_typed_cards() {
        let frame = both_out().engine().state().clone();
        let mut m = traditional();
        restore(&mut m, frame);
        the_typed_sequence_decides(&mut m);
    }

    #[test]
    fn a_tie_restored_on_the_same_engine_after_typing_gives_the_same() {
        let mut m = both_out();
        let frame = m.engine().state().clone();
        type_cell(&mut m, Side::Blue, 1, 90);
        restore(&mut m, frame);
        assert_eq!(m.engine().state().blue.points, [0; 5]);
        the_typed_sequence_decides(&mut m);
    }

    #[test]
    fn start_clears_a_restored_tie() {
        let frame = both_out().engine().state().clone();
        let mut m = traditional();
        restore(&mut m, frame);
        type_cell(&mut m, Side::Blue, 1, 90);
        tk(&mut m, TkButton::Start);
        assert_eq!(m.engine().phase(), Phase::Ready);
        assert_eq!(m.engine().state().round, 2);
        assert_eq!(m.engine().state().blue.points, [100; 5]);
        traditional_run(&mut m, 60);
        deduct(&mut m, Side::Blue, 1..=2);
        traditional_run(&mut m, 60);
        assert_decided(&m, Side::Red, tally_of(2, 3, 0));
        assert_eq!(
            edit(&mut m, cell(Side::Blue, 1, 99)),
            Err(EditError::Finished)
        );
    }

    #[test]
    fn a_partly_typed_tie_or_one_side_at_zero_goes_back_to_reds_run_and_the_operator_ends_it() {
        let mut partly = both_out();
        type_cell(&mut partly, Side::Blue, 1, 90);
        for frame in [
            partly.engine().state().clone(),
            blue_out_alone().engine().state().clone(),
        ] {
            let mut m = traditional();
            restore(&mut m, frame);
            assert_eq!(m.engine().phase(), Phase::Ready);
            assert_eq!(
                m.engine().tul().unwrap().traditional,
                Some(crate::traditional::TraditionalStage::RedReady)
            );
            assert_eq!(m.engine().outcome(), None);
            edit(
                &mut m,
                Edit::DeclareWinner {
                    winner: Side::Red,
                    by: WinBy::Operator,
                },
            )
            .unwrap();
            assert_eq!(m.engine().outcome(), won(Side::Red, WinBy::Operator));
        }
    }

    // ---- the clock of tul and team tul is the stage ----

    #[test]
    fn a_typed_timer_is_refused_in_tul_and_team_tul() {
        for mode in [Mode::Tul, Mode::TeamTul] {
            let setup = BoutSetup::sparring(ROUND_PRESETS[0])
                .with_mode(mode)
                .with_tuls(2);
            let mut m = ManualDevice::new(setup).unwrap();
            for running in [false, true] {
                if running {
                    start(&mut m, 0);
                }
                let before = m.engine().clone();
                for seconds in [0, 2, 3, 60] {
                    let time = ClockTime {
                        minutes: 0,
                        seconds,
                    };
                    assert_eq!(
                        edit(&mut m, Edit::Timer(time)),
                        Err(EditError::TimerIsTheStage),
                        "{mode:?}"
                    );
                }
                assert_eq!(m.engine(), &before);
            }
        }
    }

    #[test]
    fn a_journal_of_typed_scores_replays_and_drives_the_same_bout() {
        struct Recorder {
            device: ManualDevice,
            journal: Journal,
            at: u64,
        }
        impl Recorder {
            fn act(&mut self, action: ManualAction, after_seconds: u64) {
                self.at += after_seconds * TICKS_PER_SECOND;
                let at = UnixMillis(self.at as i64);
                self.journal
                    .record_operator(at, OperatorAction::Manual(action.clone()));
                let out = self.device.act(action, Ticks(self.at)).unwrap();
                for output in out {
                    if let Output::StateChanged(state) = output {
                        self.journal.record_snapshot(at, state);
                    }
                }
            }

            fn start(&mut self, after_seconds: u64) {
                let press = Input::Timekeeper(TkButton::Start);
                self.act(ManualAction::Press(press), after_seconds);
            }

            fn typed(&mut self, side: Side, j: u8, value: u8) {
                self.act(ManualAction::Edit(cell(side, j, value)), 0);
            }
        }

        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring);
        let mut journal = Journal::new();
        journal.record_setup(UnixMillis(0), setup.clone());
        let mut r = Recorder {
            device: ManualDevice::new(setup.clone()).unwrap(),
            journal,
            at: 0,
        };
        // Both out of time; Blue's cards from the wait, then Red's.
        r.start(0);
        r.start(59);
        r.start(0);
        r.start(59);
        assert_tied(&r.device, tally_of(0, 5, 0));
        r.typed(Side::Blue, 1, 90);
        r.typed(Side::Blue, 2, 90);
        assert_decided(&r.device, Side::Blue, tally_of(0, 3, 2));
        r.typed(Side::Red, 1, 95);
        assert_tied(&r.device, tally_of(1, 3, 1));
        r.typed(Side::Red, 2, 95);
        assert_decided(&r.device, Side::Red, tally_of(2, 3, 0));

        let replayed = Journal::replay(r.journal.records().to_vec()).unwrap();
        assert_eq!(replayed, r.journal);
        assert_eq!(replayed.last_state(), Some(r.device.engine().state()));
        let row = replayed.protocol().rows.pop().unwrap();
        assert_eq!(row.red.points, [95, 95, 0, 0, 0]);
        assert_eq!(row.blue.points, [90, 90, 0, 0, 0]);

        // The journalled actions drive a new device to the same frames and outcome.
        let mut again = ManualDevice::new(setup).unwrap();
        let mut frames = Vec::new();
        for record in replayed.records() {
            if let RecordBody::Operator(OperatorAction::Manual(action)) = &record.body {
                let out = again
                    .act(action.clone(), Ticks(record.at.0 as u64))
                    .unwrap();
                frames.extend(out.into_iter().filter_map(|o| match o {
                    Output::StateChanged(state) => Some(state),
                    _ => None,
                }));
            }
        }
        assert_eq!(frames, replayed.snapshots());
        assert_eq!(again.engine().outcome(), r.device.engine().outcome());
        assert_eq!(again.engine().phase(), r.device.engine().phase());
    }

    // ---- the limit of a typed timer ----

    #[test]
    fn a_stopped_break_keeps_the_limit_of_the_break() {
        let stops = [TkButton::Pause, TkButton::Doctor];
        for stop in stops {
            let mut m = sparring();
            start(&mut m, 0);
            run_for(&mut m, 120 * TICKS_PER_SECOND);
            assert_eq!(m.engine().phase(), Phase::Break);
            tk(&mut m, stop);
            assert!(matches!(m.engine().phase(), Phase::Paused { .. }));
            let break_seconds = m.engine().setup().break_seconds;
            let long = ClockTime::from_seconds(break_seconds + 1);
            assert_eq!(
                edit(&mut m, Edit::Timer(long)),
                Err(EditError::TimerAboveRoundLength(long)),
                "{stop:?}"
            );
            edit(&mut m, Edit::Timer(ClockTime::from_seconds(break_seconds))).unwrap();
        }
    }

    #[test]
    fn a_timer_with_sixty_seconds_or_more_is_refused_outside_traditional() {
        let setups = [
            BoutSetup::sparring(ROUND_PRESETS[0]),
            BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring),
        ];
        for setup in setups {
            let mode = setup.mode;
            let mut m = ManualDevice::new(setup).unwrap();
            let before = m.engine().state().clone();
            for seconds in [60, 90, u8::MAX] {
                let time = ClockTime {
                    minutes: 0,
                    seconds,
                };
                assert_eq!(
                    edit(&mut m, Edit::Timer(time)),
                    Err(EditError::TimerNotNormalised(time)),
                    "{mode:?}"
                );
            }
            assert_eq!(m.engine().state(), &before);
            let last = ClockTime {
                minutes: 0,
                seconds: 59,
            };
            edit(&mut m, Edit::Timer(last)).unwrap();
        }
    }

    // ---- a refused edit loses nothing ----

    fn no_show_expired() -> Output {
        Output::RuleTimerExpired {
            kind: RuleTimerKind::NoShow,
            side: Side::Blue,
        }
    }

    fn no_show_running() -> (ManualDevice, Ticks) {
        let mut m = sparring();
        let input = Input::Operator(OperatorInput::RuleTimer {
            kind: RuleTimerKind::NoShow,
            side: Side::Blue,
        });
        press(&mut m, input, 0);
        (m, Ticks(u64::from(RULE_NO_SHOW_SECONDS) * TICKS_PER_SECOND))
    }

    fn expiries(out: &[Output]) -> usize {
        out.iter().filter(|o| **o == no_show_expired()).count()
    }

    #[test]
    fn a_refused_edit_hands_the_clocks_outputs_to_the_next_act() {
        let (mut m, expiry) = no_show_running();
        assert_eq!(
            m.act(ManualAction::Edit(Edit::Round(3)), expiry),
            Err(EditError::RoundOutOfRange(3))
        );
        assert_eq!(m.engine().now(), expiry);
        let out = m.act(ManualAction::Edit(Edit::Round(2)), expiry).unwrap();
        assert_eq!(expiries(&out), 1);
        let out = m.act(ManualAction::Edit(Edit::Round(1)), expiry).unwrap();
        assert_eq!(expiries(&out), 0);
    }

    #[test]
    fn a_refused_edit_hands_the_clocks_outputs_to_the_next_advance() {
        let (mut m, expiry) = no_show_running();
        m.act(ManualAction::Edit(Edit::Round(3)), expiry)
            .unwrap_err();
        m.act(ManualAction::Edit(Edit::Round(0)), expiry)
            .unwrap_err();
        assert_eq!(expiries(&m.advance(expiry)), 1);
        assert_eq!(expiries(&m.advance(expiry)), 0);
    }

    #[test]
    fn a_command_forgets_what_a_refused_edit_held() {
        let commands = [
            DeviceCommand::SetupBout(BoutSetup::sparring(ROUND_PRESETS[1])),
            DeviceCommand::RestoreState(BoutState::blank(Mode::Sparring)),
        ];
        for command in commands {
            let (mut m, expiry) = no_show_running();
            m.act(ManualAction::Edit(Edit::Round(3)), expiry)
                .unwrap_err();
            m.command(command.clone()).unwrap();
            assert_eq!(m.advance(expiry), vec![], "{command:?}");
        }
    }

    #[test]
    fn a_refused_edit_keeps_the_order_and_does_not_sound_twice() {
        let mut m = one_round();
        start(&mut m, 0);
        drain(&mut m);
        let end = Ticks(60 * TICKS_PER_SECOND);
        m.act(ManualAction::Edit(Edit::Round(3)), end).unwrap_err();
        let out = m.act(ManualAction::Edit(Edit::Round(1)), end).unwrap();
        assert_eq!(end_cues(&out), 1);
        let cue = DeviceEvent::Sound(ROUND_END_CUE.unwrap());
        assert_eq!(drain(&mut m).iter().filter(|e| **e == cue).count(), 1);
    }

    // ---- a first-action majority: only an accepted press or the operator's typing decides ----

    #[test]
    fn a_first_action_majority_typed_in_ready_decides_at_once() {
        let mut m = sparring();
        tk(&mut m, TkButton::FirstTechnical);
        tk(&mut m, TkButton::Start);
        tk(&mut m, TkButton::RoundAbort);
        assert_eq!(m.engine().phase(), Phase::Ready);
        edit(&mut m, cell(Side::Blue, 1, 1)).unwrap();
        assert_eq!(m.engine().phase(), Phase::Ready);
        let out = edit(&mut m, cell(Side::Blue, 2, 1)).unwrap();
        assert_eq!(m.engine().phase(), Phase::Finished);
        assert_eq!(m.engine().outcome(), won(Side::Blue, WinBy::FirstTechnical));
        assert!(out.contains(&Output::Sound(SoundCue::Stop)));
    }

    #[test]
    fn first_action_presses_in_ready_decide_at_once() {
        let mut m = sparring();
        tk(&mut m, TkButton::FirstTechnical);
        tk(&mut m, TkButton::Start);
        tk(&mut m, TkButton::RoundAbort);
        point(&mut m, 1, Side::Red);
        assert_eq!(m.engine().phase(), Phase::Ready);
        point(&mut m, 2, Side::Red);
        assert_eq!(m.engine().outcome(), won(Side::Red, WinBy::FirstTechnical));
    }

    #[test]
    fn a_restored_first_action_decides_on_the_next_press_as_it_does_on_restore() {
        // Ruling T6d: a restored majority is finished at once; one vote more in Ready gets there
        // with that press.
        let mut state = BoutState::blank(Mode::Sparring);
        state.round_kind = RoundKind::FirstTechnical;
        state.round = 9;
        state.blue.points[0] = 1;
        let mut m = sparring();
        m.command(DeviceCommand::RestoreState(state.clone()))
            .unwrap();
        assert_eq!(m.engine().phase(), Phase::Ready);
        point(&mut m, 2, Side::Blue);
        assert_eq!(m.engine().outcome(), won(Side::Blue, WinBy::FirstTechnical));

        state.blue.points[1] = 1;
        let mut m = sparring();
        m.command(DeviceCommand::RestoreState(state)).unwrap();
        assert_eq!(m.engine().outcome(), won(Side::Blue, WinBy::FirstTechnical));
    }

    #[test]
    fn a_first_action_majority_typed_in_a_pause_decides_at_once() {
        let mut m = sparring();
        tk(&mut m, TkButton::FirstTechnical);
        tk(&mut m, TkButton::Start);
        tk(&mut m, TkButton::Pause);
        edit(&mut m, cell(Side::Red, 1, 1)).unwrap();
        assert!(matches!(m.engine().phase(), Phase::Paused { .. }));
        let out = edit(&mut m, cell(Side::Red, 2, 1)).unwrap();
        assert_eq!(m.engine().outcome(), won(Side::Red, WinBy::FirstTechnical));
        assert!(out.contains(&Output::Sound(SoundCue::Stop)));
    }

    /// The journal of a box cut off on `mid`: the power-on board after `Restarted`.
    fn cut_on(setup: BoutSetup, states: Vec<BoutState>) -> Journal {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(0), setup);
        for (at, state) in (1..).zip(states) {
            j.record_snapshot(UnixMillis(at), state);
        }
        j.record_link(UnixMillis(100), LinkEvent::Restarted);
        let mut power_on = BoutState::blank(Mode::Sparring);
        power_on.timer = ClockTime {
            minutes: 2,
            seconds: 0,
        };
        power_on.round = 2;
        j.record_snapshot(UnixMillis(100), power_on);
        j
    }

    #[test]
    fn take_over_restores_paused_with_the_same_board() {
        let mut mid = BoutState::blank(Mode::Sparring);
        mid.timer = ClockTime {
            minutes: 1,
            seconds: 20,
        };
        mid.round = 1;
        mid.red.points[0] = 4;
        let j = cut_on(BoutSetup::sparring(ROUND_PRESETS[0]), vec![mid]);
        let m = ManualDevice::take_over(&j).unwrap().unwrap();
        assert_eq!(m.engine().state().red.points[0], 4);
        assert_eq!(
            m.engine().state().timer,
            ClockTime {
                minutes: 1,
                seconds: 20
            }
        );
        assert!(matches!(
            m.engine().phase(),
            Phase::Paused { .. } | Phase::Ready
        ));
    }

    #[test]
    fn take_over_brings_back_penalties_and_kind_and_takes_the_time_the_operator_sets() {
        let mut mid = BoutState::blank(Mode::Sparring);
        mid.timer = ClockTime {
            minutes: 0,
            seconds: 40,
        };
        mid.round = 2;
        mid.round_kind = RoundKind::Extra;
        mid.red.points[0] = 4;
        mid.red.remarks = 2;
        mid.blue.warnings = 1;
        let j = cut_on(BoutSetup::sparring(ROUND_PRESETS[0]), vec![mid]);
        let mut m = ManualDevice::take_over(&j).unwrap().unwrap();
        let state = m.engine().state();
        assert_eq!((state.round, state.round_kind), (2, RoundKind::Extra));
        assert_eq!(
            (state.red.points[0], state.red.remarks, state.blue.warnings),
            (4, 2, 1)
        );
        // The starting value offered.
        assert_eq!(
            state.timer,
            ClockTime {
                minutes: 0,
                seconds: 40
            }
        );
        let set = ClockTime {
            minutes: 0,
            seconds: 30,
        };
        m.act(ManualAction::Edit(Edit::Timer(set)), Ticks(0))
            .unwrap();
        assert_eq!(m.engine().state().timer, set);
    }

    #[test]
    fn take_over_in_a_second_tul_keeps_the_first() {
        let tul = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::Tul)
            .with_tuls(2);
        let at = |seconds, value: [u8; 5]| {
            let mut s = BoutState::blank(Mode::Tul);
            s.timer.seconds = seconds;
            s.red.points = value;
            s.blue.points = [100; 5];
            s
        };
        let j = cut_on(
            tul,
            vec![
                at(1, [90, 100, 100, 100, 80]),
                at(2, [100, 100, 100, 100, 70]),
            ],
        );
        let mut m = ManualDevice::take_over(&j).unwrap().unwrap();
        // The timer is the stage here: no time is asked for, and a typed one is refused.
        let typed = ManualAction::Edit(Edit::Timer(ClockTime {
            minutes: 0,
            seconds: 3,
        }));
        assert_eq!(m.act(typed, Ticks(0)), Err(EditError::TimerIsTheStage));
        assert_eq!(m.engine().state().timer.seconds, 2);
        m.act(
            ManualAction::Press(Input::Timekeeper(TkButton::Stop)),
            Ticks(0),
        )
        .unwrap();
        let state = m.engine().state();
        assert_eq!(state.timer.seconds, 3);
        assert_eq!(state.red.points[..4], [190, 200, 200, 200]);
        // Judge 5 sums 150 against 200, on no board, and still votes.
        assert_eq!(
            state.votes,
            Votes {
                red: 0,
                draw: 3,
                blue: 2
            }
        );
    }

    #[test]
    fn take_over_in_a_first_tul_seeds_nothing() {
        let tul = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::Tul)
            .with_tuls(2);
        let mut one = BoutState::blank(Mode::Tul);
        one.timer.seconds = 1;
        one.red.points = [90; 5];
        one.blue.points = [100; 5];
        let mut m = ManualDevice::take_over(&cut_on(tul, vec![one]))
            .unwrap()
            .unwrap();
        assert!(m.engine().tul().unwrap().memory.is_empty());
        // Start resumes the first tul, the next Start goes on to the second with the first in memory.
        for _ in 0..2 {
            m.act(
                ManualAction::Press(Input::Timekeeper(TkButton::Start)),
                Ticks(0),
            )
            .unwrap();
        }
        let run = m.engine().tul().unwrap();
        assert_eq!(run.memory.len(), 1);
        assert_eq!(m.engine().state().timer.seconds, 2);
    }

    #[test]
    fn take_over_queues_the_restored_board() {
        let mut mid = BoutState::blank(Mode::Sparring);
        mid.timer.minutes = 1;
        mid.red.points[0] = 4;
        let j = cut_on(BoutSetup::sparring(ROUND_PRESETS[0]), vec![mid]);
        let mut m = ManualDevice::take_over(&j).unwrap().unwrap();
        let events: Vec<DeviceEvent> = std::iter::from_fn(|| m.poll()).collect();
        assert!(matches!(
            events.first(),
            Some(DeviceEvent::Link(LinkEvent::Connected(_)))
        ));
        assert_eq!(
            events.last(),
            Some(&DeviceEvent::State(m.engine().state().clone()))
        );
        assert_eq!(m.engine().state().red.points[0], 4);
    }

    #[test]
    fn take_over_before_a_setup_is_none() {
        assert!(ManualDevice::take_over(&Journal::new()).is_none());
    }

    #[test]
    fn take_over_from_a_running_snapshot_is_paused() {
        let mut mid = BoutState::blank(Mode::Sparring);
        mid.timer = ClockTime {
            minutes: 1,
            seconds: 10,
        };
        mid.blue.points[1] = 2;
        mid.flags.main_timer_running = true;
        let j = cut_on(BoutSetup::sparring(ROUND_PRESETS[0]), vec![mid.clone()]);
        let m = ManualDevice::take_over(&j).unwrap().unwrap();
        let state = m.engine().state();
        assert!(!state.flags.main_timer_running);
        assert_eq!((state.timer, state.blue.points[1]), (mid.timer, 2));
        assert!(matches!(
            m.engine().phase(),
            Phase::Paused {
                resume_to: Resume::Round,
                ..
            }
        ));
    }

    #[test]
    fn take_over_in_a_break_takes_the_time_left_of_it() {
        let mut brk = BoutState::blank(Mode::Sparring);
        brk.flags.in_break = true;
        brk.flags.main_timer_running = true;
        brk.red.points[0] = 3;
        let j = cut_on(BoutSetup::sparring(ROUND_PRESETS[0]), vec![brk]);
        let mut m = ManualDevice::take_over(&j).unwrap().unwrap();
        assert!(matches!(
            m.engine().phase(),
            Phase::Paused {
                resume_to: Resume::Break,
                ..
            }
        ));
        assert_eq!(m.engine().state().red.points[0], 3);
        let left = ClockTime {
            minutes: 0,
            seconds: 20,
        };
        m.act(ManualAction::Edit(Edit::Timer(left)), Ticks(0))
            .unwrap();
        assert_eq!(m.engine().break_remaining(), 20);
    }

    #[test]
    fn take_over_of_a_traditional_tie_by_time_decides_on_typed_cards() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring);
        let mut tie = BoutState::blank(Mode::TraditionalSparring);
        tie.timer.seconds = 75;
        let mut m = ManualDevice::take_over(&cut_on(setup, vec![tie]))
            .unwrap()
            .unwrap();
        assert_eq!(m.engine().phase(), Phase::Awaiting(Awaiting::AnotherTul));
        for judge in 1..=3 {
            edit(&mut m, cell(Side::Red, judge, 90)).unwrap();
        }
        assert_eq!(m.engine().outcome().map(|o| o.winner), Some(Side::Red));
    }

    #[test]
    fn take_over_in_a_team_match_after_the_first_fight_keeps_the_tally() {
        let setup = BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring);
        let mut second = BoutState::blank(Mode::TeamSparring);
        second.round = 2;
        second.timer = ClockTime {
            minutes: 0,
            seconds: 50,
        };
        second.red.points[0] = 1;
        second.team = Some(TeamTally {
            red: 1,
            blue: 0,
            draws: 0,
        });
        second.show_team_tally();
        let m = ManualDevice::take_over(&cut_on(setup, vec![second]))
            .unwrap()
            .unwrap();
        let state = m.engine().state();
        assert_eq!(state.round, 2);
        assert_eq!(state.team.map(|t| (t.red, t.blue)), Some((1, 0)));
        assert_eq!((state.red.points[0], state.red.points[4]), (1, 1));
        assert!(matches!(m.engine().phase(), Phase::Paused { .. }));
    }

    #[test]
    fn derived_is_right_after_a_cut_a_take_over_and_a_manual_finish() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[5]);
        let mut mid = BoutState::blank(Mode::Sparring);
        mid.timer = ClockTime {
            minutes: 0,
            seconds: 30,
        };
        mid.red.points = [2, 2, 2, 1, 0];
        mid.blue.points = [1, 1, 1, 1, 0];
        mid.votes = Votes {
            red: 3,
            draw: 1,
            blue: 0,
        };
        let mut j = cut_on(setup.clone(), vec![mid]);
        let mut m = ManualDevice::take_over(&j).unwrap().unwrap();
        let set = ClockTime {
            minutes: 0,
            seconds: 2,
        };
        m.act(ManualAction::Edit(Edit::Timer(set)), Ticks(0))
            .unwrap();
        m.act(
            ManualAction::Press(Input::Timekeeper(TkButton::Start)),
            Ticks(0),
        )
        .unwrap();
        m.advance(Ticks(5 * TICKS_PER_SECOND));
        let mut at = 200;
        while let Some(event) = m.poll() {
            if let DeviceEvent::State(state) = event {
                at += 1;
                j.record_snapshot(UnixMillis(at), state);
            }
        }
        assert_eq!(j.last_state().unwrap().timer, ClockTime::ZERO);
        let d = j.derived().unwrap();
        assert_eq!(
            d.verdict,
            Verdict::Winner(Outcome {
                winner: Side::Red,
                by: WinBy::Votes
            })
        );
        assert_eq!(m.engine().outcome().map(|o| o.winner), Some(Side::Red));
    }
}
