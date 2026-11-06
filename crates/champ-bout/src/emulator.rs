//! On-screen judging device: a model of the box that wraps an `Engine` and speaks the
//! `JudgingDevice` interface.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::device::{
    output_events, Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, DeviceKind,
    JudgingDevice, LinkEvent,
};
use crate::engine::{Engine, Phase};
use crate::input::{Input, Output, TkButton};
use crate::setup::{BoutSetup, SetupError, BREAK_SECONDS_FULL};
use crate::types::{BoutState, Mode, SoundCue, Ticks};

/// The box on the screen: it keeps running when the link is unplugged, and queues what the
/// program would have seen only while the link is up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Emulator {
    engine: Engine,
    powered: bool,
    connected: bool,
    queue: VecDeque<DeviceEvent>,
    now: Ticks,
    /// The last F key the engine accepted, until another input; it decides the service indicator.
    last_f_key: Option<TkButton>,
}

impl Emulator {
    /// Powered off and not connected.
    pub fn new(setup: BoutSetup) -> Result<Emulator, SetupError> {
        Ok(Emulator {
            engine: Engine::new(setup)?,
            powered: false,
            connected: false,
            queue: VecDeque::new(),
            now: Ticks(0),
            last_f_key: None,
        })
    }

    pub fn power_on(&mut self, at: Ticks) {
        self.powered = true;
        self.connected = true;
        self.now = at;
        self.engine.advance(at);
        self.last_f_key = None;
        let frame = self.power_on_frame();
        self.queue
            .push_back(DeviceEvent::Link(LinkEvent::Connected(self.info())));
        self.queue.push_back(DeviceEvent::Sound(SoundCue::PowerOn));
        self.queue.push_back(DeviceEvent::State(frame));
    }

    pub fn unplug(&mut self) {
        if self.connected {
            self.queue.push_back(DeviceEvent::Link(LinkEvent::Lost));
            self.connected = false;
        }
    }

    pub fn plug(&mut self) {
        self.connected = true;
        self.queue
            .push_back(DeviceEvent::Link(LinkEvent::Connected(self.info())));
        if self.powered {
            self.queue
                .push_back(DeviceEvent::State(self.engine.state().clone()));
        }
    }

    /// Power cycle: mode and presets stay, the scores are lost.
    pub fn restart(&mut self, at: Ticks) {
        let setup = self.engine.setup().clone();
        self.replace_engine(setup, at);
        self.powered = true;
        self.last_f_key = None;
        if self.connected {
            self.queue
                .push_back(DeviceEvent::Link(LinkEvent::Restarted));
            self.queue.push_back(DeviceEvent::Sound(SoundCue::PowerOn));
            self.queue
                .push_back(DeviceEvent::State(self.power_on_frame()));
        }
    }

    /// Advances to `at`, then applies the input. Does nothing while powered off.
    pub fn press(&mut self, input: Input, at: Ticks) -> Vec<Output> {
        if !self.powered {
            return Vec::new();
        }
        let mut out = self.advance(at);
        let applied = self.engine.apply(input.clone());
        let accepted = !applied.iter().any(|o| matches!(o, Output::Ignored { .. }));
        if accepted {
            self.last_f_key = match input {
                Input::Timekeeper(
                    key @ (TkButton::F1 | TkButton::F2 | TkButton::F3 | TkButton::F4),
                ) => Some(key),
                _ => None,
            };
        }
        self.enqueue(&applied);
        out.extend(applied);
        out
    }

