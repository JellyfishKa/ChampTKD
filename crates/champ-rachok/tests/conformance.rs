//! The engine's flows, sent as the device sends them, come back through parser and tracker as the
//! engine's own states. `Conformance::compare` names every difference that is allowed.
mod common;

use champ_bout::{
    Awaiting, BoutSetup, BoutState, DeviceEvent, Emulator, Input, JudgeButton, JudgeId,
    JudgingDevice, Mode, Phase, RoundKind, Side, SoundCue, Ticks, TkButton, TulButton, Votes,
    ROUND_PRESETS, TEAM_ROUND_PRESETS,
};
use champ_rachok::{Frame, Parser, Tracker, BLINK_WINDOW_MS, TRADITIONAL_BLINK_WINDOW_MS};
use common::{encode_like_the_device, encode_sound_like_the_device};

/// One engine tick on the recorded time scale.
const MS_PER_TICK: u64 = 10;
/// A running timer's bit changes every half second.
const BLINK_TICKS: u64 = 50;
/// The first change after a start comes this long after it (05-trad 22.526 to 23.677, 06-team 159.346
/// to 160.498).
const FIRST_CHANGE_TICKS: u64 = 115;
/// The tied wait's bit 2 starts this long after the wait does (03-sparring-4 109.079 to 117.300).
const TIED_WAIT_BLINK_DELAY_TICKS: u64 = 822;

enum Step {
    Press(Input),
    Wait { seconds: u64 },
}

struct Scenario {
    setup: BoutSetup,
    steps: Vec<Step>,
}

fn tk(button: TkButton) -> Step {
    Step::Press(Input::Timekeeper(button))
}

fn wait(seconds: u64) -> Step {
    Step::Wait { seconds }
}

fn point(judge: u8, side: Side, value: u8) -> Step {
    Step::Press(Input::Judge {
        judge: JudgeId::new(judge).unwrap(),
        button: JudgeButton::Point { side, value },
    })
}

fn tul_press(judge: u8, performer: Side, button: TulButton) -> Step {
    Step::Press(Input::Judge {
        judge: JudgeId::new(judge).unwrap(),
        button: JudgeButton::Tul { performer, button },
    })
}

struct Conformance {
    emulator: Emulator,
    parser: Parser,
    tracker: Tracker,
    now: u64,
    main_bit: bool,
    extra_bit: bool,
    /// The tick the engine's main timer last started or stopped, a break apart.
    main_changed_at: u64,
    was_running: bool,
    /// The tick the tied wait began, while it lasts.
    tied_wait_since: Option<u64>,
    /// The tick the tied wait's bit 2 last changed.
    extra_changed_at: Option<u64>,
    sent_sounds: Vec<SoundCue>,
    heard: Vec<DeviceEvent>,
    compare_states: bool,
}

impl Conformance {
    fn new(setup: BoutSetup) -> Conformance {
        let mut emulator = Emulator::new(setup).unwrap();
        emulator.power_on(Ticks(0));
        Conformance {
            emulator,
            parser: Parser::new(),
            tracker: Tracker::new(),
            now: 0,
            main_bit: false,
            extra_bit: false,
            main_changed_at: 0,
            was_running: false,
            tied_wait_since: None,
            extra_changed_at: None,
            sent_sounds: Vec::new(),
            heard: Vec::new(),
            compare_states: false,
        }
    }

    fn at_ms(&self) -> u64 {
        self.now * MS_PER_TICK
    }

    fn send(&mut self, bytes: &[u8]) {
        let mut frames: Vec<Frame> = Vec::new();
        self.parser.feed(bytes, &mut frames);
        let at_ms = self.at_ms();
        for frame in &frames {
            self.tracker.on_frame(frame, at_ms, &mut self.heard);
        }
    }

    fn send_state(&mut self, state: &BoutState) {
        let frame = encode_like_the_device(state, self.main_bit, self.extra_bit);
        self.send(&frame);
    }

    /// What the engine has queued goes down the line in order.
    fn drain(&mut self) {
        while let Some(event) = self.emulator.poll() {
            match event {
                DeviceEvent::State(state) => self.send_state(&state),
                DeviceEvent::Sound(cue) => {
                    self.sent_sounds.push(cue);
                    self.send(&encode_sound_like_the_device(cue));
                }
                DeviceEvent::Link(_) | DeviceEvent::Raw(_) => {}
            }
        }
    }

