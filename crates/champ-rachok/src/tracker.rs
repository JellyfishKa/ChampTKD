//! Turns device frames into bout states. Device authority: `docs/legacy/10-rachok-capture.md`.

use champ_bout::guesses::{
    TraditionalStopShape, EXTRA_ROUND_DISPLAY_NUMBER, EXTRA_WAIT_DISPLAY_NUMBER, SIDE_A_IS_RED,
    TRADITIONAL_STOP_SHAPE,
};
use champ_bout::setup::EXTRA_ROUND_SECONDS;
use champ_bout::{
    decide, decisive_tie_break, time_is_valid, tul_attempt_result, tul_stage, BoutState, ClockTime,
    DeviceEvent, DeviceRaw, Flags, LinkEvent, Mode, RoundKind, SideState, SoundCue, TeamTally,
    TulCards, TulMeeting, Votes, TUL_RESULT_STAGE,
};

use crate::frame::{SideCells, StateFrame};
use crate::parser::{Frame, START_SOUND};

/// Bit 1 or bit 2 blinks every half second while its timer runs and sticks when it stops (05-trad,
/// 03-sparring-5). No change for this long means stopped.
pub const BLINK_WINDOW_MS: u64 = 800;
/// A traditional stopwatch's last toggle comes about 1.2 s before its autostop frame (05-trad 5.922 to
/// 7.122, also 101.411, 189.081, 338.239), so running needs a longer memory there.
pub const TRADITIONAL_BLINK_WINDOW_MS: u64 = 1_500;
/// The tally cell can read 00 for this long at a fight's end before it shows the new value (06-team
/// 220.497 to 221.105).
pub const TALLY_SETTLE_MS: u64 = 1_500;
/// Without a toggle or a Start sound for this long, a steady round 0 is the running first technical.
/// The toggle is about 0.35 s (03-sparring-4).
pub const FIRST_TECHNICAL_SETTLED_MS: u64 = 1_000;

const BIT_BREAK: u8 = 0x01;
const BIT_MAIN: u8 = 0x02;
const BIT_EXTRA: u8 = 0x04;
/// Every cell of a fresh traditional board.
const TRADITIONAL_START: u8 = 100;
/// The round field alternates these while the first technical waits; 0 stands once it runs.
const TOGGLE_NINE: u8 = 9;
const TOGGLE_ZERO: u8 = 0;

/// Unknown bytes kept per connection; more are counted, not stored.
pub const UNKNOWN_CAP_BYTES: usize = 64 * 1024;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Where a bout stands between regular rounds and the first technical, as frames show it. Nothing
/// here counts or times judges' presses: a press clearing itself and two presses in the window are
/// the firmware's, read from frames.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum RoundPhase {
    #[default]
    Regular,
    /// A final round tied: round 1 at 0:00, bit 0 clear, until Start (03-sparring-4 109.063 to 141.917).
    TiedWait,
    Extra,
    /// The round field toggles (03-sparring-4 203.402 to 211.096). The engine's kind is still `Extra`.
    AwaitingFirstTechnical,
    FirstTechnical,
}

impl RoundPhase {
    fn resumed(last: &BoutState) -> RoundPhase {
        let at_zero = last.timer == ClockTime::ZERO;
        match last.round_kind {
            RoundKind::Extra if at_zero && matches!(last.round, TOGGLE_NINE | TOGGLE_ZERO) => {
                RoundPhase::AwaitingFirstTechnical
            }
            RoundKind::Extra => RoundPhase::Extra,
            RoundKind::FirstTechnical => RoundPhase::FirstTechnical,
            RoundKind::Regular
                if at_zero
                    && last.round == EXTRA_WAIT_DISPLAY_NUMBER
                    && !last.flags.in_break
                    && !last.mode.is_tul_like() =>
            {
                RoundPhase::TiedWait
            }
            RoundKind::Regular => RoundPhase::Regular,
        }
    }

    fn kind(self) -> RoundKind {
        match self {
            RoundPhase::Regular | RoundPhase::TiedWait => RoundKind::Regular,
            RoundPhase::Extra | RoundPhase::AwaitingFirstTechnical => RoundKind::Extra,
            RoundPhase::FirstTechnical => RoundKind::FirstTechnical,
        }
    }
}

/// The two tally cells, side A then side B, with a drop to zero in a break held back: the device can
/// blank a cell before it shows the new value (06-team 220.497 to 221.104). Only a drop to zero: its
/// `+15` and `-2` must stay visible for `TeamTallyDiffersFromDevice`.
#[derive(Debug, Default)]
struct TallyCells {
    shown: [u8; 2],
    dropped_at: [Option<u64>; 2],
}

impl TallyCells {
    fn settle(&mut self, f: &StateFrame, at_ms: u64) -> [u8; 2] {
        let in_break = f.flags & BIT_BREAK != 0;
        for (side, cell) in [f.a.cells[4], f.b.cells[4]].into_iter().enumerate() {
            if in_break && cell == 0 && self.shown[side] != 0 {
                let dropped_at = *self.dropped_at[side].get_or_insert(at_ms);
                if at_ms.saturating_sub(dropped_at) < TALLY_SETTLE_MS {
                    continue;
                }
            }
            self.dropped_at[side] = None;
            self.shown[side] = cell;
        }
        self.shown
    }
}

/// Where a mode that counts attempts stands. The number goes out as `round`; the rest only moves it.
/// Stage and traditional memory are the tracker's own, kept for the next attempt's number, the same
/// call the engine makes. The cards a result is derived from come from the journal: `derive_tul`.
#[derive(Debug)]
struct AttemptMemory {
    mode: Option<Mode>,
    attempt: u8,
    /// The attempt after the result on the board.
    next_attempt: u8,
    /// Stage of a tul or team tul.
    stage: u8,
    /// A `DC` since this stage began. Team tul's result frame stays at 0:00 and only this tells it
    /// (06-team 319.668 to 319.764).
    stage_end_heard: bool,
    /// The last board of stages 1 and 2.
    stages: [Option<TulCards>; 2],
    /// A traditional board with something on it has been seen since this mode was entered.
    board_seen: bool,
    /// A traditional board has left 100 on both sides since the last fresh one.
    touched: bool,
    /// Both sides are out of time (05-trad 338.527).
    tied: bool,
    /// The highest clock of the traditional run going on, 0 once it has ended.
    run_clock: u16,
    /// Traditional runs since the fresh board that went the distance (`time_is_valid`).
    valid_runs: u8,
    /// Two runs ended with the votes tied: the next fresh board is the next attempt, as the engine's
    /// round 2 after `Awaiting::AnotherTul`.
    vote_tied: bool,
    /// When `run_clock` last went up.
    clock_moved_at: u64,
    /// When the all-zero board at 0:00 came, if it came since the last board with something on it.
    /// A stop is straight from the running clock if this board came within the window: the cards
    /// frame after it can come 2.0 s after the last rise when the press is late in the second
    /// (05-trad 250.5), as `rules::ends_a_run` reads the frame before the zero board.
    passed_zero_board: Option<u64>,
    /// The cards of the last traditional board with something on it.
    last_cards: Option<TulCards>,
    /// How a stop shows; `TRADITIONAL_STOP_SHAPE`, kept here so that a test can read the other.
    stop_shape: TraditionalStopShape,
}

impl Default for AttemptMemory {
    fn default() -> AttemptMemory {
        AttemptMemory {
            mode: None,
            attempt: 1,
            next_attempt: 1,
            stage: 0,
            stage_end_heard: false,
            stages: [None, None],
            board_seen: false,
            touched: false,
            tied: false,
            run_clock: 0,
            valid_runs: 0,
            vote_tied: false,
            clock_moved_at: 0,
            passed_zero_board: None,
            last_cards: None,
            stop_shape: TRADITIONAL_STOP_SHAPE,
        }
    }
}

impl AttemptMemory {
    /// The cards of the stages before a restart are in the journal, not here; a result right after one
    /// compares what the tracker has seen.
    fn resumed(last: &BoutState) -> AttemptMemory {
        let mut memory = AttemptMemory::default();
        if last.mode.is_tul_like() {
            memory.mode = Some(last.mode);
            memory.attempt = last.round.max(1);
            memory.next_attempt = memory.attempt;
            memory.stage = tul_stage(last.timer);
            if last.mode == Mode::TraditionalSparring {
                memory.board_seen = true;
                memory.follow_traditional(last.timer, &last.red.points, &last.blue.points, 0);
            }
        }
        memory
    }

    fn enter_mode(&mut self, mode: Mode) {
        if self.mode != Some(mode) {
            *self = AttemptMemory {
                mode: Some(mode),
                ..AttemptMemory::default()
            };
        }
    }

    /// The stage this frame stands for.
    fn follow_stages(&mut self, mode: Mode, f: &StateFrame) -> u8 {
        self.enter_mode(mode);
        let (red, blue) = if SIDE_A_IS_RED {
            (f.a.cells, f.b.cells)
        } else {
            (f.b.cells, f.a.cells)
        };
        let cleared = red == [0; 5] && blue == [0; 5];
        let team_result = mode == Mode::TeamTul
            && clock(f) == ClockTime::ZERO
            && !cleared
            && (self.stage == TUL_RESULT_STAGE || self.stage_end_heard);
        let stage = if team_result {
            TUL_RESULT_STAGE
        } else {
            tul_stage(clock(f))
        };
        if stage != self.stage {
            self.change_stage(stage);
        }
        if stage == 1 || stage == 2 {
            self.stages[usize::from(stage - 1)] = Some(TulCards { red, blue });
        }
        stage
    }

    /// The stages of the attempt the journal's last state belongs to: without them a result right
    /// after a program restart would compare nothing and keep the number of a tied attempt.
    fn seed_from(&mut self, meeting: &TulMeeting) {
        let Some(attempt) = meeting.attempts.last().filter(|a| a.number == self.attempt) else {
            return;
        };
        if !matches!(self.stage, 1 | 2 | TUL_RESULT_STAGE) {
            return;
        }
        for (stage, cards) in self.stages.iter_mut().zip(&attempt.performances) {
            *stage = Some(cards.clone());
        }
        if self.stage == TUL_RESULT_STAGE {
            self.next_attempt = self.after_result();
        }
    }

    fn change_stage(&mut self, stage: u8) {
        if self.stage == TUL_RESULT_STAGE {
            self.attempt = self.next_attempt;
            self.stages = [None, None];
        }
        if stage == 1 {
            self.stages = [None, None];
        }
        if stage == TUL_RESULT_STAGE {
            self.next_attempt = self.after_result();
        }
        self.stage = stage;
        self.stage_end_heard = false;
    }

    /// The attempt after a result on the stages kept: a tie makes the next one, a winner makes 1.
    fn after_result(&self) -> u8 {
        let performances: Vec<TulCards> = self.stages.iter().flatten().cloned().collect();
        let decided = tul_attempt_result(&performances).is_some()
            && (self.attempt == 1 || decisive_tie_break(&performances).is_some());
        if performances.is_empty() {
            self.attempt
        } else if decided {
            1
        } else {
            self.attempt.saturating_add(1)
        }
    }

    /// A fresh board ends the attempt: a tie makes the next one, anything else on the board before it
    /// makes 1, and a board nobody touched leaves the number alone. All zero at 0:00 is the device passing
    /// from one board to the next after a stop (05-trad 196.011, 250.602) and says nothing.
    ///
    /// The runs are followed as the rules layer reads them (`TRADITIONAL_STOP_SHAPE`): two runs that went
    /// the distance and ended, with the votes tied on the board they ended on, are a tie as well, an
    /// untouched one (0-5-0) included. A fresh board after a touched one starts the runs over; an
    /// untouched one is Blue's start as much as a clear, and keeps them.
    fn follow_traditional(&mut self, timer: ClockTime, red: &[u8; 5], blue: &[u8; 5], at_ms: u64) {
        let both = |value: u8| *red == [value; 5] && *blue == [value; 5];
        let seconds = timer.total_seconds();
        let cards = TulCards {
            red: *red,
            blue: *blue,
        };
        if both(0) {
            self.tied |= self.board_seen && timer != ClockTime::ZERO;
            if timer == ClockTime::ZERO && self.passed_zero_board.is_none() {
                self.passed_zero_board = Some(at_ms);
            }
            return;
        }
        let fresh_board = both(TRADITIONAL_START) && timer == ClockTime::ZERO;
        // A tie found on this very board waits for the next fresh one.
        let vote_tied = std::mem::take(&mut self.vote_tied);
        let rising = !fresh_board && seconds > self.run_clock;
        if rising {
            self.run_clock = seconds;
            self.clock_moved_at = at_ms;
        }
        if self.end_run(seconds, at_ms) && self.valid_runs >= 2 {
            let ended_on = match self.stop_shape {
                TraditionalStopShape::ClockToZero => Some(&cards),
                TraditionalStopShape::KeepsSeconds => self.last_cards.as_ref(),
            };
            self.vote_tied = ended_on.is_some_and(|c| {
                c.red != [0; 5]
                    && c.blue != [0; 5]
                    && tul_attempt_result(std::slice::from_ref(c)).is_none()
            });
        } else if !rising && !fresh_board {
            // The board stands or changes between runs: an earlier tie stays found.
            self.vote_tied |= vote_tied;
        }
        if fresh_board {
            if self.tied || vote_tied {
                self.attempt = self.attempt.saturating_add(1);
            } else if self.touched && !self.vote_tied {
                self.attempt = 1;
            }
            if self.tied || vote_tied || self.touched {
                self.run_clock = 0;
                self.valid_runs = 0;
            }
            self.touched = false;
            self.tied = false;
        } else {
            self.touched |= !both(TRADITIONAL_START);
            self.tied = false;
        }
        self.board_seen = true;
        self.last_cards = Some(cards);
        self.passed_zero_board = None;
    }

    /// The clock dropped below the run going on, so that run is over. It ended, and counts when it went
    /// the distance, if it dropped as `stop_shape` says: to 0:00 straight from the running clock and
    /// through the all-zero board for `ClockToZero`, after standing for `KeepsSeconds`. Otherwise it was cut short (an abort, a pause and
    /// `Stop`) and is forgotten, as in `rules::traditional_attempts`. True when a run counted.
    fn end_run(&mut self, seconds: u16, at_ms: u64) -> bool {
        if self.run_clock == 0 || seconds >= self.run_clock {
            return false;
        }
        let straight =
            |at: u64| at.saturating_sub(self.clock_moved_at) < TRADITIONAL_BLINK_WINDOW_MS;
        let ended = match self.stop_shape {
            TraditionalStopShape::ClockToZero => {
                seconds == 0 && self.passed_zero_board.is_some_and(straight)
            }
            TraditionalStopShape::KeepsSeconds => !straight(at_ms),
        };
        let counted = ended && time_is_valid(self.run_clock);
        if counted {
            self.valid_runs = self.valid_runs.saturating_add(1);
        }
        self.run_clock = 0;
        counted
    }
}

/// The modes whose timer shows a stage and never counts.
fn has_stages(mode: Mode) -> bool {
    matches!(mode, Mode::Tul | Mode::TeamTul)
}

/// The board of a tied final's wait: round 1 at 0:00, bit 0 clear.
fn shows_the_wait(f: &StateFrame) -> bool {
    clock(f) == ClockTime::ZERO && f.flags & BIT_BREAK == 0 && f.round == EXTRA_WAIT_DISPLAY_NUMBER
}

/// Puts the tally on both the fifth cells and `team`, as the engine does. `draws` has no cell.
fn show_tally(state: &mut BoutState, [a, b]: [u8; 2]) {
    let (red, blue) = if SIDE_A_IS_RED { (a, b) } else { (b, a) };
    state.red.points[4] = red;
    state.blue.points[4] = blue;
    state.team = Some(TeamTally {
        red,
        blue,
        draws: 0,
    });
}

