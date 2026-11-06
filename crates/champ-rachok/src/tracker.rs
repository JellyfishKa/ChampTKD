//! Turns device frames into bout states. Device authority: `docs/legacy/10-rachok-capture.md`.

use champ_bout::guesses::SIDE_A_IS_RED;
use champ_bout::{
    BoutState, ClockTime, DeviceEvent, Flags, Mode, RoundKind, SideState, SoundCue, TeamTally,
    Votes,
};

use crate::frame::{SideCells, StateFrame};
use crate::parser::Frame;

/// Bit 1 or bit 2 blinks every half second while its timer runs and sticks when it stops (05-trad,
/// 03-sparring-5). No change for this long means stopped.
pub const BLINK_WINDOW_MS: u64 = 800;

const BIT_BREAK: u8 = 0x01;
const BIT_MAIN: u8 = 0x02;
const BIT_EXTRA: u8 = 0x04;
/// Every cell of a fresh traditional board.
const TRADITIONAL_START: u8 = 100;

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
    /// The state last sent; a state goes out only when it differs.
    last: Option<BoutState>,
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
    idle: bool,
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker::default()
    }

    /// After a program restart: continue from the journal's last state (spec 4.4).
    pub fn resume(last: BoutState) -> Tracker {
        let flags = last.flags;
        let running = flags.main_timer_running || flags.extra_timer_running;
        // Idle always goes out 0-0-0, so votes mean a round was open: a pause on an empty board.
        let votes = last.votes;
        let round_open = running || votes.red != 0 || votes.draw != 0 || votes.blue != 0;
        let at_rest = board_at_rest(last.mode, last.timer, &last.red, &last.blue);
        Tracker {
            team_latched: last.mode == Mode::TeamSparring,
            round_open,
            idle: !round_open && !flags.in_break && at_rest,
            last: Some(last),
            ..Tracker::default()
        }
    }

    /// The mode of the selected bout. Frames that prove otherwise win; see `mode_of`.
    pub fn expect_mode(&mut self, mode: Mode) {
        self.expected = Some(mode);
    }

    pub fn on_frame(&mut self, frame: &Frame, at_ms: u64, out: &mut Vec<DeviceEvent>) {
        match frame {
            Frame::State(f) => self.on_state(f, at_ms, out),
            Frame::Sound(code) => {
                // Unknown codes go out raw in Task 8.
                if let Some(cue) = SoundCue::from_device_code(*code) {
                    if cue == SoundCue::Silence {
                        self.silence_at = Some(at_ms);
                        self.round_open = true;
                    }
                    out.push(DeviceEvent::Sound(cue));
                }
            }
            // `PcRequest` only marks the link alive; counters and unknown bytes are journaled in Task 8.
            Frame::PcRequest | Frame::TulCounters(_) | Frame::Unknown(_) => {}
        }
    }

    /// Called when nothing arrived, so that a stopped timer is seen without a frame.
    pub fn tick(&mut self, at_ms: u64, out: &mut Vec<DeviceEvent>) {
        if self.previous.is_none() {
            return;
        }
        let Some(mut state) = self.last.clone() else {
            return;
        };
        state.flags.main_timer_running = Self::recent(self.main_changed_at, at_ms);
        state.flags.extra_timer_running = Self::recent(self.extra_changed_at, at_ms);
        self.publish(state, out);
    }

    pub fn state(&self) -> Option<&BoutState> {
        self.last.as_ref()
    }

    pub fn bout_in_progress(&self) -> bool {
        self.last.is_some() && !self.idle
    }

    /// What the device transmits regularly in this state: true while a timer runs.
    pub fn expects_traffic(&self) -> bool {
        self.last
            .as_ref()
            .is_some_and(|s| s.flags.main_timer_running || s.flags.extra_timer_running)
    }

    fn recent(changed_at: Option<u64>, at_ms: u64) -> bool {
        changed_at.is_some_and(|t| at_ms.saturating_sub(t) < BLINK_WINDOW_MS)
    }

    fn on_state(&mut self, f: &StateFrame, at_ms: u64, out: &mut Vec<DeviceEvent>) {
        let moved = self.follow_blinks(f, at_ms)
            || match self.previous {
                Some((p, _)) => p.round != f.round,
                None => self
                    .last
                    .as_ref()
                    .is_some_and(|l| moved_since_journal(l, f)),
            };
        let flags = Flags {
            in_break: f.flags & BIT_BREAK != 0,
            main_timer_running: Self::recent(self.main_changed_at, at_ms),
            extra_timer_running: Self::recent(self.extra_changed_at, at_ms),
        };
        self.previous = Some((*f, at_ms));

        self.idle = self.read_idle(f, flags, at_ms, moved);
        let mode = self.mode_of(f);
        let (a, b) = (side_state(&f.a, mode), side_state(&f.b, mode));
        let (red, blue) = if SIDE_A_IS_RED { (a, b) } else { (b, a) };
        let votes = if self.idle { [0; 3] } else { f.votes };
        let state = BoutState {
            mode,
            timer: clock(f),
            red,
            blue,
            // The attempt number in tul-like modes comes with their stages (Task 6).
            round: if mode.is_tul_like() { 1 } else { f.round },
            round_kind: RoundKind::Regular,
            votes: Votes {
                red: votes[0],
                draw: votes[1],
                blue: votes[2],
            },
            flags,
            // Filled from the fifth cells with the round machine (Task 5).
            team: (mode == Mode::TeamSparring).then_some(TeamTally {
                red: 0,
                blue: 0,
                draws: 0,
            }),
        };
        self.publish(state, out);
    }

    /// Notes a toggled bit or a ticking timer. One frame's bit means nothing: it is a half-second phase
    /// and stays set on stopped frames (05-trad 338.527). Only a step of one second is a tick: preset
    /// presses move the timer by 30 s and more inside the window (02-modes 199.182 to 199.534). Returns
    /// whether the timer jumped, which ends any run: the board was cleared or a preset chosen.
    fn follow_blinks(&mut self, f: &StateFrame, at_ms: u64) -> bool {
        let Some((p, p_at)) = self.previous else {
            return false;
        };
        let step = clock(f).total_seconds().abs_diff(clock(&p).total_seconds());
        if step > 1 {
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
    /// since. A fresh traditional board at 0:00 is idle whatever came before: a stopwatch at 0:00 with
    /// 100 on both sides is no pause (05-trad 198.314, reached without a jump).
    fn read_idle(&mut self, f: &StateFrame, flags: Flags, at_ms: u64, moved: bool) -> bool {
        // Only a tul-like round field says what kind of mode it is; the others rest the same way.
        let kind = proven_mode(f.round).unwrap_or(Mode::Sparring);
        let at_rest = board_at_rest(kind, clock(f), &raw_side(&f.a), &raw_side(&f.b));
        let shape = !flags.in_break && at_rest;
        let fresh_traditional =
            shape && kind == Mode::TraditionalSparring && f.a.cells == [TRADITIONAL_START; 5];
        if flags.main_timer_running || flags.extra_timer_running {
            self.round_open = true;
        } else if fresh_traditional || (shape && moved && !Self::recent(self.silence_at, at_ms)) {
            self.round_open = false;
        }
        shape && !self.round_open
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
    fn sounds_go_out_in_line_order_and_unknown_codes_stay_back() {
        let mut f = Feed::new();
        f.sound(0xD8, 0).sound(0xD1, 10).sound(0x00, 10);
        f.t.on_frame(&Frame::PcRequest, f.at, &mut f.out);
        assert_eq!(
            f.out,
            vec![
                DeviceEvent::Sound(SoundCue::LastSeconds),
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
}