    /// The bits that blink, each change with its frame. A tul's stage has no clock to blink; the
    /// tracker reads it from the stage either way.
    fn blink(&mut self) {
        let state = self.emulator.engine().state().clone();
        let has_a_clock = match state.mode {
            Mode::Tul | Mode::TeamTul => false,
            _ => state.round_kind != RoundKind::FirstTechnical,
        };
        let blinks_main = state.flags.main_timer_running && !state.flags.in_break && has_a_clock;
        let tied_wait = self.in_tied_wait();
        self.tied_wait_since = match (tied_wait, self.tied_wait_since) {
            (true, None) => Some(self.now),
            (true, since) => since,
            (false, _) => None,
        };
        let blinks_extra = self
            .tied_wait_since
            .is_some_and(|since| self.now >= since + TIED_WAIT_BLINK_DELAY_TICKS);
        let since_start = self.now - self.main_changed_at;
        let main_due = blinks_main
            && since_start >= FIRST_CHANGE_TICKS
            && (since_start - FIRST_CHANGE_TICKS).is_multiple_of(BLINK_TICKS);
        let extra_due = blinks_extra && self.now.is_multiple_of(BLINK_TICKS);
        self.main_bit ^= main_due;
        self.extra_bit ^= extra_due;
        if extra_due {
            self.extra_changed_at = Some(self.now);
        }
        if main_due || extra_due {
            self.send_state(&state);
        }
    }

    fn in_tied_wait(&self) -> bool {
        self.emulator.phase() == Phase::Awaiting(Awaiting::ExtraRound)
            && self.emulator.engine().state().mode == Mode::Sparring
    }

    fn after_engine_moved(&mut self) {
        // A break reads running on both sides, and `Start` out of it is a start for the frames.
        let flags = self.emulator.engine().state().flags;
        let running = flags.main_timer_running && !flags.in_break;
        if running != self.was_running {
            self.was_running = running;
            self.main_changed_at = self.now;
        }
        self.drain();
        self.blink();
        let mut out = Vec::new();
        self.tracker.tick(self.at_ms(), &mut out);
        self.heard.append(&mut out);
        if self.compare_states {
            self.compare();
        }
    }

    fn run(&mut self, steps: &[Step]) {
        self.compare_states = true;
        self.play(steps);
    }

    fn play(&mut self, steps: &[Step]) {
        self.after_engine_moved();
        for step in steps {
            match step {
                Step::Press(input) => {
                    self.emulator.press(input.clone(), Ticks(self.now));
                    self.after_engine_moved();
                }
                Step::Wait { seconds } => {
                    for _ in 0..seconds * 100 {
                        self.now += 1;
                        self.emulator.advance(Ticks(self.now));
                        self.after_engine_moved();
                    }
                }
            }
        }
        // As the replay does: a stopped timer reads stopped when nothing more comes.
        for _ in 0..200 {
            self.now += 1;
            self.emulator.advance(Ticks(self.now));
            self.after_engine_moved();
        }
    }

    fn compare(&self) {
        let engine = self.emulator.engine().state();
        let tracker = self.tracker.state().expect("the power-on frame went out");
        let (mut expected, got) = (self.strip(engine), self.strip(tracker));
        expected.round = self.round_as_the_tracker_counts(engine);
        assert_eq!(
            expected,
            got,
            "at tick {}, phase {:?}",
            self.now,
            self.emulator.phase()
        );
    }

    /// `round` of a tul-like mode: the engine numbers performances, so that stage 2 is 2 and a tie after
    /// two tuls makes 3; the tracker numbers attempts, as no frame holds either. The second follows
    /// from the first, so it is compared and not stripped.
    fn round_as_the_tracker_counts(&self, engine: &BoutState) -> u8 {
        let tuls = match engine.mode {
            Mode::Tul | Mode::TeamTul => self.emulator.engine().setup().tuls_per_meeting,
            Mode::TraditionalSparring => 1,
            Mode::Sparring | Mode::TeamSparring => return engine.round,
        };
        engine.round.saturating_sub(tuls - 1).max(1)
    }