/// The mode a round field proves by itself: 37h, 38h, 39h, and 3 to 6 for team fights.
fn proven_mode(round: u8) -> Option<Mode> {
    match round {
        0x37 => Some(Mode::Tul),
        0x38 => Some(Mode::TeamTul),
        0x39 => Some(Mode::TraditionalSparring),
        3..=6 => Some(Mode::TeamSparring),
        _ => None,
    }
}

fn clock(f: &StateFrame) -> ClockTime {
    ClockTime {
        minutes: f.minutes,
        seconds: f.seconds,
    }
}

fn raw_side(s: &SideCells) -> SideState {
    SideState {
        points: s.cells,
        remarks: s.remarks,
        warnings: s.warnings,
    }
}

fn side_state(s: &SideCells, mode: Mode) -> SideState {
    let mut side = raw_side(s);
    if mode == Mode::Sparring {
        // The device shows round votes here in a break (03-sparring-2 199.6); the engine leaves it unused.
        side.points[4] = 0;
    }
    side
}

/// The board of an idle device: no penalties, and in sparring modes the timer above 0:00 with all cells
/// zero. In tul-like modes the timer is 0:00, and traditional also rests with 100 on both sides (02-modes
/// 77.587, 05-trad 20.606, 06-team 91.735). Only the kind of mode matters here.
fn board_at_rest(mode: Mode, timer: ClockTime, a: &SideState, b: &SideState) -> bool {
    let no_penalties = [a, b].iter().all(|s| s.remarks == 0 && s.warnings == 0);
    let cells_all = |value: u8| a.points == [value; 5] && b.points == [value; 5];
    let cells_fit =
        cells_all(0) || (mode == Mode::TraditionalSparring && cells_all(TRADITIONAL_START));
    let timer_fits = (timer == ClockTime::ZERO) == mode.is_tul_like();
    no_penalties && cells_fit && timer_fits
}

/// The power-on board as a state: 2:00, round 2, nothing on it. A cut on it loses nothing.
fn shows_power_on(state: &BoutState) -> bool {
    let empty = |s: &SideState| s.points == [0; 5] && s.remarks == 0 && s.warnings == 0;
    state.timer
        == (ClockTime {
            minutes: 2,
            seconds: 0,
        })
        && state.round == 2
        && empty(&state.red)
        && empty(&state.blue)
        && state.votes
            == (Votes {
                red: 0,
                draw: 0,
                blue: 0,
            })
}

/// Whether a frame, the first after a restart, shows another timer or round than the journal's last state.
fn moved_since_journal(last: &BoutState, f: &StateFrame) -> bool {
    let step = clock(f)
        .total_seconds()
        .abs_diff(last.timer.total_seconds());
    let same_round = if last.mode.is_tul_like() {
        proven_mode(f.round) == Some(last.mode)
    } else {
        f.round == last.round
    };
    step > 1 || !same_round
}