    pub fn advance(&mut self, until: Ticks) -> Vec<Output> {
        if !self.powered {
            return Vec::new();
        }
        self.now = self.now.max(until);
        let out = self.engine.advance(until);
        self.enqueue(&out);
        out
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn phase(&self) -> Phase {
        self.engine.phase()
    }

    /// What the service display shows: the mode code, the extra timer code after F3, the break
    /// code after F4 in sparring, and the tul level once a tul-like bout has started.
    pub fn service_indicator(&self) -> String {
        let setup = self.engine.setup();
        let mode = setup.mode;
        if self.engine.phase() != Phase::Setup {
            if let Some(code) = self
                .engine
                .tul()
                .and_then(|run| mode.level_indicator(run.level))
            {
                return code.to_string();
            }
        }
        match self.last_f_key {
            Some(TkButton::F3) => setup.extra_timers.indicator().to_string(),
            Some(TkButton::F4) if mode == Mode::Sparring => {
                if setup.break_seconds == BREAK_SECONDS_FULL {
                    "0 60".to_string()
                } else {
                    "0 30".to_string()
                }
            }
            _ => mode.indicator().to_string(),
        }
    }

    fn enqueue(&mut self, outputs: &[Output]) {
        if !self.connected {
            return;
        }
        self.queue.extend(output_events(outputs));
    }

    fn power_on_frame(&self) -> BoutState {
        self.engine.power_on_frame()
    }

    /// A new engine for `setup`, brought to `at` so that its clock stays consistent (ruling T12c).
    fn replace_engine(&mut self, setup: BoutSetup, at: Ticks) {
        let mut engine = Engine::new(setup).expect("a setup the engine already runs is valid");
        self.now = self.now.max(at);
        engine.advance(self.now);
        self.engine = engine;
    }
}

impl JudgingDevice for Emulator {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Emulator,
            description: "On-screen judging device".to_string(),
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: true,
        }
    }

    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
        if !self.connected {
            return Err(DeviceError::NotConnected);
        }
        match cmd {
            DeviceCommand::SetupBout(setup) => {
                // 07 section 8: after the end of a bout the box takes a frame from the program again.
                if !matches!(self.engine.phase(), Phase::Setup | Phase::Finished) {
                    return Err(DeviceError::BoutInProgress);
                }
                let mut engine = Engine::new(setup)?;
                engine.advance(self.now);
                self.engine = engine;
                self.last_f_key = None;
                self.queue
                    .push_back(DeviceEvent::State(self.power_on_frame()));
                self.queue
                    .push_back(DeviceEvent::Sound(SoundCue::FrameFromPc));
            }
            DeviceCommand::RestoreState(state) => {
                self.engine.restore(state.clone());
                self.last_f_key = None;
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
    use crate::engine::{PauseCause, Resume};
    use crate::input::{JudgeButton, TkButton};
    use crate::setup::ROUND_PRESETS;
    use crate::types::ClockTime;
    use crate::types::{JudgeId, Side};

    fn pt_input(judge: u8, side: Side, value: u8) -> Input {
        Input::Judge {
            judge: JudgeId::new(judge).unwrap(),
            button: JudgeButton::Point { side, value },
        }
    }

    fn started() -> Emulator {
        let mut em = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        em.power_on(Ticks(0));
        while em.poll().is_some() {}
        em
    }

    fn drain(em: &mut Emulator) -> Vec<DeviceEvent> {
        std::iter::from_fn(|| em.poll()).collect()
    }

    #[test]
    fn power_on_emits_connected_sound_and_blank_state() {
        let mut em = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        em.power_on(Ticks(0));
        assert!(matches!(
            em.poll(),
            Some(DeviceEvent::Link(LinkEvent::Connected(_)))
        ));
        assert_eq!(em.poll(), Some(DeviceEvent::Sound(SoundCue::PowerOn)));
        assert_eq!(
            em.poll(),
            Some(DeviceEvent::State(BoutState::blank(Mode::Sparring)))
        );
        assert_eq!(em.poll(), None);
    }

    #[test]
    fn nothing_happens_while_powered_off() {
        let mut em = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        assert!(em
            .press(Input::Timekeeper(TkButton::Start), Ticks(0))
            .is_empty());
        assert_eq!(em.phase(), Phase::Setup);
        assert_eq!(em.poll(), None);
        assert_eq!(
            em.command(DeviceCommand::SetupBout(BoutSetup::sparring(
                ROUND_PRESETS[0]
            ))),
            Err(DeviceError::NotConnected)
        );
    }

    #[test]
    fn presses_produce_state_events_in_order() {
        let mut em = started();
        em.press(Input::Timekeeper(TkButton::Start), Ticks(0));
        em.press(pt_input(1, Side::Red, 2), Ticks(10));
        em.press(pt_input(3, Side::Blue, 1), Ticks(20));
        let events = drain(&mut em);
        let states: Vec<&BoutState> = events
            .iter()
            .filter_map(|e| match e {
                DeviceEvent::State(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(states.len(), 3);
        assert_eq!(states[2].red.points, [2, 0, 0, 0, 0]);
        assert_eq!(states[2].blue.points, [0, 0, 1, 0, 0]);
        assert_eq!(events[0], DeviceEvent::Sound(SoundCue::RoundStart));
    }

    #[test]
    fn setup_command_rejected_mid_bout() {
        let mut em = started();
        em.press(Input::Timekeeper(TkButton::Start), Ticks(0));
        assert_eq!(
            em.command(DeviceCommand::SetupBout(BoutSetup::sparring(
                ROUND_PRESETS[1]
            ))),
            Err(DeviceError::BoutInProgress)
        );
    }

    #[test]
    fn setup_command_accepted_after_finish() {
        let mut em = started();
        em.press(Input::Timekeeper(TkButton::Start), Ticks(0));
        em.press(pt_input(1, Side::Red, 1), Ticks(1));
        em.press(pt_input(2, Side::Red, 1), Ticks(2));
        em.advance(Ticks(120 * 100));
        let start_of_round_two = Ticks(120 * 100 + 60 * 100);
        em.advance(start_of_round_two);
        em.press(Input::Timekeeper(TkButton::Start), start_of_round_two);
        em.advance(Ticks(start_of_round_two.0 + 120 * 100));
        assert_eq!(em.phase(), Phase::Finished);
        drain(&mut em);
        em.command(DeviceCommand::SetupBout(BoutSetup::sparring(
            ROUND_PRESETS[1],
        )))
        .unwrap();
        assert_eq!(em.phase(), Phase::Setup);
        assert_eq!(em.engine().setup().round_seconds, ROUND_PRESETS[1].seconds);
        assert_eq!(
            drain(&mut em),
            vec![
                DeviceEvent::State(BoutState::blank(Mode::Sparring)),
                DeviceEvent::Sound(SoundCue::FrameFromPc),
            ]
        );
    }

    #[test]
    fn setup_command_in_setup_replaces_the_bout() {
        let mut em = started();
        em.command(DeviceCommand::SetupBout(BoutSetup::sparring(
            ROUND_PRESETS[1],
        )))
        .unwrap();
        assert_eq!(
            drain(&mut em),
            vec![
                DeviceEvent::State(BoutState::blank(Mode::Sparring)),
                DeviceEvent::Sound(SoundCue::FrameFromPc),
            ]
        );
        assert_eq!(em.engine().setup().round_seconds, 90);
        let mut invalid = BoutSetup::sparring(ROUND_PRESETS[1]);
        invalid.rounds = 0;
        assert!(matches!(
            em.command(DeviceCommand::SetupBout(invalid)),
            Err(DeviceError::InvalidSetup(_))
        ));
    }

    #[test]
    fn capabilities_and_info() {
        let em = started();
        assert_eq!(em.info().kind, DeviceKind::Emulator);
        assert_eq!(
            em.capabilities(),
            Capabilities {
                accepts_setup: true,
                accepts_restore: true
            }
        );
    }

    #[test]
    fn restart_mid_round_then_restore_continues() {
        let mut em = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        em.power_on(Ticks(0));
        em.press(Input::Timekeeper(TkButton::Start), Ticks(0));
        em.press(pt_input(1, Side::Red, 2), Ticks(1_000));
        em.advance(Ticks(3_000));
        let before = em.engine().state().clone();
        while em.poll().is_some() {}
        em.restart(Ticks(3_100));
        assert_eq!(em.poll(), Some(DeviceEvent::Link(LinkEvent::Restarted)));
        assert_eq!(em.poll(), Some(DeviceEvent::Sound(SoundCue::PowerOn)));
        assert_eq!(
            em.poll(),
            Some(DeviceEvent::State(BoutState::blank(Mode::Sparring)))
        );
        em.command(DeviceCommand::RestoreState(before.clone()))
            .unwrap();
        assert_eq!(em.poll(), Some(DeviceEvent::State(before.clone())));
        assert_eq!(
            em.phase(),
            Phase::Paused {
                cause: PauseCause::Button,
                resume_to: Resume::Round
            }
        );
        em.press(Input::Timekeeper(TkButton::Start), Ticks(3_200));
        em.advance(Ticks(3_300));
        // 1:30 at the restart, one second after the resume.
        assert_eq!(
            em.engine().state().timer,
            ClockTime {
                minutes: 1,
                seconds: 29
            }
        );
        assert_eq!(em.engine().state().red.points[0], 2);
    }

    #[test]
    fn restore_queues_the_normalised_state_when_it_differs() {
        let mut em = started();
        let mut running = BoutState::blank(Mode::Sparring);
        running.timer = ClockTime {
            minutes: 1,
            seconds: 0,
        };
        running.flags.main_timer_running = true;
        em.command(DeviceCommand::RestoreState(running.clone()))
            .unwrap();
        let mut stopped = running.clone();
        stopped.flags.main_timer_running = false;
        assert_eq!(
            drain(&mut em),
            vec![DeviceEvent::State(running), DeviceEvent::State(stopped)]
        );
    }

    #[test]
    fn commands_need_the_link() {
        let mut em = started();
        em.unplug();
        assert_eq!(
            em.command(DeviceCommand::RestoreState(BoutState::blank(
                Mode::Sparring
            ))),
            Err(DeviceError::NotConnected)
        );
        assert_eq!(
            em.command(DeviceCommand::SetupBout(BoutSetup::sparring(
                ROUND_PRESETS[0]
            ))),
            Err(DeviceError::NotConnected)
        );
    }

    #[test]
    fn unplugged_emulator_keeps_running_but_queues_nothing() {
        let mut em = started();
        em.unplug();
        assert_eq!(em.poll(), Some(DeviceEvent::Link(LinkEvent::Lost)));
        em.press(Input::Timekeeper(TkButton::Start), Ticks(0));
        em.press(pt_input(2, Side::Blue, 3), Ticks(50));
        em.advance(Ticks(300));
        assert_eq!(em.poll(), None);
        em.plug();
        assert!(matches!(
            em.poll(),
            Some(DeviceEvent::Link(LinkEvent::Connected(_)))
        ));
        let Some(DeviceEvent::State(state)) = em.poll() else {
            panic!("expected the current state");
        };
        assert_eq!(state.blue.points[1], 3);
        assert_eq!(
            state.timer,
            ClockTime {
                minutes: 1,
                seconds: 57
            }
        );
        assert_eq!(em.poll(), None);
    }

    #[test]
    fn service_indicator_follows_f_keys() {
        let mut em = started();
        let press = |em: &mut Emulator, key| em.press(Input::Timekeeper(key), Ticks(0));
        assert_eq!(em.service_indicator(), "0 00");
        press(&mut em, TkButton::F2);
        assert_eq!(em.service_indicator(), "7 77");
        for _ in 0..4 {
            press(&mut em, TkButton::F2);
        }
        assert_eq!(em.service_indicator(), "0 00");
        press(&mut em, TkButton::F3);
        assert_eq!(em.service_indicator(), "9 22");
        press(&mut em, TkButton::F4);
        assert_eq!(em.service_indicator(), "0 30");
        press(&mut em, TkButton::F4);
        assert_eq!(em.service_indicator(), "0 60");
    }

    #[test]
    fn service_indicator_shows_tul_level() {
        let mut em = started();
        em.press(Input::Timekeeper(TkButton::F2), Ticks(0));
        em.press(Input::Timekeeper(TkButton::Start), Ticks(0));
        assert_eq!(em.service_indicator(), "717");
        for expected in ["727", "737", "717"] {
            em.press(Input::Timekeeper(TkButton::F4), Ticks(0));
            assert_eq!(em.service_indicator(), expected);
        }
    }
}