    /// The differences the two sides are known to have, each with its reason.
    fn strip(&self, state: &BoutState) -> BoutState {
        let engine = self.emulator.engine().state();
        let mut state = state.clone();

        // `team.draws`: the device has no cell for it.
        if let Some(team) = state.team.as_mut() {
            team.draws = 0;
        }

        // `main_timer_running` after a start, until the first change a frame can show, and after a stop,
        // up to one blink window: frames show a timer running only by a change, and stopped only by no
        // change for that long.
        let window_ms = if engine.flags.main_timer_running {
            FIRST_CHANGE_TICKS * MS_PER_TICK
        } else if engine.mode == Mode::TraditionalSparring {
            TRADITIONAL_BLINK_WINDOW_MS
        } else {
            BLINK_WINDOW_MS
        };
        let in_blink_window = (self.now - self.main_changed_at) * MS_PER_TICK < window_ms;
        // `main_timer_running` in a first technical: the engine's round is running, but it has no clock
        // and the device's bit 1 stands still (03-sparring-4 211.2 to 249.8).
        let first_technical = engine.round_kind == RoundKind::FirstTechnical;
        // `main_timer_running` of a stopped break: the engine has stopped, while the device goes on
        // reading in a break and running until the clear (06-team 250.520 to 252.040), and frames
        // cannot tell a stopped break from a running one, as bit 1 ends after 1.3 s in both.
        let stopped_break = engine.flags.in_break && self.emulator.phase() == Phase::Finished;
        if in_blink_window || first_technical || stopped_break {
            state.flags.main_timer_running = false;
        }

        // `extra_timer_running` in the tied wait: the device blinks bit 2 (03-sparring-4 117.3 to 141.9),
        // the engine has no such timer. The tracker reads what the device sends, and holds it for one
        // blink window past the wait.
        let extra_blinked = self
            .extra_changed_at
            .is_some_and(|at| (self.now - at) * MS_PER_TICK <= BLINK_WINDOW_MS);
        if self.tied_wait_since.is_some() || extra_blinked {
            state.flags.extra_timer_running = false;
        }

        // `votes` of a traditional start on a fresh board: nothing in a frame tells it from idle until
        // the first change, so the tracker keeps idle's 0-0-0 (05-trad 22.526 to 23.677, pinned in
        // tests/golden.rs). The engine goes live at the press.
        let fresh_board = engine.red.points == [100; 5] && engine.blue.points == [100; 5];
        if engine.mode == Mode::TraditionalSparring
            && fresh_board
            && engine.flags.main_timer_running
            && in_blink_window
        {
            state.votes = Votes {
                red: 0,
                draw: 0,
                blue: 0,
            };
        }
        state
    }
}

fn assert_conforms(scenario: Scenario) {
    let mut run = Conformance::new(scenario.setup);
    run.run(&scenario.steps);
    let heard: Vec<SoundCue> = run
        .heard
        .iter()
        .filter_map(|e| match e {
            DeviceEvent::Sound(cue) => Some(*cue),
            _ => None,
        })
        .collect();
    assert_eq!(heard, run.sent_sounds, "every sound comes back in order");
}

/// Round 1, a break cut by `Start`, a tied final, the wait, a tied extra round, the first technical
/// with a lone press and then two, and the clear.
fn sparring_scenario() -> Scenario {
    Scenario {
        setup: BoutSetup::sparring(ROUND_PRESETS[0]),
        steps: vec![
            wait(3),
            tk(TkButton::Start),
            wait(10),
            point(1, Side::Red, 2),
            wait(1),
            point(2, Side::Blue, 3),
            wait(110),
            wait(5),
            tk(TkButton::Start),
            wait(120),
            wait(33),
            tk(TkButton::Start),
            wait(20),
            point(3, Side::Red, 1),
            point(4, Side::Blue, 1),
            wait(40),
            wait(8),
            tk(TkButton::Start),
            wait(9),
            point(1, Side::Red, 1),
            wait(3),
            point(1, Side::Blue, 1),
            point(2, Side::Blue, 1),
            wait(2),
            tk(TkButton::Stop),
            wait(1),
        ],
    }
}