/// Follows the device's frames and says what changed. Nothing here counts presses: firmware differs
/// between boxes, so every decision reads frames.
#[derive(Debug, Default)]
pub struct Tracker {
    /// State last sent. On a new connection we also publish the first real B0,
    /// even when the previous connection or the journal showed the same cards.
    last: Option<BoutState>,
    awaiting_first_b0: bool,
    /// The frame before this one and when it came.
    previous: Option<(StateFrame, u64)>,
    expected: Option<Mode>,
    /// A frame proved a team match and no `F2` press or tul frame has ended it.
    team_latched: bool,
    /// When the main timer's bit or value last changed.
    main_changed_at: Option<u64>,
    /// When the extra timer's bit last changed.
    extra_changed_at: Option<u64>,
    /// When `B6 00` last came.
    silence_at: Option<u64>,
    /// A round began (`B6 00` or a running timer) and the board has not been cleared since. Holds
    /// a pause on an empty board apart from idle, which reads the same.
    round_open: bool,
    /// `D4` since the round began: what follows is a normal clear, never a power cut.
    stop_heard: bool,
    idle: bool,
    round_phase: RoundPhase,
    /// Since when the round field has stood at 0.
    round_zero_since: Option<u64>,
    tally: TallyCells,
    attempts: AttemptMemory,
    /// The last `BC` block sent out; an identical one is not sent again.
    last_counters: Option<Vec<u8>>,
    /// Bytes of unknown runs and unmapped sounds sent out on this connection.
    unknown_sent: usize,
    /// Unknown runs left out once the cap was reached.
    unknown_dropped: u32,
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker::default()
    }

    /// After a program restart: continue from the journal's last state (spec 4.4).
    pub fn resume(last: BoutState) -> Tracker {
        Tracker::resume_with(last, None)
    }

    /// `resume` with the journal's tul-like meeting (`Journal::derived_tul`): the stages of the
    /// attempt on the board, which the last state alone does not hold.
    pub fn resume_with(last: BoutState, meeting: Option<&TulMeeting>) -> Tracker {
        let mut tracker = Tracker::resumed(last);
        if let Some(meeting) = meeting {
            tracker.attempts.seed_from(meeting);
        }
        tracker
    }

    /// The journal holds a `D4` after the last round start (`Journal`'s sounds): the clear that
    /// follows is a normal one, not a power cut, though this tracker did not hear it.
    pub fn stop_was_heard(&mut self) {
        self.stop_heard = true;
    }

    /// After a panic in the reader: resumed from the last state, as a restart of the program would
    /// resume it, keeping the selected bout's mode, a heard `D4` and the meeting's attempts. The
    /// frame-by-frame memory (blinks, the previous frame) is dropped.
    pub(crate) fn resume_after_reader_panic(&mut self) {
        let resumed = self.last.clone().map_or_else(Tracker::new, Tracker::resume);
        *self = Tracker {
            attempts: std::mem::take(&mut self.attempts),
            expected: self.expected,
            stop_heard: self.stop_heard,
            ..resumed
        };
    }

    fn resumed(last: BoutState) -> Tracker {
        let flags = last.flags;
        let running = flags.main_timer_running || flags.extra_timer_running;
        // Idle always goes out 0-0-0, so votes mean a round was open: a pause on an empty board.
        let votes = last.votes;
        let round_open = running || votes.red != 0 || votes.draw != 0 || votes.blue != 0;
        let at_rest = board_at_rest(last.mode, last.timer, &last.red, &last.blue);
        let (red, blue) = (last.red.points[4], last.blue.points[4]);
        let shown = if SIDE_A_IS_RED {
            [red, blue]
        } else {
            [blue, red]
        };
        Tracker {
            round_phase: RoundPhase::resumed(&last),
            attempts: AttemptMemory::resumed(&last),
            tally: TallyCells {
                shown,
                ..TallyCells::default()
            },
            team_latched: last.mode == Mode::TeamSparring,
            round_open,
            idle: !round_open && !flags.in_break && at_rest,
            last: Some(last),
            ..Tracker::default()
        }
    }

    /// The mode of the selected bout. Frames that prove otherwise win; see `mode_of`. Selecting a bout
    /// ends whatever meeting the attempts belonged to, a tie unresolved included.
    pub fn expect_mode(&mut self, mode: Mode) {
        self.expected = Some(mode);
        self.attempts = AttemptMemory::default();
    }

    pub fn on_frame(&mut self, frame: &Frame, at_ms: u64, out: &mut Vec<DeviceEvent>) {
        match frame {
            Frame::State(f) => self.on_state(f, at_ms, out),
            Frame::Sound(code) => {
                let Some(cue) = SoundCue::from_device_code(*code) else {
                    // The sound frame's first byte, kept in front of a code that has no cue.
                    self.send_unknown(vec![START_SOUND, *code], out);
                    return;
                };
                if cue == SoundCue::Silence {
                    self.silence_at = Some(at_ms);
                    self.round_open = true;
                    self.stop_heard = false;
                }
                // At a bout's end `B6 00` comes first and `D4` after it (10-rachok-capture).
                if cue == SoundCue::Stop {
                    self.stop_heard = true;
                }
                if cue == SoundCue::TulC {
                    self.attempts.stage_end_heard = true;
                }
                out.push(DeviceEvent::Sound(cue));
                if cue == SoundCue::Silence
                    && self.round_phase == RoundPhase::AwaitingFirstTechnical
                {
                    self.publish_first_technical(out);
                }
            }
            // Counters and unknown bytes are kept, never read for a result: the index of a counter
            // to its judge is open (`TUL_COUNTER_INDEX_TO_JUDGE`).
            Frame::TulCounters(block) => {
                if self.last_counters.as_deref() != Some(block) {
                    self.last_counters = Some(block.clone());
                    out.push(DeviceEvent::Raw(DeviceRaw::TulCounters { hex: hex(block) }));
                }
            }
            Frame::Unknown(bytes) => self.send_unknown(bytes.clone(), out),
            // Only marks the link alive.
            Frame::PcRequest => {}
        }
    }

    /// Past the cap a broken line cannot fill the disk with one journal sync per run: the runs are
    /// counted and one `EventsDropped` says so.
    fn send_unknown(&mut self, bytes: Vec<u8>, out: &mut Vec<DeviceEvent>) {
        if self.unknown_sent.saturating_add(bytes.len()) > UNKNOWN_CAP_BYTES {
            self.unknown_dropped = self.unknown_dropped.saturating_add(1);
            if self.unknown_dropped == 1 {
                out.push(DeviceEvent::Raw(DeviceRaw::EventsDropped { count: 1 }));
            }
            return;
        }
        self.unknown_sent = self.unknown_sent.saturating_add(bytes.len());
        out.push(DeviceEvent::Raw(DeviceRaw::Unknown { hex: hex(&bytes) }));
    }

    /// How many unknown runs were left out past the cap.
    pub fn unknown_dropped(&self) -> u32 {
        self.unknown_dropped
    }

    /// Keep the previous state for reset detection, not as evidence of a fresh board.
    pub fn new_connection(&mut self) {
        self.awaiting_first_b0 = true;
        self.unknown_sent = 0;
        self.unknown_dropped = 0;
    }

    /// Called when nothing arrived: frames stop in a break and once the first technical runs, so what
    /// time alone decides must be seen without one.
    pub fn tick(&mut self, at_ms: u64, out: &mut Vec<DeviceEvent>) {
        if self.awaiting_first_b0 {
            return;
        }
        let Some((f, _)) = self.previous else {
            return;
        };
        let Some(mut state) = self.last.clone() else {
            return;
        };
        if !has_stages(state.mode) {
            state.flags.main_timer_running =
                self.main_running(state.mode, state.flags.in_break, at_ms);
            state.flags.extra_timer_running = Self::recent(self.extra_changed_at, at_ms);
        }
        if state.mode == Mode::TeamSparring {
            show_tally(&mut state, self.tally.settle(&f, at_ms));
        }
        self.publish(state, out);
        if self.round_phase == RoundPhase::AwaitingFirstTechnical && self.round_zero_settled(at_ms)
        {
            self.publish_first_technical(out);
        }
    }

    pub fn state(&self) -> Option<&BoutState> {
        self.last.as_ref()
    }

    /// An idle board with a tie unresolved is still a meeting: the next attempt is due, and a new
    /// setup must not replace it (04-tul-2 146.267 to 147.195, 05-trad after 338.527). So is a
    /// traditional board after Red's run alone, which reads idle when nothing was taken from anyone.
    pub fn bout_in_progress(&self) -> bool {
        self.last.is_some()
            && (!self.idle || self.attempts.attempt > 1 || self.attempts.valid_runs == 1)
    }

    /// What the device transmits regularly in this state: true while a timer runs, but a break reads as
    /// running with no frames at all (03-sparring-2 199.648 to 204.830).
    pub fn expects_traffic(&self) -> bool {
        self.last.as_ref().is_some_and(|s| {
            (s.flags.main_timer_running && !s.flags.in_break) || s.flags.extra_timer_running
        })
    }

    fn recent(changed_at: Option<u64>, at_ms: u64) -> bool {
        Self::within(changed_at, at_ms, BLINK_WINDOW_MS)
    }

    fn within(changed_at: Option<u64>, at_ms: u64, window_ms: u64) -> bool {
        changed_at.is_some_and(|t| at_ms.saturating_sub(t) < window_ms)
    }

    /// A break's bit 1 stops after about 1.3 s (03-sparring-2 198.464 to 199.760), but a break runs for
    /// its whole length, as in the engine (`timer.rs`, `to_break`).
    fn main_running(&self, mode: Mode, in_break: bool, at_ms: u64) -> bool {
        let window_ms = if mode == Mode::TraditionalSparring {
            TRADITIONAL_BLINK_WINDOW_MS
        } else {
            BLINK_WINDOW_MS
        };
        in_break || Self::within(self.main_changed_at, at_ms, window_ms)
    }

    fn round_zero_settled(&self, at_ms: u64) -> bool {
        self.round_zero_since
            .is_some_and(|t| at_ms.saturating_sub(t) >= FIRST_TECHNICAL_SETTLED_MS)
    }

    fn publish_first_technical(&mut self, out: &mut Vec<DeviceEvent>) {
        if self.awaiting_first_b0 {
            return;
        }
        self.round_phase = RoundPhase::FirstTechnical;
        if let Some(mut state) = self.last.clone() {
            state.round_kind = RoundKind::FirstTechnical;
            state.round = TOGGLE_ZERO;
            self.publish(state, out);
        }
    }

    /// A power cut erases the box: frames go to the power-on board with no handshake. The same bytes
    /// are an ordinary clear when nothing was in progress, when `D4` ended the round, or when a final
    /// round stood decided at 0:00; stale votes make no power-on frame at all. The frame does not
    /// depend on the preset, so only what stood before tells (hardware item H13).
    fn is_reset(&self, f: &StateFrame) -> bool {
        let Some(last) = self.last.as_ref() else {
            return false;
        };
        if !f.is_power_on() || self.idle || self.stop_heard || shows_power_on(last) {
            return false;
        }
        let flags = last.flags;
        if flags.main_timer_running || flags.extra_timer_running || flags.in_break {
            return true;
        }
        if has_stages(last.mode) {
            return matches!(tul_stage(last.timer), 1 | 2);
        }
        // Stopped with time left, or at 0:00 with nothing decided: a tied wait, the wait for the first
        // technical, or the first technical before its two votes (03-sparring-5 opens on 0-2-2).
        last.timer != ClockTime::ZERO || decide(last.votes).is_none()
    }

    /// What the cut took is the journal's now; the power-on board starts from nothing known but the
    /// selected bout's mode. A meeting's attempts go too: stage 3 finishes it by hand.
    fn forget_for_reset(&mut self) {
        *self = Tracker {
            last: self.last.take(),
            expected: self.expected,
            unknown_sent: self.unknown_sent,
            unknown_dropped: self.unknown_dropped,
            ..Tracker::default()
        };
    }

    fn on_state(&mut self, f: &StateFrame, at_ms: u64, out: &mut Vec<DeviceEvent>) {
        let first = std::mem::take(&mut self.awaiting_first_b0);
        let reset = self.is_reset(f);
        if reset {
            out.push(DeviceEvent::Link(LinkEvent::Restarted));
            self.forget_for_reset();
        }
        let moved = reset
            || self.follow_blinks(f, at_ms)
            || match self.previous {
                Some((p, _)) => p.round != f.round,
                // A box running on an empty board jumps from the journal as a clear does; its live
                // votes tell them apart.
                None => self
                    .last
                    .as_ref()
                    .is_some_and(|l| moved_since_journal(l, f) && f.votes == [0; 3]),
            };
        let proven = proven_mode(f.round);
        let stage = proven
            .filter(|mode| has_stages(*mode))
            .map(|mode| self.attempts.follow_stages(mode, f));
        let timer = stage.map_or(clock(f), |seconds| ClockTime {
            minutes: 0,
            seconds,
        });
        if proven == Some(Mode::TraditionalSparring) {
            let (red, blue) = if SIDE_A_IS_RED {
                (&f.a.cells, &f.b.cells)
            } else {
                (&f.b.cells, &f.a.cells)
            };
            self.attempts.enter_mode(Mode::TraditionalSparring);
            self.attempts.follow_traditional(timer, red, blue, at_ms);
        }
        let in_break = f.flags & BIT_BREAK != 0;
        let flags = match stage {
            // As in the engine: bits 1 and 2 do not blink here.
            Some(stage) => Flags {
                in_break,
                main_timer_running: stage == 1 || stage == 2,
                extra_timer_running: false,
            },
            None => Flags {
                in_break,
                main_timer_running: self.main_running(
                    proven.unwrap_or(Mode::Sparring),
                    in_break,
                    at_ms,
                ),
                extra_timer_running: Self::recent(self.extra_changed_at, at_ms),
            },
        };
        let began_extra = self.follow_round(f, at_ms);
        self.previous = Some((*f, at_ms));

        // A start without its sound jumps the timer like a clear does; its live votes tell them apart.
        self.idle = self.read_idle(f, timer, flags, at_ms, moved && !began_extra);
        if self.idle {
            self.round_phase = RoundPhase::Regular;
        }
        let mode = self.mode_of(f);
        if !mode.is_tul_like() && !self.idle {
            // A bout of another mode is on; a power-on board between stages is idle and changes nothing.
            self.attempts = AttemptMemory::default();
        }
        let (a, b) = (side_state(&f.a, mode), side_state(&f.b, mode));
        let (red, blue) = if SIDE_A_IS_RED { (a, b) } else { (b, a) };
        let votes = if self.idle { [0; 3] } else { f.votes };
        let mut state = BoutState {
            mode,
            timer,
            red,
            blue,
            round: match self.round_phase {
                _ if mode.is_tul_like() => self.attempts.attempt,
                RoundPhase::FirstTechnical => TOGGLE_ZERO,
                _ => f.round,
            },
            round_kind: self.round_phase.kind(),
            votes: Votes {
                red: votes[0],
                draw: votes[1],
                blue: votes[2],
            },
            flags,
            team: None,
        };
        if mode == Mode::TeamSparring {
            show_tally(&mut state, self.tally.settle(f, at_ms));
        } else {
            self.tally = TallyCells::default();
        }
        // All comparisons with the preceding session are complete. A repeated
        // first frame is evidence of a live panel, not another judge press.
        if first {
            self.last = None;
        }
        self.publish(state, out);
    }

    /// Moves the round machine on a frame, with `previous` still the frame before it. Returns whether
    /// an extra round began here. Rounds 9 and 0 at 0:00 occur nowhere else, so they speak for
    /// themselves from any phase, and go on speaking after a late repeat of the sound. A raised cell
    /// says little during the toggle: a tied extra round keeps its board until Start. It counts only
    /// on a round 0 joined from outside the wait (03-sparring-5 0.006).
    fn follow_round(&mut self, f: &StateFrame, at_ms: u64) -> bool {
        self.round_zero_since = match f.round {
            TOGGLE_ZERO => self.round_zero_since.or(Some(at_ms)),
            _ => None,
        };
        let at_zero = clock(f) == ClockTime::ZERO;
        let before = self.round_phase;
        self.round_phase = if at_zero && matches!(f.round, TOGGLE_NINE | TOGGLE_ZERO) {
            let raised = f.a.cells != [0; 5] || f.b.cells != [0; 5];
            let joined_raised = raised && before != RoundPhase::AwaitingFirstTechnical;
            let stands_at_zero = f.round == TOGGLE_ZERO
                && (before == RoundPhase::FirstTechnical
                    || joined_raised
                    || self.round_zero_settled(at_ms));
            if stands_at_zero {
                RoundPhase::FirstTechnical
            } else {
                RoundPhase::AwaitingFirstTechnical
            }
        } else {
            match before {
                RoundPhase::Regular if self.final_round_tied(f) => RoundPhase::TiedWait,
                RoundPhase::TiedWait if self.extra_round_starts(f, at_ms) => RoundPhase::Extra,
                // A one-round bout's tie has no fall to see: only the jump out of it tells.
                RoundPhase::Regular
                    if self.previous.is_some_and(|(p, _)| shows_the_wait(&p))
                        && self.extra_round_starts(f, at_ms) =>
                {
                    RoundPhase::Extra
                }
                RoundPhase::TiedWait if shows_the_wait(f) => before,
                RoundPhase::Extra if proven_mode(f.round).is_none() => before,
                _ => RoundPhase::Regular,
            }
        };
        let began_extra = before != RoundPhase::Extra && self.round_phase == RoundPhase::Extra;
        if began_extra {
            self.round_open = true;
        }
        began_extra
    }

    /// A round's end with the round falling to 1 and bit 0 clear. A round ending into a break keeps its
    /// number and sets bit 0 (03-sparring-2 198.448).
    fn final_round_tied(&self, f: &StateFrame) -> bool {
        self.previous.is_some_and(|(p, _)| {
            shows_the_wait(f)
                && p.round > EXTRA_WAIT_DISPLAY_NUMBER
                && clock(&p).total_seconds() <= 1
        })
    }

    /// 1:00 and round 2 with the sound or live votes. The same numbers with 0-0-0 and no sound are
    /// idle on a one-minute preset.
    fn extra_round_starts(&self, f: &StateFrame, at_ms: u64) -> bool {
        clock(f).total_seconds() == EXTRA_ROUND_SECONDS
            && f.round == EXTRA_ROUND_DISPLAY_NUMBER
            && (Self::recent(self.silence_at, at_ms) || f.votes != [0; 3])
    }

    /// Notes a toggled bit or a ticking timer. One frame's bit means nothing: it is a half-second phase
    /// and stays set on stopped frames (05-trad 338.527). Only a step of one second is a tick: preset
    /// presses move the timer by 30 s and more inside the window (02-modes 199.182 to 199.534). Returns
    /// whether the timer jumped, which ends any run: the board was cleared or a preset chosen.
    fn follow_blinks(&mut self, f: &StateFrame, at_ms: u64) -> bool {
        let Some((p, p_at)) = self.previous else {
            return false;
        };
        let (now, before) = (clock(f).total_seconds(), clock(&p).total_seconds());
        let step = now.abs_diff(before);
        // Sparring timers count down: one second up is no tick but a clear, as from
        // 1:59 to the 2:00 power-on board. Traditional counts up, and a tul's stages step up by one.
        let counts_down = !proven_mode(f.round).is_some_and(Mode::is_tul_like);
        if step > 1 || (counts_down && now > before) {
            self.main_changed_at = None;
            self.extra_changed_at = None;
            return true;
        }
        if at_ms.saturating_sub(p_at) < BLINK_WINDOW_MS {
            let toggled = f.flags ^ p.flags;
            if toggled & BIT_MAIN != 0 || step == 1 {
                self.main_changed_at = Some(at_ms);
            }
            if toggled & BIT_EXTRA != 0 {
                self.extra_changed_at = Some(at_ms);
            }
        }
        false
    }

    /// Idle: not running, not in a break, the board at rest (`board_at_rest`). Round 1 on a one-round
    /// preset equals its idle round, so a start is told by the sound and the blink (03-sparring-5 42.761
    /// to 42.841), and a pause on an empty board by the frames having neither jumped nor changed round
    /// since. A tul's stage 0 on an empty board is a clear whatever step led there: a tul has no pause.
    /// In traditional only a fresh board at 0:00 ends a run: a stopwatch at 0:00 with 100 on both sides
    /// is no pause (05-trad 198.314, reached without a jump), while a zero board after a run is the device
    /// passing between boards, even after the timer's jump (250.602, then 251.386 with a result).
    fn read_idle(
        &mut self,
        f: &StateFrame,
        timer: ClockTime,
        flags: Flags,
        at_ms: u64,
        moved: bool,
    ) -> bool {
        // Only a tul-like round field says what kind of mode it is; the others rest the same way.
        let kind = proven_mode(f.round).unwrap_or(Mode::Sparring);
        let at_rest = board_at_rest(kind, timer, &raw_side(&f.a), &raw_side(&f.b));
        let shape = !flags.in_break && at_rest;
        let ends_the_round = match kind {
            Mode::Tul | Mode::TeamTul => shape,
            Mode::TraditionalSparring => shape && f.a.cells == [TRADITIONAL_START; 5],
            // After `D4` a clear may show the timer and round the empty board already showed.
            _ => shape && (moved || self.stop_heard) && !Self::recent(self.silence_at, at_ms),
        };
        if flags.main_timer_running || flags.extra_timer_running {
            self.round_open = true;
        } else if ends_the_round {
            self.round_open = false;
        }
        let idle = shape && !self.round_open;
        if idle {
            self.stop_heard = false;
        }
        idle
    }

    /// A frame's proof first; between `Sparring` and `TeamSparring` frames prove nothing (06-team
    /// 63.439), so `expect_mode` decides, then the latch. Stale votes on an idle board are an `F2` press.
    fn mode_of(&mut self, f: &StateFrame) -> Mode {
        if let Some(mode) = proven_mode(f.round) {
            self.team_latched = mode == Mode::TeamSparring;
            if mode == Mode::TeamSparring && self.expected == Some(Mode::Sparring) {
                self.expected = None;
            }
            return mode;
        }
        if self.idle && f.votes != [0; 3] {
            self.team_latched = false;
        }
        match self.expected {
            Some(mode @ (Mode::Sparring | Mode::TeamSparring)) => mode,
            _ if self.team_latched => Mode::TeamSparring,
            _ => Mode::Sparring,
        }
    }

    fn publish(&mut self, state: BoutState, out: &mut Vec<DeviceEvent>) {
        if self.last.as_ref() != Some(&state) {
            out.push(DeviceEvent::State(state.clone()));
            self.last = Some(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Feed {
        t: Tracker,
        at: u64,
        out: Vec<DeviceEvent>,
    }

    impl Feed {
        fn new() -> Feed {
            Feed {
                t: Tracker::new(),
                at: 0,
                out: vec![],
            }
        }
        fn frame(&mut self, f: StateFrame, dt: u64) -> &mut Feed {
            self.at += dt;
            self.t.on_frame(&Frame::State(f), self.at, &mut self.out);
            self
        }
        fn sound(&mut self, code: u8, dt: u64) -> &mut Feed {
            self.at += dt;
            self.t.on_frame(&Frame::Sound(code), self.at, &mut self.out);
            self
        }
        fn tick(&mut self, dt: u64) -> &mut Feed {
            self.at += dt;
            self.t.tick(self.at, &mut self.out);
            self
        }
        fn states(&self) -> Vec<&BoutState> {
            self.out
                .iter()
                .filter_map(|e| match e {
                    DeviceEvent::State(s) => Some(s),
                    _ => None,
                })
                .collect()
        }
        fn last(&self) -> &BoutState {
            self.states().last().unwrap()
        }
    }

    fn fr(minutes: u8, seconds: u8, round: u8) -> StateFrame {
        let side = SideCells {
            cells: [0; 5],
            remarks: 0,
            warnings: 0,
        };
        StateFrame {
            minutes,
            seconds,
            a: side,
            b: side,
            round,
            votes: [0; 3],
            flags: 0,
        }
    }

    const NO_VOTES: Votes = Votes {
        red: 0,
        draw: 0,
        blue: 0,
    };

    #[test]
    fn unchanged_frames_emit_nothing() {
        let mut f = Feed::new();
        for _ in 0..50 {
            f.frame(fr(2, 0, 2), 20);
        }
        assert_eq!(f.states().len(), 1);
    }

    #[test]
    fn first_b0_after_reopen_is_fresh_even_on_the_same_idle_board() {
        let mut f = Feed::new();
        let idle = fr(2, 0, 2);
        f.frame(idle, 0);
        let saved = f.last().clone();
        for from_journal in [false, true] {
            if from_journal {
                f.t = Tracker::resume(saved.clone());
            }
            f.out.clear();
            f.t.new_connection();
            f.tick(2500);
            f.t.on_frame(&Frame::TulCounters(vec![0; 60]), f.at, &mut f.out);
            assert!(f.states().is_empty(), "a counter is not a fresh board");
            f.frame(idle, 1).frame(idle, 20).tick(100);
            assert_eq!(f.states(), [&saved]);
        }
    }

    #[test]
    fn reopened_tul_does_not_duplicate_a_deduction_or_mask_a_reset() {
        let mut f = Feed::new();
        let mut tul = fr(0, 1, 0x37);
        tul.a.cells = [100; 5];
        tul.b.cells = [100; 5];
        tul.a.cells[0] = 98;
        f.frame(tul, 0);
        let saved = f.last().clone();
        f.t.new_connection();
        f.frame(tul, 200).frame(tul, 10);
        assert_eq!(f.states(), [&saved, &saved]);
        f.t.new_connection();
        f.frame(fr(2, 0, 2), 500);
        assert!(f.out.contains(&DeviceEvent::Link(LinkEvent::Restarted)));
    }

    #[test]
    fn idle_shows_the_engine_start_of_bout() {
        let mut f = Feed::new();
        f.frame(fr(2, 0, 2), 0);
        let s = f.last();
        assert_eq!(
            (s.mode, s.timer, s.round),
            (
                Mode::Sparring,
                ClockTime {
                    minutes: 2,
                    seconds: 0
                },
                2
            )
        );
        assert_eq!(s.votes, NO_VOTES);
        assert!(!s.flags.main_timer_running);
    }

    #[test]
    fn modes_come_from_the_round_field() {
        for (byte, mode) in [
            (0x37, Mode::Tul),
            (0x38, Mode::TeamTul),
            (0x39, Mode::TraditionalSparring),
        ] {
            let mut f = Feed::new();
            f.frame(fr(0, 0, byte), 0);
            assert_eq!(f.last().mode, mode);
            assert_ne!(
                f.last().round,
                byte,
                "the attempt number, not the mode code"
            );
        }
        let mut f = Feed::new();
        f.frame(fr(1, 0, 5), 0);
        assert_eq!(f.last().mode, Mode::TeamSparring);
    }

    #[test]
    fn stale_votes_in_idle_do_not_reach_the_state() {
        // 02-modes 84.050
        let mut idle = fr(2, 0, 2);
        idle.votes = [0, 5, 0];
        let mut f = Feed::new();
        f.frame(idle, 0);
        assert_eq!(f.last().votes, NO_VOTES);
    }

    #[test]
    fn expected_mode_decides_only_what_frames_cannot() {
        let mut f = Feed::new();
        f.t.expect_mode(Mode::TeamSparring);
        f.frame(fr(2, 0, 2), 0);
        assert_eq!(f.last().mode, Mode::TeamSparring);
        let mut f = Feed::new();
        f.t.expect_mode(Mode::TeamSparring);
        f.frame(fr(0, 0, 0x37), 0);
        assert_eq!(f.last().mode, Mode::Tul);
    }

    #[test]
    fn stuck_bit_is_not_running() {
        let mut stuck = fr(0, 40, 1);
        stuck.flags = 0x02;
        let mut f = Feed::new();
        f.frame(stuck, 0)
            .frame(stuck, 500)
            .frame(stuck, 500)
            .tick(1000);
        assert!(!f.last().flags.main_timer_running);
    }

    #[test]
    fn one_frame_with_a_bit_set_is_not_running() {
        // 05-trad 338.527, a stopped tie frame with flags 02
        let mut tie = fr(0, 75, 0x39);
        tie.flags = 0x02;
        tie.votes = [0, 5, 0];
        let mut f = Feed::new();
        f.frame(tie, 0);
        assert!(!f.last().flags.main_timer_running);
        let mut extra = fr(1, 20, 1);
        extra.flags = 0x04;
        let mut f = Feed::new();
        f.frame(extra, 0).frame(extra, 500).tick(1000);
        assert!(!f.last().flags.extra_timer_running);
    }

    #[test]
    fn blinking_bit_is_running_and_the_blink_emits_nothing() {
        let mut f = Feed::new();
        let (mut on, off) = (fr(1, 50, 1), fr(1, 50, 1));
        on.flags = 0x02;
        f.frame(off, 0).frame(on, 500).frame(off, 500);
        assert!(f.last().flags.main_timer_running);
        let count = f.states().len();
        f.frame(on, 500).frame(off, 500);
        assert_eq!(f.states().len(), count);
    }

    #[test]
    fn running_ends_within_the_window_without_a_frame() {
        let mut f = Feed::new();
        let mut on = fr(1, 50, 1);
        on.flags = 2;
        f.frame(fr(1, 50, 1), 0).frame(on, 500);
        f.tick(BLINK_WINDOW_MS - 100);
        assert!(f.last().flags.main_timer_running);
        f.tick(200);
        assert!(!f.last().flags.main_timer_running);
    }

    #[test]
    fn extra_timer_is_bit_two_blinking_with_the_main_timer_still() {
        let mut f = Feed::new();
        let (mut on, off) = (fr(1, 20, 1), fr(1, 20, 1));
        on.flags = 4;
        f.frame(off, 0).frame(on, 500).frame(off, 500);
        assert!(f.last().flags.extra_timer_running);
        assert!(!f.last().flags.main_timer_running);
    }

    #[test]
    fn sparring_cell_five_never_reaches_the_state() {
        // 03-sparring-2 199.6, 204.974
        let mut brk = fr(0, 0, 1);
        brk.flags = 1;
        brk.a.cells = [6, 3, 0, 0, 2];
        let mut f = Feed::new();
        f.frame(brk, 0);
        assert_eq!(f.last().red.points, [6, 3, 0, 0, 0]);
        assert!(f.last().flags.in_break);
    }

    #[test]
    fn cell_five_is_never_a_vote_in_sparring() {
        let mut brk = fr(0, 0, 1);
        brk.flags = 1;
        brk.a.cells = [0, 0, 0, 0, 4];
        brk.votes = [0, 4, 0];
        let mut f = Feed::new();
        f.frame(brk, 0);
        assert_eq!(f.last().red.points[4], 0);
    }

    #[test]
    fn seven_new_points_in_one_frame_are_one_state() {
        // 03-sparring-3
        let mut next = fr(1, 48, 2);
        next.a.cells[0] = 7;
        let mut f = Feed::new();
        f.frame(fr(1, 48, 2), 0);
        let before = f.states().len();
        f.frame(next, 32);
        assert_eq!(f.states().len(), before + 1);
        assert_eq!(f.last().red.points[0], 7);
    }

    #[test]
    fn sides_and_penalties_come_from_their_own_fields() {
        let mut frame = fr(1, 28, 1);
        frame.a.cells[0] = 6;
        frame.a.remarks = 1;
        frame.b.cells[1] = 2;
        frame.b.warnings = 2;
        frame.votes = [2, 2, 0];
        let mut f = Feed::new();
        f.frame(frame, 0);
        let s = f.last();
        assert_eq!((s.red.points[0], s.red.remarks, s.red.warnings), (6, 1, 0));
        assert_eq!(
            (s.blue.points[1], s.blue.remarks, s.blue.warnings),
            (2, 0, 2)
        );
        assert_eq!(
            s.votes,
            Votes {
                red: 2,
                draw: 2,
                blue: 0
            }
        );
    }

    #[test]
    fn preset_presses_are_not_a_running_timer() {
        // 02-modes 199.182 to 199.534: the timer jumps twice inside the window.
        let mut f = Feed::new();
        f.frame(fr(2, 0, 2), 0)
            .frame(fr(1, 30, 2), 350)
            .frame(fr(1, 0, 2), 350);
        assert_eq!(f.states().len(), 3);
        assert!(f.states().iter().all(|s| !s.flags.main_timer_running));
    }

    #[test]
    fn a_ticking_timer_is_running_without_the_bit() {
        let mut f = Feed::new();
        f.frame(fr(1, 50, 1), 0).frame(fr(1, 49, 1), 500);
        assert!(f.last().flags.main_timer_running);
    }

    #[test]
    fn a_clear_right_after_a_blink_is_idle_at_once() {
        let mut on = fr(0, 41, 1);
        on.flags = 2;
        let mut f = Feed::new();
        f.frame(fr(0, 41, 1), 0).frame(on, 500);
        assert!(f.t.bout_in_progress());
        f.frame(fr(2, 0, 2), 300);
        assert!(!f.last().flags.main_timer_running);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_round_starting_from_idle_is_not_an_f2_press() {
        // 06-team 41.141 to 41.253: the old votes stay one frame after the sound.
        let mut idle = fr(1, 0, 5);
        idle.votes = [0, 5, 0];
        let mut f = Feed::new();
        f.frame(idle, 0).sound(0, 1000);
        let mut first = fr(1, 0, 1);
        first.votes = [0, 5, 0];
        let mut second = first;
        second.votes = [0, 4, 0];
        f.frame(first, 32).frame(second, 80);
        assert_eq!(f.last().mode, Mode::TeamSparring);
        assert_eq!(
            f.last().votes,
            Votes {
                red: 0,
                draw: 4,
                blue: 0
            }
        );
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn a_pause_on_an_empty_board_is_not_idle() {
        let mut running = fr(0, 41, 1);
        running.votes = [0, 4, 0];
        let mut blink = running;
        blink.flags = 2;
        let mut f = Feed::new();
        f.t.expect_mode(Mode::Sparring);
        f.frame(running, 0).frame(blink, 500).frame(running, 500);
        f.tick(BLINK_WINDOW_MS);
        assert!(!f.last().flags.main_timer_running);
        f.frame(running, 3000);
        assert_eq!(f.last().votes.draw, 4);
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn f2_stale_votes_clear_the_latch_and_a_clear_does_not() {
        let mut f = Feed::new();
        f.frame(fr(1, 0, 5), 0).frame(fr(2, 0, 2), 2000); // 06-team 63.439, votes 0-0-0
        assert_eq!(f.last().mode, Mode::TeamSparring);
        let mut stale = fr(2, 0, 2);
        stale.votes = [0, 5, 0]; // 02-modes 84.050
        f.frame(stale, 2000);
        assert_eq!(f.last().mode, Mode::Sparring);
    }

    #[test]
    fn a_proof_of_team_beats_an_expected_sparring_for_good() {
        let mut f = Feed::new();
        f.t.expect_mode(Mode::Sparring);
        f.frame(fr(1, 0, 3), 0);
        assert_eq!(f.last().mode, Mode::TeamSparring);
        f.frame(fr(1, 0, 1), 1000);
        assert_eq!(f.last().mode, Mode::TeamSparring);
    }

    #[test]
    fn leaving_a_tul_mode_falls_back_on_what_is_known() {
        let mut f = Feed::new();
        f.t.expect_mode(Mode::Tul);
        f.frame(fr(2, 0, 2), 0);
        assert_eq!(
            f.last().mode,
            Mode::Sparring,
            "the frame proves it is no tul"
        );
        f.frame(fr(1, 0, 5), 1000).frame(fr(0, 0, 0x37), 1000);
        assert_eq!(f.last().mode, Mode::Tul);
        f.frame(fr(2, 0, 2), 1000);
        assert_eq!(
            f.last().mode,
            Mode::Sparring,
            "the tul frame ended the team latch"
        );
    }

    #[test]
    fn team_keeps_the_fifth_cell() {
        let mut brk = fr(0, 0, 1);
        brk.flags = 1;
        brk.a.cells = [2, 7, 0, 0, 2];
        let mut f = Feed::new();
        f.t.expect_mode(Mode::TeamSparring);
        f.frame(brk, 0);
        assert_eq!(f.last().red.points[4], 2);
    }

    #[test]
    fn sounds_go_out_in_line_order_and_unknown_codes_go_out_raw() {
        let mut f = Feed::new();
        f.sound(0xD8, 0).sound(0xD1, 10).sound(0x00, 10);
        f.t.on_frame(&Frame::PcRequest, f.at, &mut f.out);
        assert_eq!(
            f.out,
            vec![
                DeviceEvent::Sound(SoundCue::LastSeconds),
                DeviceEvent::Raw(DeviceRaw::Unknown { hex: "b6d1".into() }),
                DeviceEvent::Sound(SoundCue::Silence),
            ]
        );
    }

    #[test]
    fn nothing_known_is_no_bout_and_no_traffic() {
        let f = Feed::new();
        assert_eq!(f.t.state(), None);
        assert!(!f.t.bout_in_progress());
        assert!(!f.t.expects_traffic());
    }

    #[test]
    fn traffic_is_expected_only_while_a_timer_runs() {
        let mut on = fr(1, 50, 1);
        on.flags = 2;
        let mut f = Feed::new();
        f.frame(fr(1, 50, 1), 0);
        assert!(!f.t.expects_traffic());
        f.frame(on, 500);
        assert!(f.t.expects_traffic());
        assert_eq!(f.t.state(), Some(f.last()));
        f.tick(BLINK_WINDOW_MS);
        assert!(!f.t.expects_traffic());
    }

    fn journal_state(mode: Mode, minutes: u8, seconds: u8, round: u8) -> BoutState {
        let mut last = BoutState::blank(mode);
        last.timer = ClockTime { minutes, seconds };
        last.round = round;
        last
    }

    #[test]
    fn resume_keeps_a_pause_on_an_empty_board() {
        let mut last = journal_state(Mode::TeamSparring, 0, 41, 1);
        last.votes.draw = 4;
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        assert!(f.t.bout_in_progress(), "stopped with time left");

        let mut same = fr(0, 41, 1);
        same.votes = [0, 4, 0];
        f.frame(same, 0);
        assert!(f.states().is_empty(), "the same board again");
        let s = f.t.state().unwrap();
        assert_eq!((s.mode, s.votes.draw), (Mode::TeamSparring, 4));
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn resume_of_an_idle_board_is_idle() {
        let mut f = Feed::new();
        f.t = Tracker::resume(journal_state(Mode::Sparring, 2, 0, 2));
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_box_cleared_while_the_program_was_down_is_idle() {
        let mut last = journal_state(Mode::Sparring, 0, 41, 1);
        last.votes.draw = 4;
        last.flags.main_timer_running = true;
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        assert!(f.t.bout_in_progress());
        f.frame(fr(2, 0, 2), 0);
        assert!(!f.t.bout_in_progress());
        assert_eq!(f.last().votes, NO_VOTES);
    }

    #[test]
    fn a_fresh_traditional_board_is_idle() {
        // 02-modes 77.587, 05-trad 20.606, 06-team 91.735
        let mut fresh = fr(0, 0, 0x39);
        fresh.a.cells = [100; 5];
        fresh.b.cells = [100; 5];
        fresh.votes = [0, 5, 0];
        let mut f = Feed::new();
        f.frame(fr(0, 0, 0x39), 0).frame(fresh, 112);
        assert!(!f.t.bout_in_progress());
        assert_eq!(f.last().votes, NO_VOTES);
        assert_eq!(f.last().red.points, [100; 5]);

        let resumed = Tracker::resume(f.last().clone());
        assert!(!resumed.bout_in_progress(), "the same from the journal");
    }

    #[test]
    fn a_fresh_traditional_board_after_a_run_is_idle() {
        // 05-trad 198.202 to 198.314: back at 0:00 through a zero board, with no jump.
        let mut one = fr(0, 1, 0x39);
        one.a.cells = [100; 5];
        one.votes = [5, 0, 0];
        let mut blink = one;
        blink.flags = 2;
        let mut zeros = fr(0, 0, 0x39);
        zeros.votes = [5, 0, 0];
        let mut fresh = fr(0, 0, 0x39);
        fresh.a.cells = [100; 5];
        fresh.b.cells = [100; 5];
        fresh.votes = [0, 5, 0];
        let mut f = Feed::new();
        f.frame(one, 0).frame(blink, 500).tick(BLINK_WINDOW_MS);
        f.frame(zeros, 2000);
        assert!(f.t.bout_in_progress());
        f.frame(fresh, 112);
        assert!(!f.t.bout_in_progress());
        assert_eq!(f.last().votes, NO_VOTES);
    }

    #[test]
    fn a_traditional_board_with_something_on_it_is_not_idle() {
        let mut one_side = fr(0, 0, 0x39);
        one_side.a.cells = [100; 5];
        let mut scored = fr(0, 0, 0x39);
        scored.a.cells = [100, 100, 100, 100, 98];
        scored.b.cells = [100; 5];
        let mut penalty = fr(0, 0, 0x39);
        penalty.a.cells = [100; 5];
        penalty.b.cells = [100; 5];
        penalty.a.warnings = 1;
        let mut in_tul = fr(0, 0, 0x37);
        in_tul.a.cells = [100; 5];
        in_tul.b.cells = [100; 5];
        for frame in [one_side, scored, penalty, in_tul] {
            let mut f = Feed::new();
            f.frame(frame, 0);
            assert!(f.t.bout_in_progress(), "{frame:?}");
        }
    }

    #[test]
    fn resume_continues_from_the_last_state() {
        let mut last = BoutState::blank(Mode::TeamSparring);
        last.timer = ClockTime {
            minutes: 1,
            seconds: 0,
        };
        last.round = 2;
        last.red.points[0] = 4;
        last.flags.main_timer_running = true;
        let mut frame = fr(1, 0, 2);
        frame.a.cells[0] = 4;

        let mut f = Feed::new();
        f.t = Tracker::resume(last.clone());
        assert_eq!(f.t.state(), Some(&last));
        assert!(f.t.bout_in_progress());
        f.tick(5000);
        assert!(f.states().is_empty(), "no frame yet, nothing is known");
        f.frame(frame, 0);
        assert_eq!(f.last().mode, Mode::TeamSparring);
        assert!(!f.last().flags.main_timer_running, "only a blink proves it");

        last.flags.main_timer_running = false;
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        f.frame(frame, 0);
        assert!(f.states().is_empty(), "the same board again");
    }

    fn running(mut s: StateFrame, flags: u8) -> StateFrame {
        s.flags = flags;
        s
    }

    /// A regular final round on the given round number has just tied.
    fn tied_final() -> Feed {
        let mut f = Feed::new();
        let mut end = fr(0, 1, 2);
        end.a.cells[0] = 1;
        end.b.cells[0] = 1;
        end.votes = [0, 4, 0];
        f.frame(end, 0).frame(running(end, 2), 500).sound(0, 400);
        let mut wait = fr(0, 0, 1);
        wait.a.cells[0] = 1;
        wait.b.cells[0] = 1;
        wait.votes = [0, 4, 0];
        f.frame(wait, 100);
        f
    }

    /// A tied final, then an extra round on the given clock with live votes.
    fn in_extra(minutes: u8, seconds: u8) -> Feed {
        let mut f = tied_final();
        let mut start = fr(1, 0, 2);
        start.votes = [0, 4, 0];
        f.sound(0, 1000).frame(start, 30);
        let mut now = fr(minutes, seconds, 2);
        now.votes = [0, 4, 0];
        f.frame(now, 500);
        f
    }

    #[test]
    fn wait_then_start_is_the_extra_round() {
        let mut f = tied_final();
        assert_eq!(f.last().round_kind, RoundKind::Regular);
        let mut extra = fr(1, 0, 2);
        extra.votes = [0, 4, 0];
        f.sound(0, 5000).frame(extra, 30);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        assert_eq!(f.last().round, 2);
    }

    #[test]
    fn extra_round_is_not_an_idle_of_the_same_shape() {
        let mut f = Feed::new();
        let mut won = fr(0, 0, 1);
        won.a.cells[0] = 3;
        won.votes = [1, 3, 0];
        f.frame(won, 0).sound(0xD4, 500);
        f.frame(fr(1, 0, 2), 1000); // Start cleared to idle on the 1:00×2 preset
        assert_eq!(f.last().round_kind, RoundKind::Regular);
        assert_eq!(f.last().votes, NO_VOTES);
    }

    #[test]
    fn first_technical_toggles_then_settles() {
        let mut f = tied_final();
        let mut extra = fr(1, 0, 2);
        extra.votes = [0, 4, 0];
        f.sound(0, 1000).frame(extra, 30);
        let mut nine = fr(0, 0, 9);
        nine.votes = [0, 4, 0];
        let mut zero = nine;
        zero.round = 0;
        f.sound(0, 60000)
            .frame(nine, 100)
            .frame(zero, 350)
            .frame(nine, 350);
        assert_eq!(f.last().round, 9);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        f.frame(zero, 350).sound(0, 100);
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
        assert_eq!(f.last().round, 0);
    }

    #[test]
    fn first_technical_is_seen_without_its_sound() {
        let mut f = Feed::new();
        let mut zero = fr(0, 0, 0);
        zero.votes = [0, 4, 0];
        f.frame(zero, 0)
            .frame(zero, 300)
            .frame(zero, FIRST_TECHNICAL_SETTLED_MS);
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
    }

    #[test]
    fn team_tally_is_the_judge_five_cell() {
        let mut f = Feed::new();
        f.frame(fr(1, 0, 5), 0);
        let mut brk = fr(0, 0, 1);
        brk.flags = 1;
        brk.a.cells = [2, 7, 0, 0, 2];
        brk.b.cells = [0, 6, 0, 0, 0];
        brk.votes = [2, 2, 0];
        f.frame(brk, 1000);
        assert_eq!(
            f.last().team,
            Some(TeamTally {
                red: 2,
                blue: 0,
                draws: 0
            })
        );
        assert_eq!(f.last().red.points[4], 2);
        assert_eq!(f.last().red.points[1], 7, "cards stay through the break");
    }

    #[test]
    fn tally_drop_to_zero_in_a_break_is_held() {
        // 06-team 220.497 to 221.313
        let mut f = Feed::new();
        f.frame(fr(1, 0, 5), 0);
        let mut brk = fr(0, 0, 2);
        brk.flags = 1;
        brk.a.cells = [2, 3, 0, 0, 4];
        f.frame(brk, 100);
        assert_eq!(f.last().team.unwrap().red, 4);
        brk.a.cells[4] = 0;
        f.frame(brk, 100);
        assert_eq!(f.last().team.unwrap().red, 4);
        brk.a.cells[4] = 6;
        f.frame(brk, 600);
        assert_eq!(f.last().team.unwrap().red, 6);
    }

    #[test]
    fn device_plus_fifteen_goes_through() {
        // 06-team 228.399, 250.840
        let mut f = Feed::new();
        f.frame(fr(1, 0, 5), 0);
        let mut brk = fr(0, 0, 2);
        brk.flags = 1;
        brk.a.cells[4] = 2;
        f.frame(brk, 100);
        brk.a.cells[4] = 0x11;
        f.frame(brk, 7000);
        assert_eq!(f.last().team.unwrap().red, 0x11);
        brk.a.cells[4] = 0x0F;
        f.frame(brk, 7000);
        assert_eq!(f.last().team.unwrap().red, 0x0F);
    }

    #[test]
    fn a_held_tally_goes_to_zero_when_the_cell_stays_there() {
        // Frames stop in a break (06-team 221.312 to 228.398), so only a tick can let it go.
        let mut f = Feed::new();
        f.frame(fr(1, 0, 5), 0);
        let mut brk = fr(0, 0, 2);
        brk.flags = 1;
        brk.a.cells[4] = 4;
        f.frame(brk, 100);
        brk.a.cells[4] = 0;
        f.frame(brk, 100);
        f.tick(TALLY_SETTLE_MS - 1);
        assert_eq!(f.last().team.unwrap().red, 4);
        f.tick(1);
        assert_eq!(f.last().team.unwrap().red, 0);
        assert_eq!(f.last().red.points[4], 0);
    }

    #[test]
    fn a_tally_drop_outside_a_break_goes_through() {
        // 06-team 252.040: the clear after the match.
        let mut f = Feed::new();
        f.frame(fr(1, 0, 5), 0);
        let mut brk = fr(0, 0, 2);
        brk.flags = 1;
        brk.a.cells[4] = 0x0F;
        brk.b.cells[4] = 0x0F;
        f.frame(brk, 100).frame(fr(1, 0, 2), 1200);
        let team = f.last().team.unwrap();
        assert_eq!((team.red, team.blue), (0, 0));
    }

    #[test]
    fn each_tally_cell_is_held_on_its_own() {
        let mut f = Feed::new();
        f.frame(fr(1, 0, 5), 0);
        let mut brk = fr(0, 0, 2);
        brk.flags = 1;
        brk.a.cells[4] = 2;
        f.frame(brk, 100);
        brk.a.cells[4] = 0;
        brk.b.cells[4] = 2;
        f.frame(brk, 100);
        let team = f.last().team.unwrap();
        assert_eq!((team.red, team.blue), (2, 2));
        assert_eq!(f.last().blue.points[4], 2);
    }

    #[test]
    fn a_break_reads_running_for_its_whole_length() {
        // 03-sparring-2 198.192 to 204.862, as the engine's own break does (`timer.rs`, `to_break`).
        let mut end = fr(0, 0, 1);
        end.a.cells = [6, 3, 0, 0, 0];
        end.votes = [2, 2, 0];
        let mut f = Feed::new();
        f.frame(running(end, 2), 0).frame(running(end, 3), 256);
        assert!(f.last().flags.in_break);
        assert!(f.last().flags.main_timer_running);
        f.frame(running(end, 1), 480);
        assert!(f.last().flags.main_timer_running);
        f.tick(BLINK_WINDOW_MS);
        assert!(
            f.last().flags.main_timer_running,
            "steady 01, no blink left"
        );
        f.tick(5000);
        assert!(f.last().flags.main_timer_running);

        let mut next = fr(2, 0, 2);
        next.a.cells = [6, 3, 0, 0, 0];
        next.votes = [2, 2, 0];
        f.sound(0, 100).frame(next, 32);
        assert!(!f.last().flags.in_break);
        assert!(
            !f.last().flags.main_timer_running,
            "the next round has not ticked"
        );
    }

    #[test]
    fn a_break_does_not_promise_traffic() {
        // 03-sparring-2 199.648 to 204.830: 5 s without a frame is no lost line.
        let mut brk = fr(0, 0, 1);
        brk.flags = 1;
        let mut f = Feed::new();
        f.frame(brk, 0);
        assert!(f.last().flags.main_timer_running);
        assert!(!f.t.expects_traffic());
    }

    #[test]
    fn preset_presses_on_stale_votes_are_no_extra_round() {
        // 02-modes 94.942, 178.277, 199.534: 1:00, round 2, stale 0-5-0, from idle.
        let mut f = Feed::new();
        for (minutes, seconds, round) in [(2, 0, 2), (1, 30, 2), (1, 0, 2), (2, 0, 1), (1, 0, 1)] {
            let mut preset = fr(minutes, seconds, round);
            preset.votes = [0, 5, 0];
            f.frame(preset, 400);
            assert_eq!(f.last().round_kind, RoundKind::Regular);
            assert_eq!(f.last().votes, NO_VOTES);
            assert!(!f.t.bout_in_progress());
        }
    }

    #[test]
    fn a_tied_final_as_recorded() {
        // 03-sparring-4 108.887 to 142.461: the wait, the board zeroing itself, bit 2 blinking, Start.
        let mut end = fr(0, 0, 2);
        end.a.cells = [99, 3, 0, 0, 0];
        end.b.cells = [99, 3, 0, 0, 0];
        end.b.remarks = 1;
        end.votes = [0, 4, 0];
        let mut last_second = end;
        last_second.seconds = 1;
        let mut f = Feed::new();
        f.frame(last_second, 0).frame(running(end, 2), 528);
        f.sound(0, 32).sound(0, 96);
        let mut wait = end;
        wait.round = 1;
        f.frame(running(wait, 2), 48);
        let s = f.last();
        assert_eq!((s.round, s.round_kind), (1, RoundKind::Regular));
        assert!(!s.flags.in_break);
        assert_eq!(s.red.points[0], 99);

        let mut zeroed = fr(0, 0, 1);
        zeroed.votes = [0, 4, 0];
        f.frame(running(zeroed, 2), 4638);
        assert_eq!(f.last().red.points[0], 0);
        assert_eq!(f.last().round_kind, RoundKind::Regular);
        assert_eq!(f.last().votes.draw, 4);
        assert!(f.t.bout_in_progress());

        f.frame(running(zeroed, 6), 3583)
            .frame(running(zeroed, 2), 464);
        assert!(f.last().flags.extra_timer_running, "the device's bit 2");
        assert!(!f.last().flags.main_timer_running);
        f.frame(running(zeroed, 6), 528);
        assert_eq!(f.last().round_kind, RoundKind::Regular);

        let mut extra = fr(1, 0, 2);
        extra.votes = [0, 4, 0];
        f.sound(0, 112).frame(running(extra, 6), 32);
        let s = f.last();
        assert_eq!((s.round, s.round_kind), (2, RoundKind::Extra));
        assert_eq!(s.votes.draw, 4);
        assert!(
            !s.flags.extra_timer_running,
            "the jump ends the wait's blink"
        );
        f.frame(running(extra, 2), 384).frame(extra, 160);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn an_extra_round_is_seen_without_its_sound() {
        let mut f = tied_final();
        let mut extra = fr(1, 0, 2);
        extra.votes = [0, 4, 0];
        f.frame(extra, 5000);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        assert_eq!(f.last().votes.draw, 4, "live votes: no idle");
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn a_clear_out_of_the_wait_is_no_extra_round() {
        let mut f = tied_final();
        f.frame(fr(1, 0, 2), 5000);
        assert_eq!(f.last().round_kind, RoundKind::Regular);
        assert_eq!(f.last().votes, NO_VOTES);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn the_extra_rounds_end_sounds_start_nothing() {
        // 03-sparring-4 203.210 to 203.402: 00 twice, 80 ms apart, before the first 9.
        let mut f = in_extra(0, 1);
        let mut end = fr(0, 0, 2);
        end.votes = [0, 4, 0];
        f.frame(running(end, 2), 1000).sound(0, 48).sound(0, 80);
        assert_eq!((f.last().round, f.last().round_kind), (2, RoundKind::Extra));

        let mut nine = end;
        nine.round = 9;
        f.frame(running(nine, 2), 64);
        assert_eq!((f.last().round, f.last().round_kind), (9, RoundKind::Extra));
    }

    #[test]
    fn the_toggle_going_on_overrules_a_late_repeat_of_the_sound() {
        // Repeats have come as far as 192 ms apart (03-sparring-2 198.224), so one can fall after
        // the first 9. Round 0 stands once the first technical runs (03-sparring-4 211.208).
        let mut f = in_extra(0, 0);
        let mut nine = fr(0, 0, 9);
        nine.votes = [0, 4, 0];
        let mut zero = nine;
        zero.round = 0;
        f.frame(nine, 64).sound(0, 100);
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
        f.frame(zero, 236).frame(nine, 352);
        assert_eq!((f.last().round, f.last().round_kind), (9, RoundKind::Extra));
    }

    #[test]
    fn first_technical_settles_on_a_tick() {
        // Frames stop once it runs: 03-sparring-4 211.096 to 220.005.
        let mut nine = fr(0, 0, 9);
        nine.votes = [0, 4, 0];
        let mut zero = nine;
        zero.round = 0;
        let mut f = Feed::new();
        f.frame(nine, 0).frame(zero, 350);
        f.tick(FIRST_TECHNICAL_SETTLED_MS - 1);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        f.tick(1);
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
        assert_eq!(f.last().round, 0);
    }

    #[test]
    fn a_first_technical_press_passes_through_as_frames() {
        // 03-sparring-4 220.005 to 221.013, 249.421 to 249.757.
        let mut zero = fr(0, 0, 0);
        zero.flags = 2;
        zero.votes = [0, 4, 0];
        let mut f = Feed::new();
        f.frame(fr(0, 0, 9), 0).frame(zero, 350).sound(0, 100);
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);

        let mut one = zero;
        one.a.cells[0] = 1;
        one.votes = [1, 3, 0];
        f.frame(one, 8800);
        assert_eq!((f.last().red.points[0], f.last().votes.red), (1, 1));
        f.frame(zero, 1008);
        assert_eq!((f.last().red.points[0], f.last().votes.red), (0, 0));
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);

        let mut won = zero;
        won.b.cells = [1, 1, 0, 0, 0];
        won.votes = [0, 2, 2];
        f.frame(won, 8000).sound(0xD4, 48);
        assert_eq!(f.last().votes.blue, 2);
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
        assert!(!f.last().flags.main_timer_running, "bit 1 stands at 02");
    }

    #[test]
    fn a_raised_cell_on_round_zero_is_the_first_technical_at_once() {
        // 03-sparring-5 0.006, then its clear at 26.094.
        let mut won = fr(0, 0, 0);
        won.flags = 2;
        won.b.cells = [1, 1, 0, 0, 0];
        won.votes = [0, 2, 2];
        let mut f = Feed::new();
        f.frame(won, 0);
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
        assert_eq!(f.last().round, 0);

        f.frame(fr(2, 0, 2), 26088);
        assert_eq!(f.last().round_kind, RoundKind::Regular);
        assert_eq!(f.last().round, 2);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_clear_ends_the_extra_round() {
        let mut f = in_extra(0, 40);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        f.frame(fr(2, 0, 2), 1000);
        assert_eq!(f.last().round_kind, RoundKind::Regular);
    }

    #[test]
    fn a_tied_extra_on_a_raised_board_waits_through_the_toggle() {
        // The board clears only on Start (`FIRST_TECHNICAL_ZEROES_BOARD`), so 1:1 stays on every toggle frame.
        let mut f = tied_final();
        let mut extra = fr(1, 0, 2);
        extra.a.cells[0] = 1;
        extra.b.cells[0] = 1;
        extra.votes = [0, 4, 0];
        f.sound(0, 1000).frame(extra, 30);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        let mut nine = extra;
        nine.minutes = 0;
        nine.round = 9;
        let mut zero = nine;
        zero.round = 0;
        f.sound(0, 60000);
        for (frame, round) in [(nine, 9), (zero, 0), (nine, 9), (zero, 0)] {
            f.frame(frame, 350);
            assert_eq!(
                (f.last().round, f.last().round_kind),
                (round, RoundKind::Extra)
            );
        }
        f.sound(0, 100);
        assert_eq!(
            (f.last().round, f.last().round_kind),
            (0, RoundKind::FirstTechnical)
        );
        assert_eq!(f.last().red.points[0], 1, "until a frame clears it");
        f.frame(zero, 50);
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
    }

    #[test]
    fn a_raised_wait_settles_like_an_empty_one() {
        let mut nine = fr(0, 0, 9);
        nine.a.cells[0] = 1;
        nine.b.cells[0] = 1;
        let mut zero = nine;
        zero.round = 0;
        let mut f = Feed::new();
        f.frame(nine, 0);
        assert_eq!(
            f.last().round_kind,
            RoundKind::Extra,
            "a 9 is always the wait"
        );
        f.frame(zero, 350);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        f.tick(FIRST_TECHNICAL_SETTLED_MS);
        assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
    }

    /// A one-round bout at 0:00 on round 1: nothing has fallen, so nothing tells a tie yet.
    fn tied_one_round_final() -> Feed {
        let mut end = fr(0, 1, 1);
        end.votes = [0, 4, 0];
        let mut wait = fr(0, 0, 1);
        wait.votes = [0, 4, 0];
        let mut f = Feed::new();
        f.frame(end, 0)
            .frame(running(end, 2), 500)
            .frame(running(wait, 2), 500);
        f
    }

    #[test]
    fn a_one_round_tie_starts_its_extra_round_with_the_sound() {
        let mut extra = fr(1, 0, 2);
        extra.votes = [0, 4, 0];
        let mut f = tied_one_round_final();
        f.sound(0, 5000).frame(running(extra, 2), 30);
        assert_eq!((f.last().round, f.last().round_kind), (2, RoundKind::Extra));
        assert!(f.t.bout_in_progress());
        f.frame(extra, 500);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
    }

    #[test]
    fn a_one_round_tie_starts_its_extra_round_on_live_votes() {
        let mut extra = fr(1, 0, 2);
        extra.votes = [0, 4, 0];
        let mut f = tied_one_round_final();
        f.frame(extra, 5000);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        assert_eq!(f.last().votes.draw, 4);
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn a_clear_after_a_one_round_bout_is_no_extra_round() {
        let mut f = tied_one_round_final();
        f.frame(fr(1, 0, 2), 5000);
        assert_eq!(f.last().round_kind, RoundKind::Regular);
        assert_eq!(f.last().votes, NO_VOTES);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn the_next_round_out_of_a_break_is_no_extra_round() {
        // 06-team 159.346: 1:00, round 2, the sound and votes, out of round 1 at 0:00 with bit 0 set.
        let mut brk = fr(0, 0, 1);
        brk.flags = 1;
        brk.votes = [2, 2, 0];
        let mut next = fr(1, 0, 2);
        next.votes = [2, 2, 0];
        let mut f = Feed::new();
        f.frame(brk, 0).sound(0, 3000).frame(next, 30);
        assert_eq!(f.last().round_kind, RoundKind::Regular);

        // The same from a journal that stopped just before bit 0 came up.
        let mut last = journal_state(Mode::Sparring, 0, 0, 1);
        last.votes = Votes {
            red: 2,
            draw: 2,
            blue: 0,
        };
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        f.frame(brk, 0).sound(0, 3000).frame(next, 30);
        assert_eq!(f.last().round_kind, RoundKind::Regular);
    }

    /// Resumes from a stopped state with live votes, and feeds the same board again.
    fn resumed_same_board(kind: RoundKind, seconds: u8, round: u8) -> Feed {
        let mut last = journal_state(Mode::Sparring, 0, seconds, round);
        last.round_kind = kind;
        last.votes.draw = 4;
        let mut same = fr(0, seconds, round);
        same.votes = [0, 4, 0];
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        f.frame(same, 0);
        f
    }

    #[test]
    fn resume_keeps_the_round_kind() {
        for (kind, seconds, round) in [
            (RoundKind::Extra, 30, 2),
            (RoundKind::Extra, 0, 9),
            (RoundKind::FirstTechnical, 0, 0),
        ] {
            let f = resumed_same_board(kind, seconds, round);
            assert!(f.states().is_empty(), "{kind:?} round {round}");
        }
    }

    #[test]
    fn resume_keeps_the_tied_wait() {
        let mut f = resumed_same_board(RoundKind::Regular, 0, 1);
        let mut extra = fr(1, 0, 2);
        extra.votes = [0, 4, 0];
        f.sound(0, 1000).frame(extra, 30);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
    }

    #[test]
    fn resume_keeps_the_tally_for_its_hold() {
        let mut last = journal_state(Mode::TeamSparring, 0, 0, 2);
        last.flags.in_break = true;
        last.flags.main_timer_running = true;
        last.red.points[4] = 4;
        last.team = Some(TeamTally {
            red: 4,
            blue: 0,
            draws: 0,
        });
        let mut brk = fr(0, 0, 2);
        brk.flags = 1;
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        f.frame(brk, 0);
        assert_eq!(f.t.state().unwrap().team.unwrap().red, 4);
    }

    #[test]
    fn attempt_follows_the_result_of_the_stage_memory() {
        let mut f = Feed::new();
        let hundred = |s: u8| {
            let mut x = fr(0, s, 0x37);
            x.a.cells = [100; 5];
            x.b.cells = [100; 5];
            x.votes = [0, 5, 0];
            x
        };
        f.frame(fr(0, 0, 0x37), 0).frame(hundred(1), 100);
        assert_eq!(f.last().round, 1);
        let mut total = hundred(3);
        total.a.cells[4] = 0;
        total.b.cells[4] = 0;
        f.frame(total, 100);
        f.frame(fr(0, 0, 0x37), 100).frame(hundred(1), 100);
        assert_eq!(f.last().round, 2, "a tie makes the next attempt");
    }

    #[test]
    fn a_winning_device_total_cannot_end_individually_tied_extra_tuls() {
        let mut feed = Feed::new();
        let frame = |stage, a, b| {
            let mut frame = fr(0, stage, 0x37);
            frame.a.cells = a;
            frame.b.cells = b;
            frame
        };
        feed.frame(frame(1, [100; 5], [100; 5]), 0);
        feed.frame(frame(3, [100; 5], [100; 5]), 100);
        feed.frame(
            frame(1, [100, 100, 95, 95, 100], [90, 90, 100, 100, 100]),
            100,
        );
        feed.frame(
            frame(2, [95, 95, 100, 100, 100], [100, 100, 90, 90, 100]),
            100,
        );
        feed.frame(
            frame(3, [195, 195, 195, 195, 0], [190, 190, 190, 190, 0]),
            100,
        );
        feed.frame(frame(1, [100; 5], [100; 5]), 100);
        assert_eq!(feed.last().round, 3);
    }

    #[test]
    fn stages_run_in_the_engines_meaning() {
        let mut f = Feed::new();
        let mut one = fr(0, 1, 0x37);
        one.a.cells = [100; 5];
        one.b.cells = [100; 5];
        f.frame(one, 0);
        assert!(f.last().flags.main_timer_running);
        let mut result = one;
        result.seconds = 3;
        f.frame(result, 100);
        assert!(!f.last().flags.main_timer_running);
    }

    #[test]
    fn team_tul_result_at_zero_goes_out_at_three() {
        // 06-team 319.764
        let mut f = Feed::new();
        let mut one = fr(0, 1, 0x38);
        one.a.cells = [100, 94, 100, 100, 100];
        one.b.cells = [100; 5];
        f.frame(one, 0);
        f.sound(0xDC, 100);
        let mut shown = fr(0, 0, 0x38);
        shown.a.cells = [100, 94, 100, 98, 98];
        shown.b.cells = [100, 100, 100, 98, 98];
        f.frame(shown, 100);
        assert_eq!(f.last().timer.seconds, 3);
        f.sound(0xDC, 500).frame(fr(0, 0, 0x38), 100);
        assert_eq!(f.last().timer.seconds, 0);
    }

    #[test]
    fn traditional_counts_past_fifty_nine() {
        let mut f = Feed::new();
        f.frame(fr(0, 75, 0x39), 0);
        assert_eq!(
            f.last().timer,
            ClockTime {
                minutes: 0,
                seconds: 75
            }
        );
    }

    #[test]
    fn counters_go_out_raw_once_per_change() {
        let mut f = Feed::new();
        f.frame(fr(0, 1, 0x37), 0);
        let mut block = vec![0u8; 60];
        block[1] = 3;
        for _ in 0..3 {
            f.t.on_frame(&Frame::TulCounters(block.clone()), 10, &mut f.out);
        }
        block[1] = 4;
        f.t.on_frame(&Frame::TulCounters(block.clone()), 20, &mut f.out);
        let raws: Vec<_> = f
            .out
            .iter()
            .filter(|e| matches!(e, DeviceEvent::Raw(DeviceRaw::TulCounters { .. })))
            .collect();
        assert_eq!(raws.len(), 2);
    }

    #[test]
    fn unknown_bytes_and_sounds_go_out_raw() {
        let mut f = Feed::new();
        f.t.on_frame(&Frame::Unknown(vec![0x11, 0x22]), 0, &mut f.out);
        f.sound(0xD1, 10);
        assert_eq!(
            f.out[0],
            DeviceEvent::Raw(DeviceRaw::Unknown { hex: "1122".into() })
        );
        assert_eq!(
            f.out[1],
            DeviceEvent::Raw(DeviceRaw::Unknown { hex: "b6d1".into() })
        );
    }

    #[test]
    fn unknown_runs_stop_at_the_cap_and_are_counted() {
        let mut f = Feed::new();
        let run = vec![0x55u8; 1024];
        for _ in 0..(UNKNOWN_CAP_BYTES / 1024 + 10) {
            f.t.on_frame(&Frame::Unknown(run.clone()), 0, &mut f.out);
        }
        let unknown = f
            .out
            .iter()
            .filter(|e| matches!(e, DeviceEvent::Raw(DeviceRaw::Unknown { .. })))
            .count();
        assert_eq!(unknown, UNKNOWN_CAP_BYTES / 1024);
        assert_eq!(f.t.unknown_dropped(), 10);
        assert_eq!(
            f.out.last(),
            Some(&DeviceEvent::Raw(DeviceRaw::EventsDropped { count: 1 }))
        );
    }

    #[test]
    fn the_unknown_cap_is_per_connection() {
        let mut f = Feed::new();
        for _ in 0..(UNKNOWN_CAP_BYTES / 1024 + 3) {
            f.t.on_frame(&Frame::Unknown(vec![0x55; 1024]), 0, &mut f.out);
        }
        assert_eq!(f.t.unknown_dropped(), 3);
        f.t.new_connection();
        assert_eq!(f.t.unknown_dropped(), 0);
        f.out.clear();
        f.t.on_frame(&Frame::Unknown(vec![0x55; 1024]), 0, &mut f.out);
        assert!(matches!(
            f.out.as_slice(),
            [DeviceEvent::Raw(DeviceRaw::Unknown { .. })]
        ));
    }

    #[test]
    fn press_counters_never_change_a_state() {
        let mut f = Feed::new();
        f.frame(fr(0, 1, 0x37), 0);
        let before = f.states().len();
        f.t.on_frame(&Frame::TulCounters(vec![1; 60]), 100, &mut f.out);
        assert_eq!(f.states().len(), before);
    }

    fn tul_board(seconds: u8, a: [u8; 5], b: [u8; 5]) -> StateFrame {
        let mut x = fr(0, seconds, 0x37);
        x.a.cells = a;
        x.b.cells = b;
        x.votes = [0, 5, 0];
        x
    }

    #[test]
    fn a_winner_makes_the_next_attempt_the_first() {
        let mut f = Feed::new();
        // A tie first, so that the attempt has somewhere to fall from.
        f.frame(tul_board(1, [100; 5], [100; 5]), 0);
        f.frame(
            tul_board(3, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
            100,
        );
        assert_eq!(f.last().round, 1, "the result still belongs to its attempt");
        f.frame(fr(0, 0, 0x37), 100);
        assert_eq!(f.last().round, 2, "shown from the clear, as in the engine");
        f.frame(tul_board(1, [100; 5], [90; 5]), 100);
        f.frame(
            tul_board(3, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0]),
            100,
        );
        assert_eq!(f.last().round, 2);
        f.frame(fr(0, 0, 0x37), 100);
        assert_eq!(f.last().round, 1);
    }

    #[test]
    fn the_result_is_added_from_the_stages_not_from_the_total() {
        // Judge 5 reads 00 in the total (04-tul-2 144.972). Red wins 2-3-0 on the stages; the total
        // alone would read 1-4-0, a tie, and make the next attempt 2.
        let mut f = Feed::new();
        f.frame(
            tul_board(1, [100, 100, 100, 100, 90], [100, 100, 100, 90, 80]),
            0,
        );
        f.frame(tul_board(2, [100; 5], [100; 5]), 100);
        f.frame(
            tul_board(3, [200, 200, 200, 200, 0], [200, 200, 200, 190, 0]),
            100,
        );
        f.frame(fr(0, 0, 0x37), 100);
        assert_eq!(f.last().round, 1);
    }

    #[test]
    fn a_restarted_stage_counts_its_last_board_in_the_attempt() {
        // 04-tul-2 143.0: `DD` at the last stage goes back to 100. The cards before it no longer count.
        let mut f = Feed::new();
        f.frame(tul_board(1, [100; 5], [100; 5]), 0);
        f.frame(tul_board(2, [80; 5], [100; 5]), 100);
        f.frame(tul_board(2, [0; 5], [0; 5]), 100);
        f.frame(tul_board(2, [100; 5], [100; 5]), 100);
        f.frame(
            tul_board(3, [200, 200, 200, 200, 0], [200, 200, 200, 200, 0]),
            100,
        );
        f.frame(fr(0, 0, 0x37), 100);
        assert_eq!(f.last().round, 2, "a tie, not Blue's win on the old cards");
    }

    #[test]
    fn stage_one_again_forgets_a_second_stage_without_a_result() {
        let mut f = Feed::new();
        f.frame(tul_board(1, [100; 5], [100; 5]), 0);
        f.frame(tul_board(2, [100; 5], [50; 5]), 100);
        f.frame(fr(0, 0, 0x37), 100);
        f.frame(tul_board(1, [100; 5], [100; 5]), 100);
        f.frame(
            tul_board(3, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
            100,
        );
        f.frame(fr(0, 0, 0x37), 100);
        assert_eq!(f.last().round, 2, "the 50s are gone: a tie");
    }

    #[test]
    fn a_power_on_board_does_not_touch_the_attempt() {
        // A power-on board after a cleared stage loses nothing: no reset, and the attempt stays. Not
        // 04-tul-2 131.023, which came in the first tul's stage and is a reset (tests/no_restart.rs).
        let mut f = Feed::new();
        f.frame(tul_board(1, [100; 5], [100; 5]), 0);
        f.frame(
            tul_board(3, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
            100,
        );
        f.frame(fr(0, 0, 0x37), 100);
        f.frame(fr(2, 0, 2), 100).frame(fr(0, 0, 0x37), 6000);
        assert_eq!(f.last().round, 2);
    }

    #[test]
    fn another_mode_starts_the_count_over() {
        let tied = |f: &mut Feed| {
            f.frame(tul_board(1, [100; 5], [100; 5]), 0);
            f.frame(
                tul_board(3, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
                100,
            );
            f.frame(fr(0, 0, 0x37), 100);
            assert_eq!(f.last().round, 2);
        };
        let mut f = Feed::new();
        tied(&mut f);
        f.frame(fr(0, 0, 0x38), 100);
        assert_eq!(f.last().round, 1, "team tul counts its own");

        let mut f = Feed::new();
        tied(&mut f);
        let mut live = fr(1, 50, 1);
        live.votes = [0, 4, 0];
        f.frame(live, 100)
            .frame(running(live, 2), 500)
            .frame(fr(0, 0, 0x37), 100);
        assert_eq!(f.last().round, 1, "a sparring bout was held in between");
    }

    #[test]
    fn stage_flags_stand_on_the_seconds_field_not_on_the_bits() {
        let mut f = Feed::new();
        let mut one = tul_board(1, [100; 5], [100; 5]);
        one.flags = 2;
        f.frame(fr(0, 0, 0x37), 0).frame(one, 100);
        f.tick(BLINK_WINDOW_MS * 3);
        assert!(f.last().flags.main_timer_running, "no blink in a tul stage");
        assert!(f.t.expects_traffic());

        let mut result = tul_board(3, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]);
        result.flags = 6;
        f.frame(result, 100);
        result.flags = 0;
        f.frame(result, 100);
        let s = f.last();
        assert!(!s.flags.main_timer_running);
        assert!(!s.flags.extra_timer_running);
    }

    #[test]
    fn seconds_outside_the_stages_are_stage_zero() {
        // 02-modes 190.625: a passing `F` key shows 0:30, with stale votes.
        let mut passing = fr(0, 30, 0x37);
        passing.votes = [0, 5, 0];
        let mut f = Feed::new();
        f.frame(fr(1, 30, 1), 0).frame(passing, 1500);
        let s = f.last();
        assert_eq!((s.mode, s.timer), (Mode::Tul, ClockTime::ZERO));
        assert_eq!(s.votes, NO_VOTES);
        assert!(!s.flags.main_timer_running);
        assert!(!f.t.bout_in_progress());
        f.frame(passing, 16);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_tul_clear_is_idle_whatever_step_it_took() {
        // 04-tul-2 146.267 with stale votes; 06-team 320.516 stays at 0:00 from the result frame.
        let mut clear = fr(0, 0, 0x37);
        clear.votes = [0, 5, 0];
        let mut f = Feed::new();
        f.frame(tul_board(1, [100; 5], [100; 5]), 0)
            .frame(clear, 100);
        assert_eq!(f.last().votes, NO_VOTES);
        assert!(!f.t.bout_in_progress());

        let mut one = fr(0, 1, 0x38);
        one.a.cells = [100; 5];
        one.b.cells = [100; 5];
        let mut shown = fr(0, 0, 0x38);
        shown.a.cells = [100, 94, 100, 98, 98];
        shown.b.cells = [100, 100, 100, 98, 98];
        shown.votes = [0, 4, 1];
        let mut cleared = fr(0, 0, 0x38);
        cleared.votes = [0, 5, 0];
        one.b.cells = [90; 5]; // Red wins on the stage: nothing is left to perform after the clear.
        let mut f = Feed::new();
        f.frame(one, 0).sound(0xDC, 100).frame(shown, 100);
        assert!(f.t.bout_in_progress());
        f.frame(shown, 100);
        assert_eq!(
            f.last().timer.seconds,
            3,
            "the result holds without the sound"
        );
        f.sound(0xDC, 500).frame(cleared, 100);
        assert_eq!(f.last().votes, NO_VOTES);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn team_tul_on_zero_without_the_sound_is_as_sent() {
        let mut f = Feed::new();
        let mut one = fr(0, 1, 0x38);
        one.a.cells = [100; 5];
        let mut zero = one;
        zero.seconds = 0;
        f.frame(one, 0).frame(zero, 100);
        assert_eq!(f.last().timer.seconds, 0);
    }

    #[test]
    fn a_team_tul_result_counts_for_the_attempt() {
        let mut f = Feed::new();
        let mut one = fr(0, 1, 0x38);
        one.a.cells = [100; 5];
        one.b.cells = [100; 5];
        let mut shown = fr(0, 0, 0x38);
        shown.a.cells = [100, 100, 100, 98, 98];
        shown.b.cells = [100, 100, 100, 98, 98];
        f.frame(one, 0).sound(0xDC, 100).frame(shown, 100);
        f.sound(0xDC, 500).frame(fr(0, 0, 0x38), 100);
        assert_eq!(f.last().round, 2, "the stage's cards tied");
    }

    #[test]
    fn resume_keeps_the_attempt() {
        let mut last = journal_state(Mode::Tul, 0, 0, 2);
        last.votes.draw = 5;
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        f.frame(tul_board(1, [100; 5], [100; 5]), 0);
        assert_eq!(f.last().round, 2);
    }

    /// A traditional board: the timer, side A's and side B's cells, the device's votes.
    fn trad(seconds: u8, a: u8, b: u8, votes: [u8; 3]) -> StateFrame {
        let mut x = fr(0, seconds, 0x39);
        x.a.cells = [a; 5];
        x.b.cells = [b; 5];
        x.votes = votes;
        x
    }

    #[test]
    fn traditional_runs_right_up_to_its_autostop() {
        // 05-trad 5.922 to 7.122: the last toggle comes 1.2 s before the autostop frame.
        let (run, on) = (trad(73, 100, 100, [0, 5, 0]), trad(74, 100, 100, [0, 5, 0]));
        let mut f = Feed::new();
        f.frame(run, 0).frame(on, 500);
        for _ in 0..12 {
            f.frame(on, 100);
            assert!(f.t.state().unwrap().flags.main_timer_running);
        }
        f.frame(running(trad(75, 0, 100, [0, 0, 5]), 2), 100);
        assert!(f.last().flags.main_timer_running);
        f.tick(TRADITIONAL_BLINK_WINDOW_MS);
        assert!(
            !f.last().flags.main_timer_running,
            "stopped, within the window"
        );
    }

    #[test]
    fn the_longer_window_is_traditionals_alone() {
        let mut f = Feed::new();
        let (one, two) = (fr(1, 50, 1), fr(1, 49, 1));
        f.frame(one, 0).frame(two, 500);
        f.tick(BLINK_WINDOW_MS);
        assert!(!f.last().flags.main_timer_running);
    }

    #[test]
    fn a_zero_board_between_attempts_is_no_idle() {
        // 05-trad 249.978 to 251.386: `DC`, 784 ms of zeros with fl02, then the zeroed side's board.
        let mut f = Feed::new();
        f.frame(trad(0, 100, 100, [0, 5, 0]), 0);
        f.frame(trad(30, 100, 100, [0, 5, 0]), 1000);
        f.frame(trad(31, 100, 100, [0, 5, 0]), 500);
        assert!(f.t.bout_in_progress());
        f.sound(0xDC, 500);
        f.frame(running(trad(0, 0, 0, [0, 5, 0]), 2), 112);
        assert!(f.t.bout_in_progress());
        assert_eq!(f.last().votes.draw, 5, "the votes are not idle's");
        f.frame(running(trad(0, 0, 0, [0, 5, 0]), 2), 700);
        assert!(f.t.bout_in_progress());
        f.frame(running(trad(0, 100, 0, [5, 0, 0]), 2), 84);
        assert!(f.t.bout_in_progress());
        assert_eq!(f.last().votes.red, 5);
    }

    #[test]
    fn stale_votes_on_a_zero_board_after_a_run_stay_a_bout() {
        // 05-trad 195.803 to 198.314: two zero boards, the second going to a fresh one.
        let mut f = Feed::new();
        f.frame(running(trad(0, 100, 0, [5, 0, 0]), 2), 0);
        f.frame(trad(1, 100, 0, [5, 0, 0]), 500);
        f.sound(0xDC, 80);
        f.frame(running(trad(0, 0, 0, [5, 0, 0]), 2), 128);
        assert!(f.t.bout_in_progress());
        f.frame(running(trad(0, 100, 0, [5, 0, 0]), 2), 800);
        assert!(f.t.bout_in_progress());
        f.sound(0xDC, 1200);
        f.frame(running(trad(0, 0, 0, [5, 0, 0]), 2), 112);
        assert!(f.t.bout_in_progress());
        f.frame(running(trad(0, 100, 100, [0, 5, 0]), 2), 112);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_zero_board_before_a_fresh_one_is_idle_when_no_run_was_on() {
        // 02-modes 77.475, 05-trad 20.494: choosing the mode, stale votes.
        let mut f = Feed::new();
        f.frame(fr(2, 0, 2), 0);
        f.frame(trad(0, 0, 0, [0, 0, 5]), 1000);
        assert!(!f.t.bout_in_progress());
        assert_eq!(f.last().votes, NO_VOTES);
    }

    #[test]
    fn leaving_traditional_after_a_run_is_idle() {
        // 05-trad 18.047: the zeroed board gives way to another mode's idle.
        let mut f = Feed::new();
        f.frame(trad(74, 100, 100, [0, 5, 0]), 0);
        f.frame(running(trad(75, 0, 100, [0, 0, 5]), 2), 1000);
        f.tick(5000);
        let mut team = fr(1, 0, 5);
        team.votes = [0, 0, 5];
        f.frame(team, 5000);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn traditional_round_is_the_attempt() {
        let fresh = trad(0, 100, 100, [0, 5, 0]);
        // Both out of time (05-trad 338.527): the next fresh board is the next attempt.
        let mut f = Feed::new();
        f.frame(fresh, 0).frame(trad(1, 100, 100, [0, 5, 0]), 1000);
        assert_eq!(f.last().round, 1);
        f.frame(trad(75, 100, 0, [5, 0, 0]), 1000);
        f.frame(trad(75, 0, 0, [0, 5, 0]), 80000);
        assert_eq!(f.last().round, 1, "the tie still belongs to its attempt");
        f.frame(trad(0, 0, 0, [0, 5, 0]), 1000).frame(fresh, 112);
        assert_eq!(f.last().round, 2);

        // One side out of time decides: the next fresh board starts over.
        f.frame(trad(1, 100, 100, [0, 5, 0]), 1000);
        f.frame(trad(75, 0, 100, [0, 0, 5]), 80000);
        assert_eq!(f.last().round, 2);
        f.frame(fresh, 1000);
        assert_eq!(f.last().round, 1);
    }

    #[test]
    fn a_zero_board_with_no_run_seen_is_no_tie() {
        // 06-team 0.017 opens on 0:75, all zero.
        let mut f = Feed::new();
        f.frame(trad(75, 0, 0, [0, 5, 0]), 0);
        f.frame(trad(0, 100, 100, [0, 5, 0]), 90000);
        assert_eq!(f.last().round, 1);
    }

    /// A tul tied at its result, then cleared with stale votes.
    fn tul_tied_and_cleared() -> Feed {
        let mut clear = fr(0, 0, 0x37);
        clear.votes = [0, 5, 0];
        let mut f = Feed::new();
        f.frame(tul_board(1, [100; 5], [100; 5]), 0);
        f.frame(
            tul_board(3, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
            100,
        );
        f.frame(clear, 100);
        f
    }

    #[test]
    fn the_clear_after_a_tie_keeps_the_meeting_in_progress() {
        // 04-tul-2 146.267 to 147.195: the board is idle's, and the next attempt is due.
        let mut f = tul_tied_and_cleared();
        let s = f.last();
        assert_eq!((s.timer, s.round), (ClockTime::ZERO, 2));
        assert_eq!(s.votes, NO_VOTES);
        assert!(!s.flags.main_timer_running);
        assert!(f.t.bout_in_progress());
        assert!(!f.t.expects_traffic());
        f.tick(5000);
        assert!(f.t.bout_in_progress());

        // The next attempt decides, and the clear after it is free again.
        f.frame(tul_board(1, [100; 5], [90; 5]), 100);
        f.frame(
            tul_board(3, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0]),
            100,
        );
        f.frame(fr(0, 0, 0x37), 100);
        assert_eq!(f.last().round, 1);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_tie_stays_unresolved_through_a_power_on_board_and_a_restart() {
        // 04-tul-2 131.023: the board is another mode's for a while.
        let mut f = tul_tied_and_cleared();
        f.frame(fr(2, 0, 2), 100);
        assert!(f.t.bout_in_progress());
        f.frame(fr(0, 0, 0x37), 6000);
        assert_eq!(f.last().round, 2);
        assert!(f.t.bout_in_progress());

        let resumed = Tracker::resume(f.last().clone());
        assert!(resumed.bout_in_progress(), "the same from the journal");
    }

    /// A traditional run of 1:05 on these cards, ended by `Stop`: the clock back to 0:00.
    /// The stop passes the all-zero board at 0:00 (05-trad 196.011, 250.602).
    fn trad_run(f: &mut Feed, red: [u8; 5], blue: [u8; 5], votes: [u8; 3]) {
        let at = |seconds| {
            let mut x = trad(seconds, 100, 100, votes);
            x.a.cells = red;
            x.b.cells = blue;
            x
        };
        f.frame(at(1), 1000).frame(at(65), 64000);
        f.frame(trad(0, 0, 0, votes), 800).frame(at(0), 200);
    }

    #[test]
    fn a_tie_on_the_votes_keeps_the_traditional_meeting_in_progress() {
        let fresh = trad(0, 100, 100, [0, 0, 0]);
        let one_down = [98, 100, 100, 100, 100];
        let tied = |f: &mut Feed| {
            f.frame(fresh, 0);
            trad_run(f, one_down, [100; 5], [0, 4, 1]);
            trad_run(f, one_down, [100; 5], [0, 4, 1]);
            f.tick(5000);
            f.frame(trad(0, 0, 0, [0, 4, 1]), 1000).frame(fresh, 112);
        };
        let mut f = Feed::new();
        tied(&mut f);
        assert_eq!(f.last().round, 2, "the engine's round after the tie");
        assert!(f.t.bout_in_progress());
        f.tick(5000);
        assert!(f.t.bout_in_progress());

        // The next attempt decides, and the fresh board after it is free again.
        let red_down = [100, 100, 100, 98, 100];
        trad_run(&mut f, red_down, [100; 5], [0, 4, 1]);
        trad_run(&mut f, red_down, [98, 98, 98, 100, 100], [3, 1, 1]);
        f.frame(fresh, 1000);
        assert_eq!(f.last().round, 1);
        assert!(!f.t.bout_in_progress());

        // Selecting a bout ends the unresolved tie.
        let mut f = Feed::new();
        tied(&mut f);
        f.t.expect_mode(Mode::TraditionalSparring);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_stop_pressed_late_in_the_second_ends_the_run() {
        // 05-trad 250.5: the press comes late in the second, the zero board 1.1 s after the last rise
        // and the cards frame 2.0 s after it.
        let fresh = trad(0, 100, 100, [0, 0, 0]);
        let one_down = [98, 100, 100, 100, 100];
        let late_run = |f: &mut Feed| {
            let at = |seconds| {
                let mut x = trad(seconds, 100, 100, [0, 4, 1]);
                x.a.cells = one_down;
                x
            };
            // Two frames a second with the running bit blinking; the clock rises on the first.
            for seconds in 1..=65 {
                f.frame(running(at(seconds), 2), 500)
                    .frame(at(seconds), 500);
            }
            f.frame(trad(0, 0, 0, [0, 4, 1]), 600).frame(at(0), 900);
        };
        let mut f = Feed::new();
        f.frame(fresh, 0);
        late_run(&mut f);
        late_run(&mut f);
        f.tick(5000);
        let setup = champ_bout::BoutSetup::sparring(champ_bout::ROUND_PRESETS[0])
            .with_mode(Mode::TraditionalSparring);
        let states: Vec<BoutState> = f.states().into_iter().cloned().collect();
        assert!(
            champ_bout::derive_tul(&setup, &states).another_tul_due,
            "the rules layer reads the same frames as a tie"
        );
        f.frame(trad(0, 0, 0, [0, 4, 1]), 1000).frame(fresh, 112);
        assert_eq!(f.last().round, 2, "the tie by votes reaches attempt 2");
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn an_untouched_tie_is_seen_and_keeps_the_meeting_in_progress() {
        // 0-5-0 with nothing taken from anyone: the boards are all fresh at 0:00.
        let fresh = trad(0, 100, 100, [0, 0, 0]);
        let mut f = Feed::new();
        f.frame(fresh, 0);
        trad_run(&mut f, [100; 5], [100; 5], [0, 5, 0]);
        assert!(f.t.bout_in_progress(), "Red has run, the board reads idle");
        trad_run(&mut f, [100; 5], [100; 5], [0, 5, 0]);
        f.frame(fresh, 1000);
        assert_eq!(f.last().round, 2);
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn reds_run_alone_keeps_the_bout_in_progress_until_expect_mode() {
        let fresh = trad(0, 100, 100, [0, 0, 0]);
        let mut f = Feed::new();
        f.frame(fresh, 0);
        assert!(!f.t.bout_in_progress());
        trad_run(&mut f, [100; 5], [100; 5], [0, 5, 0]);
        f.tick(5000);
        assert!(!f.last().flags.main_timer_running);
        assert!(f.t.bout_in_progress());
        f.t.expect_mode(Mode::TraditionalSparring);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn an_abort_standing_before_the_next_start_is_no_run() {
        // `TRADITIONAL_ABORT_SHAPE` under `ClockToZero`: the clock stands at 1:02, then Red starts again.
        let fresh = trad(0, 100, 100, [0, 0, 0]);
        let mut f = Feed::new();
        f.frame(fresh, 0);
        f.frame(trad(1, 100, 100, [0, 5, 0]), 1000);
        f.frame(trad(62, 100, 100, [0, 5, 0]), 61000);
        f.tick(3000);
        f.frame(trad(0, 100, 100, [0, 5, 0]), 1000);
        assert!(!f.t.bout_in_progress(), "nothing ran to its end");
        trad_run(&mut f, [100; 5], [100; 5], [0, 5, 0]);
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn a_tie_is_seen_in_either_stop_shape() {
        use champ_bout::guesses::TraditionalStopShape::KeepsSeconds;
        // The stop keeps its seconds; the run ends when the clock drops after standing.
        let fresh = trad(0, 100, 100, [0, 0, 0]);
        let one_down = [98, 100, 100, 100, 100];
        let at = |seconds, votes| {
            let mut x = trad(seconds, 100, 100, votes);
            x.a.cells = one_down;
            x
        };
        let mut f = Feed::new();
        f.frame(fresh, 0);
        f.t.attempts.stop_shape = KeepsSeconds;
        for _ in 0..2 {
            f.frame(at(0, [0, 4, 1]), 1000);
            f.frame(at(1, [0, 4, 1]), 1000)
                .frame(at(65, [0, 4, 1]), 64000);
            f.tick(3000);
        }
        f.frame(fresh, 1000);
        assert!(f.t.attempts.vote_tied);
        f.frame(fresh, 100);
        assert_eq!(f.last().round, 2);
        assert!(f.t.bout_in_progress());
    }

    #[test]
    fn a_decided_traditional_bout_is_no_tie() {
        let fresh = trad(0, 100, 100, [0, 0, 0]);
        let mut f = Feed::new();
        f.frame(fresh, 0);
        let red_down = [98, 98, 98, 100, 100];
        trad_run(&mut f, red_down, [100; 5], [0, 2, 3]);
        trad_run(&mut f, red_down, [100; 5], [0, 2, 3]);
        f.frame(fresh, 1000);
        assert_eq!(f.last().round, 1);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_fresh_traditional_board_after_a_tie_keeps_the_meeting_in_progress() {
        let fresh = trad(0, 100, 100, [0, 5, 0]);
        let mut f = Feed::new();
        f.frame(fresh, 0).frame(trad(1, 100, 100, [0, 5, 0]), 1000);
        f.frame(trad(75, 0, 0, [0, 5, 0]), 80000);
        f.tick(5000);
        f.frame(fresh, 1000);
        let s = f.last();
        assert_eq!((s.round, s.votes), (2, NO_VOTES));
        assert!(f.t.bout_in_progress());

        f.frame(trad(1, 100, 100, [0, 5, 0]), 1000);
        f.frame(trad(75, 100, 0, [5, 0, 0]), 80000);
        f.tick(5000);
        f.frame(fresh, 1000);
        assert_eq!(f.last().round, 1);
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn expect_mode_clears_an_unresolved_tie() {
        let mut f = tul_tied_and_cleared();
        assert!(f.t.bout_in_progress());
        f.t.expect_mode(Mode::Tul);
        assert!(!f.t.bout_in_progress());
        f.frame(fr(0, 0, 0x37), 100);
        assert_eq!(f.last().round, 1, "the new bout's first attempt");
        assert!(!f.t.bout_in_progress());
    }

    fn restarted(f: &Feed) -> bool {
        f.out.contains(&DeviceEvent::Link(LinkEvent::Restarted))
    }

    #[test]
    fn reset_is_told_from_a_clear() {
        // Mid-round, no end: a reset.
        let mut f = Feed::new();
        let mut mid = fr(1, 20, 1);
        mid.a.cells[0] = 3;
        mid.votes = [1, 3, 0];
        f.frame(mid, 0).frame(fr(2, 0, 2), 1000);
        assert!(restarted(&f));
        assert_eq!(f.last().timer.minutes, 2);

        // The same frame after D4: a clear (03-sparring-5).
        let mut f = Feed::new();
        f.frame(mid, 0).sound(0xD4, 500).frame(fr(2, 0, 2), 1000);
        assert!(!restarted(&f));

        // At program start, and from idle.
        let mut f = Feed::new();
        f.frame(fr(2, 0, 2), 0);
        assert!(!restarted(&f));
        let mut f = Feed::new();
        f.frame(fr(1, 0, 2), 0).frame(fr(2, 0, 2), 1000);
        assert!(!restarted(&f));

        // F2 leaves stale votes: not a power-on frame (02-modes).
        let mut stale = fr(2, 0, 2);
        stale.votes = [0, 5, 0];
        let mut f = Feed::new();
        f.frame(mid, 0).frame(stale, 1000);
        assert!(!restarted(&f));
    }

    #[test]
    fn reset_in_a_break_a_tied_wait_and_a_tul_stage() {
        let mut brk = fr(0, 0, 1);
        brk.flags = 1;
        brk.a.cells[0] = 2;
        let mut f = Feed::new();
        f.frame(brk, 0).frame(fr(2, 0, 2), 500);
        assert!(restarted(&f));

        let mut f = tied_final();
        f.frame(fr(2, 0, 2), 500);
        assert!(restarted(&f));

        let mut stage = fr(0, 2, 0x37);
        stage.a.cells = [100; 5];
        stage.b.cells = [100; 5];
        let mut f = Feed::new();
        f.frame(stage, 0).frame(fr(2, 0, 2), 500);
        assert!(restarted(&f));
        assert_eq!(f.last().mode, Mode::Sparring);
    }

    #[test]
    fn decided_final_round_then_a_clear_is_no_reset() {
        let mut won = fr(0, 0, 1);
        won.a.cells = [5, 5, 5, 5, 0];
        won.votes = [4, 0, 0];
        let mut f = Feed::new();
        f.frame(won, 0).frame(fr(2, 0, 2), 3000);
        assert!(!restarted(&f));
    }

    #[test]
    fn resume_from_the_journal_sees_a_reset_at_the_first_frame() {
        let mut last = BoutState::blank(Mode::Sparring);
        last.timer = ClockTime {
            minutes: 1,
            seconds: 2,
        };
        last.round = 1;
        last.red.points[0] = 4;
        let (mut t, mut out) = (Tracker::resume(last), vec![]);
        t.on_frame(&Frame::State(fr(2, 0, 2)), 0, &mut out);
        assert_eq!(out[0], DeviceEvent::Link(LinkEvent::Restarted));
    }

    #[test]
    fn a_reset_leaves_an_idle_board_and_goes_out_once() {
        let mut f = Feed::new();
        let mut mid = running(fr(1, 20, 1), 2);
        mid.a.cells[0] = 3;
        f.frame(fr(1, 21, 1), 0).frame(mid, 500);
        assert!(f.t.bout_in_progress());
        f.frame(fr(2, 0, 2), 300).frame(fr(2, 0, 2), 20);
        let resets = f
            .out
            .iter()
            .filter(|e| matches!(e, DeviceEvent::Link(LinkEvent::Restarted)));
        assert_eq!(resets.count(), 1, "twice the same frame, one reset");
        let s = f.last();
        assert!(
            !s.flags.main_timer_running,
            "the blink of the cut round is gone"
        );
        assert_eq!(s.votes, NO_VOTES);
        assert!(!f.t.bout_in_progress());
        assert!(
            !f.t.expects_traffic(),
            "silence after a reset is no lost link"
        );
    }

    #[test]
    fn a_reset_in_a_team_bout_falls_back_to_sparring_unless_the_setup_says_team() {
        let mut fight = fr(0, 40, 4);
        fight.a.cells[0] = 2;
        let mut f = Feed::new();
        f.frame(fight, 0).frame(fr(2, 0, 2), 500);
        assert!(restarted(&f));
        assert_eq!(f.last().mode, Mode::Sparring);

        let mut f = Feed::new();
        f.t.expect_mode(Mode::TeamSparring);
        f.frame(fight, 0).frame(fr(2, 0, 2), 500);
        assert!(restarted(&f));
        assert_eq!(f.last().mode, Mode::TeamSparring);
    }

    #[test]
    fn a_meeting_cut_by_a_reset_no_longer_holds_a_setup_back() {
        let mut f = tul_tied_and_cleared();
        f.frame(tul_board(1, [100; 5], [100; 5]), 100);
        f.frame(fr(2, 0, 2), 500);
        assert!(restarted(&f));
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_one_second_step_up_is_a_clear_not_a_tick() {
        // Carried case: 1:59 to the power-on 2:00 read as a tick, so the clear read as running.
        let mut paused = fr(1, 59, 1);
        paused.votes = [0, 4, 0];
        let on_the_round = |f: &mut Feed| {
            f.frame(running(paused, 2), 0).frame(paused, 300);
        };
        let mut f = Feed::new();
        on_the_round(&mut f);
        f.sound(0xD4, 100).frame(fr(2, 0, 2), 100);
        assert!(!restarted(&f));
        assert!(!f.last().flags.main_timer_running);
        assert!(!f.t.bout_in_progress());

        // Without D4 the same step is a reset, and the board after it is idle all the same.
        let mut f = Feed::new();
        on_the_round(&mut f);
        f.frame(fr(2, 0, 2), 200);
        assert!(restarted(&f));
        assert!(!f.last().flags.main_timer_running);
    }

    #[test]
    fn a_clear_after_d4_on_the_same_timer_and_round_is_idle() {
        // Carried case: a pause on an empty board at 2:00 of round 2, then D4 and the clear, which
        // shows the same timer and round: no jump, and the round stayed open.
        let mut brk = fr(0, 0, 1);
        brk.flags = 1;
        let mut paused = fr(2, 0, 2);
        paused.votes = [0, 4, 0];
        let started_and_paused = |f: &mut Feed| {
            f.frame(brk, 0).sound(0, 500).frame(paused, 30);
            f.tick(3000);
            assert!(f.t.bout_in_progress());
        };
        let mut f = Feed::new();
        started_and_paused(&mut f);
        f.sound(0xD4, 500).frame(fr(2, 0, 2), 500);
        assert!(!restarted(&f));
        assert!(!f.t.bout_in_progress());
        assert_eq!(f.last().votes, NO_VOTES);

        // The same without D4 is the brief's table: stopped with time left, a reset.
        let mut f = Feed::new();
        started_and_paused(&mut f);
        f.frame(fr(2, 0, 2), 500);
        assert!(restarted(&f));
        assert!(!f.t.bout_in_progress());
    }

    #[test]
    fn a_box_running_while_the_program_was_down_keeps_its_team_and_extra_round() {
        // Carried cases: the device ran on an empty board while the program was down; the first frame
        // jumps more than a second from the journal. Its live votes say it is no clear.
        let mut last = journal_state(Mode::TeamSparring, 1, 0, 2);
        last.votes.draw = 4;
        last.flags.main_timer_running = true;
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        let mut on = fr(0, 40, 2);
        on.votes = [0, 4, 0];
        f.frame(on, 0);
        assert!(!restarted(&f));
        assert_eq!(f.last().mode, Mode::TeamSparring, "the team latch holds");
        assert!(f.t.bout_in_progress());

        let mut last = journal_state(Mode::Sparring, 1, 0, 2);
        last.round_kind = RoundKind::Extra;
        last.votes.draw = 4;
        last.flags.main_timer_running = true;
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        f.frame(on, 0).frame(running(fr(0, 39, 2), 2), 500);
        assert_eq!(f.last().round_kind, RoundKind::Extra);
        assert!(f.last().flags.main_timer_running);

        // A power cut there all the same.
        f.frame(fr(2, 0, 2), 300);
        assert!(restarted(&f));
        assert_eq!(f.last().round_kind, RoundKind::Regular);
    }

    #[test]
    fn a_resumed_result_on_a_tie_makes_the_next_attempt() {
        // Carried case: resumed on 0:03 the tracker had no stages and kept the tied attempt's number.
        let setup =
            champ_bout::BoutSetup::sparring(champ_bout::ROUND_PRESETS[0]).with_mode(Mode::Tul);
        let board = |seconds: u8, red: [u8; 5], blue: [u8; 5]| BoutState {
            timer: ClockTime {
                minutes: 0,
                seconds,
            },
            red: SideState {
                points: red,
                remarks: 0,
                warnings: 0,
            },
            blue: SideState {
                points: blue,
                remarks: 0,
                warnings: 0,
            },
            ..BoutState::blank(Mode::Tul)
        };
        let states = [
            board(1, [100; 5], [100; 5]),
            board(3, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
        ];
        let meeting = champ_bout::derive_tul(&setup, &states);

        let mut f = Feed::new();
        f.t = Tracker::resume(states[1].clone());
        f.frame(fr(0, 0, 0x37), 0);
        assert_eq!(f.last().round, 1, "without the meeting: the old number");

        let mut f = Feed::new();
        f.t = Tracker::resume_with(states[1].clone(), Some(&meeting));
        f.frame(fr(0, 0, 0x37), 0);
        assert_eq!(f.last().round, 2, "a tie makes the next attempt");
        assert!(f.t.bout_in_progress());

        // Resumed in stage 2, the first stage's cards still count in the result: Red wins on them,
        // where the second stage alone is a tie.
        let stages = [
            board(1, [100, 100, 100, 100, 90], [100, 100, 100, 90, 80]),
            board(2, [100; 5], [100; 5]),
        ];
        let meeting = champ_bout::derive_tul(&setup, &stages);
        let after_resume = |meeting: Option<&TulMeeting>| {
            let mut f = Feed::new();
            f.t = Tracker::resume_with(stages[1].clone(), meeting);
            f.frame(tul_board(2, [100; 5], [100; 5]), 0);
            f.frame(
                tul_board(3, [200, 200, 200, 200, 0], [200, 200, 200, 190, 0]),
                100,
            );
            f.frame(fr(0, 0, 0x37), 100);
            f.last().round
        };
        assert_eq!(after_resume(None), 2, "the second stage alone");
        assert_eq!(after_resume(Some(&meeting)), 1, "Red won on the stages");
    }

    #[test]
    fn resume_keeps_a_traditional_tie() {
        let mut last = journal_state(Mode::TraditionalSparring, 0, 75, 1);
        last.votes.draw = 5;
        let mut f = Feed::new();
        f.t = Tracker::resume(last);
        f.frame(trad(0, 100, 100, [0, 5, 0]), 0);
        assert_eq!(f.last().round, 2);
    }
}