/// Two stages with `Start` between them, a tied result by `Stop`, the next attempt decided, the clear.
fn tul_scenario() -> Scenario {
    Scenario {
        setup: BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::Tul)
            .with_tuls(2),
        steps: vec![
            wait(2),
            tk(TkButton::Start),
            wait(5),
            tul_press(1, Side::Red, TulButton::B1),
            wait(5),
            tk(TkButton::Start),
            wait(5),
            tul_press(1, Side::Blue, TulButton::B1),
            wait(5),
            tk(TkButton::Stop),
            wait(5),
            tk(TkButton::Start),
            wait(5),
            tul_press(1, Side::Blue, TulButton::B1),
            tul_press(2, Side::Blue, TulButton::B1),
            tul_press(3, Side::Blue, TulButton::B1),
            wait(5),
            tk(TkButton::Stop),
            wait(5),
            tk(TkButton::Stop),
            wait(5),
        ],
    }
}

/// Both teams out of time, the tie, the next attempt with valid runs and cards, the result, the clear.
fn traditional_scenario() -> Scenario {
    Scenario {
        setup: BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring),
        steps: vec![
            wait(2),
            tk(TkButton::Start),
            wait(76),
            wait(3),
            tul_press(1, Side::Blue, TulButton::B1),
            tk(TkButton::Start),
            wait(76),
            wait(3),
            tk(TkButton::Start),
            wait(3),
            tk(TkButton::Start),
            wait(65),
            tul_press(1, Side::Red, TulButton::B1),
            tul_press(2, Side::Red, TulButton::B1),
            tul_press(3, Side::Red, TulButton::B1),
            tk(TkButton::Stop),
            wait(3),
            tk(TkButton::Start),
            wait(65),
            tk(TkButton::Stop),
            wait(3),
            tk(TkButton::Stop),
            wait(3),
        ],
    }
}

/// Two fights with a break cut by `Start`, then `Stop` in the second break and the clear (06-team).
fn team_scenario() -> Scenario {
    Scenario {
        setup: BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring),
        steps: vec![
            wait(3),
            tk(TkButton::Start),
            wait(5),
            point(1, Side::Red, 2),
            point(2, Side::Red, 2),
            wait(55),
            wait(4),
            tk(TkButton::Start),
            wait(5),
            point(1, Side::Blue, 2),
            point(2, Side::Blue, 2),
            wait(55),
            wait(4),
            tk(TkButton::Stop),
            wait(2),
            tk(TkButton::Stop),
            wait(2),
        ],
    }
}

#[test]
fn sparring_flow_comes_back_the_same() {
    assert_conforms(sparring_scenario());
}

#[test]
fn tul_flow_comes_back_the_same() {
    assert_conforms(tul_scenario());
}

#[test]
fn traditional_flow_comes_back_the_same() {
    assert_conforms(traditional_scenario());
}

#[test]
fn team_flow_comes_back_the_same() {
    assert_conforms(team_scenario());
}

/// A known gap, not a target. Two valid runs tied on the votes, 0-4-1: the engine's `Stop` makes the next
/// attempt, the tracker a new meeting, as anything but both sides out of time does. A frame cannot tell
/// this board from a clear of a run left unfinished (05-trad 198.1), which keeps the number, and the
/// case was not recorded. `derive_tul` still says another tul is due; this is about `round` and
/// `bout_in_progress` only.
#[test]
fn a_tie_on_the_votes_of_two_valid_runs_reads_as_a_new_meeting() {
    let mut run = Conformance::new(traditional_scenario().setup);
    run.play(&[
        tk(TkButton::Start),
        wait(65),
        tul_press(1, Side::Red, TulButton::B1),
        tk(TkButton::Stop),
        wait(3),
        tk(TkButton::Start),
        wait(65),
        tk(TkButton::Stop),
        wait(3),
        tk(TkButton::Stop),
        wait(3),
    ]);
    assert_eq!(run.emulator.engine().state().round, 2);
    assert_eq!(run.tracker.state().unwrap().round, 1);
    assert!(!run.tracker.bout_in_progress());
}
