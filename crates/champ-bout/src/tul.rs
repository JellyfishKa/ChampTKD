//! Tul and team tul: levels, deductions, memory of performances, votes on each judge's sum.
//!
//! The stage shows in the timer's seconds (04-tul-1, 04-tul-2): 0:01 first tul, 0:02 second, 0:03
//! result, 0:00 cleared. Team tul at its first stage showed 0:00 for the result on the device (06-team
//! 319.7); the engine shows 0:03 in every case. Votes are live on the current board, and at the
//! result on all five judges' sums from memory, while the fifth cell shows 00 (04-tul-2 144.9).

use serde::{Deserialize, Serialize};

use crate::decision::decide;
use crate::engine::{next_after, Awaiting, Engine, Outcome, Phase, Resume, WinBy};
use crate::guesses::{INDIVIDUAL_TUL_LEVELS_CHANGE_SCORING, TUL_BUTTON_EFFECTS};
use crate::input::{IgnoreReason, JudgeButton, Output, TkButton, TulButton};
use crate::penalties::{disqualification_winner, disqualify};
use crate::timer;
use crate::traditional::{self, TraditionalStage};
use crate::types::{
    BoutState, ClockTime, JudgeId, Mode, Side, SoundCue, TulLevel, Votes, JUDGE_COUNT,
};

/// 10.0 in all three modes: SP3 f, manual "все очки … в положение 10.0", confirmed by the capture of
/// 2026-11-06 (`04-tul-1`, `05-trad`, `06-team`: 64h on the board).
pub const TUL_START_TENTHS: u8 = 100;
/// 0.2, SP3 f.
pub const TUL_ERROR_STEP_TENTHS: u8 = 2;
/// 0.5, SP4 b, SP9 c.
pub const LEVEL_TWO_STEP_TENTHS: u8 = 5;
/// The seconds of the result (04-tul-2 144.9).
pub const RESULT_STAGE: ClockTime = ClockTime {
    minutes: 0,
    seconds: 3,
};
/// Team tul and traditional: up to 6, SP4 b.
pub const LEVEL_ONE_CAP_TENTHS: u8 = 60;
/// Team tul and traditional: up to 4, SP4 b.
pub const LEVEL_TWO_CAP_TENTHS: u8 = 40;

/// What one press of a handset button does in a scoring level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TulEffect {
    /// Tenths per press.
    Deduct(u8),
    /// The score is 0.
    Gross,
}

/// One judge's card for one performer. `presses` is `[scoring level][button]`, like the firmware's
/// `BC` counters; the two levels are stored apart (09 5.3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgeTulScore {
    pub presses: [[u8; 3]; 2],
    /// What a restored board had already taken off; no press can take it back.
    pub restored_deduction: u8,
}

impl JudgeTulScore {
    pub fn level_one_deduction(&self, mode: Mode) -> u8 {
        let cap = if mode == Mode::Tul {
            TUL_START_TENTHS
        } else {
            LEVEL_ONE_CAP_TENTHS
        };
        self.level_deduction(0, cap)
    }

    pub fn level_two_deduction(&self, mode: Mode) -> u8 {
        if mode == Mode::Tul {
            0
        } else {
            self.level_deduction(1, LEVEL_TWO_CAP_TENTHS)
        }
    }

    pub fn is_gross(&self) -> bool {
        self.presses
            .iter()
            .flatten()
            .zip(TUL_BUTTON_EFFECTS.iter().flatten())
            .any(|(presses, effect)| *presses > 0 && *effect == TulEffect::Gross)
    }

    /// A gross error zeroes the whole score in all three modes, level-two deductions or not (ответ
    /// заказчика, 09-judging-rules 5.3 left it open).
    pub fn value(&self, mode: Mode) -> u8 {
        if self.is_gross() {
            return 0;
        }
        TUL_START_TENTHS
            .saturating_sub(self.level_one_deduction(mode))
            .saturating_sub(self.level_two_deduction(mode))
            .saturating_sub(self.restored_deduction)
    }

    fn level_deduction(&self, level: usize, cap: u8) -> u8 {
        let total: u32 = self.presses[level]
            .iter()
            .zip(&TUL_BUTTON_EFFECTS[level])
            .map(|(presses, effect)| match effect {
                TulEffect::Deduct(tenths) => u32::from(*presses) * u32::from(*tenths),
                TulEffect::Gross => 0,
            })
            .sum();
        total.min(u32::from(cap)) as u8
    }
}

/// One performed tul: both performers on all five cards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulPerformance {
    pub number: u8,
    /// `[Red, Blue]`.
    pub scores: [[JudgeTulScore; JUDGE_COUNT]; 2],
    pub time_zeroed: [bool; 2],
    pub stopwatch: [u16; 2],
    /// The time zero of this performer was lifted by a typed score: `time_zeroed` is clear by then,
    /// and the remaining cards must still be typable after the decision.
    time_zero_lifted: [bool; 2],
}

impl TulPerformance {
    pub(crate) fn new(number: u8) -> TulPerformance {
        TulPerformance {
            number,
            scores: [[JudgeTulScore::default(); JUDGE_COUNT]; 2],
            time_zeroed: [false; 2],
            stopwatch: [0; 2],
            time_zero_lifted: [false; 2],
        }
    }

    /// An operator's typed score is the chair's decision, and lifts the time penalty of that
    /// performer. The cards not typed stay at the 0 they show, whatever their presses were.
    pub(crate) fn lift_time_zero(&mut self, side: Side) {
        if std::mem::take(&mut self.time_zeroed[side.index()]) {
            self.time_zero_lifted[side.index()] = true;
            self.scores[side.index()] = [JudgeTulScore {
                presses: [[0; 3]; 2],
                restored_deduction: TUL_START_TENTHS,
            }; JUDGE_COUNT];
        }
    }

    /// Time zeroed this performer here, whether or not a typed score has lifted it since.
    pub(crate) fn out_of_time(&self, side: Side) -> bool {
        self.time_zeroed[side.index()] || self.time_zero_lifted[side.index()]
    }

    pub fn value(&self, mode: Mode, side: Side, judge: JudgeId) -> u8 {
        if self.time_zeroed[side.index()] {
            return 0;
        }
        self.scores[side.index()][judge.index()].value(mode)
    }
}

/// The tul side of a bout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulRun {
    pub level: TulLevel,
    pub current: TulPerformance,
    /// Every finished performance of the bout, in order.
    pub memory: Vec<TulPerformance>,
    /// The first entry of `memory` that is in the current sum.
    pub counted_from: usize,
    /// `tuls_per_meeting`, then 1 after a tie.
    pub tuls_to_count: u8,
    pub traditional: Option<TraditionalStage>,
}

impl TulRun {
    pub(crate) fn new(mode: Mode, tuls_to_count: u8) -> TulRun {
        TulRun {
            level: TulLevel::One,
            current: TulPerformance::new(1),
            memory: Vec::new(),
            counted_from: 0,
            tuls_to_count,
            traditional: (mode == Mode::TraditionalSparring).then_some(TraditionalStage::RedReady),
        }
    }

    /// Per judge over `memory[counted_from..]` and `current`.
    pub fn sums(&self, mode: Mode, side: Side) -> [u16; JUDGE_COUNT] {
        let mut sums = [0; JUDGE_COUNT];
        let counted = self.memory[self.counted_from..]
            .iter()
            .chain(std::iter::once(&self.current));
        for performance in counted {
            for judge in JudgeId::ALL {
                sums[judge.index()] += u16::from(performance.value(mode, side, judge));
            }
        }
        sums
    }
}

/// Each of the five judges compares his two sums.
pub fn tul_votes(red: &[u16; JUDGE_COUNT], blue: &[u16; JUDGE_COUNT]) -> Votes {
    let mut v = Votes {
        red: 0,
        draw: 0,
        blue: 0,
    };
    for (r, b) in red.iter().zip(blue) {
        match r.cmp(b) {
            std::cmp::Ordering::Greater => v.red += 1,
            std::cmp::Ordering::Equal => v.draw += 1,
            std::cmp::Ordering::Less => v.blue += 1,
        }
    }
    v
}

/// Also used with judge scores read from a real device.
pub fn decide_tul(red: &[u16; JUDGE_COUNT], blue: &[u16; JUDGE_COUNT]) -> Option<Side> {
    decide(tul_votes(red, blue))
}

/// `Tul` and `TulCancel`; all five handsets score here.
pub(crate) fn on_judge(
    e: &mut Engine,
    judge: JudgeId,
    button: &JudgeButton,
) -> Result<(), IgnoreReason> {
    let (performer, pressed, cancel) = match *button {
        JudgeButton::Point { .. } | JudgeButton::Cancel { .. } => {
            return Err(IgnoreReason::NotInThisMode)
        }
        JudgeButton::Tul { performer, button } => (performer, button, false),
        JudgeButton::TulCancel { performer, button } => (performer, button, true),
    };
    match e.phase {
        Phase::Setup | Phase::Ready | Phase::Running => {}
        Phase::Paused { .. } => return Err(IgnoreReason::Paused),
        Phase::Finished => return Err(IgnoreReason::Finished),
        Phase::Break | Phase::Awaiting(_) => return Err(IgnoreReason::NotInThisPhase),
    }
    let mode = e.state.mode;
    let Some(run) = e.tul.as_mut() else {
        return Err(IgnoreReason::NotInThisMode);
    };
    let level = scoring_level(mode, run.level);
    // 04-tul-2 162.2: this button only moves its press counter.
    let counts_only = TUL_BUTTON_EFFECTS[level][button_index(pressed)] == TulEffect::Deduct(0);
    let score = &mut run.current.scores[performer.index()][judge.index()];
    if cancel {
        let presses = &mut score.presses[level][button_index(pressed)];
        if *presses == 0 {
            return Err(IgnoreReason::NothingToCancel);
        }
        *presses -= 1;
    } else {
        let mut after = *score;
        let presses = &mut after.presses[level][button_index(pressed)];
        *presses = presses.saturating_add(1);
        if !counts_only && after.value(mode) == score.value(mode) {
            return Err(IgnoreReason::AtCap);
        }
        *score = after;
    }
    if !counts_only {
        show_current(e);
    }
    Ok(())
}

/// The console buttons with a tul meaning; `None` leaves the button to the common handling.
pub(crate) fn on_timekeeper(
    e: &mut Engine,
    button: TkButton,
    out: &mut Vec<Output>,
) -> Option<Result<(), IgnoreReason>> {
    match button {
        TkButton::F4 => Some(next_level(e)),
        TkButton::Start if e.state.mode == Mode::TraditionalSparring => {
            if e.phase == Phase::Awaiting(Awaiting::AnotherTul) {
                prepare_another_tul(e);
                return Some(Ok(()));
            }
            traditional::on_start(e, out)
        }
        TkButton::Start => on_start(e, out),
        TkButton::Stop => Some(on_stop(e, out)),
        _ => None,
    }
}

/// `Start` of tul and team tul. A resume and a finished bout are left to the common handling.
fn on_start(e: &mut Engine, out: &mut Vec<Output>) -> Option<Result<(), IgnoreReason>> {
    match e.phase {
        Phase::Setup | Phase::Ready => begin_stage(e),
        Phase::Break => {
            timer::end_break(e);
            begin_stage(e);
        }
        Phase::Awaiting(Awaiting::AnotherTul) => {
            prepare_another_tul(e);
            begin_stage(e);
        }
        Phase::Running if is_last_stage(e) => clear_stage(e),
        Phase::Running => {
            next_performance(e);
            e.state.timer = stage_time(e);
        }
        _ => return None,
    }
    out.push(Output::Sound(SoundCue::TulD));
    Some(Ok(()))
}

/// `Stop` of all three modes (04-tul-2 144.9, 146.1; 05-trad 198.1, 250.5). No stage on the board and
/// nothing to end: refused.
fn on_stop(e: &mut Engine, out: &mut Vec<Output>) -> Result<(), IgnoreReason> {
    match e.phase {
        Phase::Finished => e.new_bout(),
        Phase::Awaiting(Awaiting::AnotherTul) => prepare_another_tul(e),
        Phase::Ready if e.state.mode == Mode::TraditionalSparring => traditional::clear(e),
        Phase::Running
        | Phase::Paused {
            resume_to: Resume::Round,
            ..
        } => {
            e.clear_extra_timer();
            if e.state.mode == Mode::TraditionalSparring {
                return traditional::stop_by_press(e, out);
            }
            conclude_on_sums(e);
        }
        _ => return Err(IgnoreReason::NotInThisPhase),
    }
    out.push(Output::Sound(SoundCue::TulC));
    Ok(())
}

/// The stage this performance shows: its place in the meeting, and a tie-break is a first stage.
fn stage_time(e: &Engine) -> ClockTime {
    let number = e.state.round;
    let seconds = if (1..=e.setup.tuls_per_meeting).contains(&number) {
        number
    } else {
        1
    };
    ClockTime {
        minutes: 0,
        seconds,
    }
}

/// Stage 2 comes from the seconds, so that a restored frame needs no memory to know it.
fn is_last_stage(e: &Engine) -> bool {
    e.state.timer.seconds >= 2
        || e.tul
            .as_ref()
            .is_none_or(|run| run.current.number >= run.tuls_to_count)
}

/// `Start` at 0:00 (04-tul-2 138.9): the board keeps what stands on it, the clock is only the stage.
/// A restored board with every cell at 00 is the device's cleared frame, and starts from 10.0
/// (04-tul-2 146.3 to 147.3). So does a board really at 00 on all ten cards in `Ready`: the frame
/// cannot tell the two apart.
fn begin_stage(e: &mut Engine) {
    if e.state.red.points == [0; JUDGE_COUNT] && e.state.blue.points == [0; JUDGE_COUNT] {
        clear_stage(e);
    }
    if let Some(run) = e.tul.as_mut() {
        run.level = TulLevel::One;
    }
    e.state.timer = stage_time(e);
    run_clock(e);
    votes_follow_the_board(e);
}

/// The clock of a tul-like mode starts; what it shows is up to the mode.
pub(crate) fn run_clock(e: &mut Engine) {
    e.state.flags.main_timer_running = true;
    e.sub_second = 0;
    e.round_toggle_ticks = 0;
    e.phase = Phase::Running;
}

/// `Start` at the last stage (04-tul-2 143.0, 144.0): this tul again from 10.0, the stage stays.
fn clear_stage(e: &mut Engine) {
    if let Some(run) = e.tul.as_mut() {
        run.current = TulPerformance::new(run.current.number);
        run.level = TulLevel::One;
    }
    show_current(e);
}

/// 04-tul-1 102.9: the votes follow the board. In the wait for another tul they are the result's, and
/// a typed cell of a side not out of time does not reopen it; one of a side out of time decides again
/// (`traditional::redecides_on_typed_score`).
pub(crate) fn votes_follow_the_board(e: &mut Engine) {
    if e.phase != Phase::Awaiting(Awaiting::AnotherTul) {
        e.state.votes = tul_votes(
            &e.state.red.points.map(u16::from),
            &e.state.blue.points.map(u16::from),
        );
    }
}

/// `restore`: the board becomes the current performance's deductions, presses zero, unless it is
/// the board this run concluded on. The memory lives only as long as this engine, a snapshot does
/// not hold it, and keeps only the performances before the snapshot's.
pub(crate) fn rebuild_from_state(e: &mut Engine, was_running: bool) {
    if !e.state.mode.is_tul_like() {
        e.tul = None;
        return;
    }
    let mode = e.state.mode;
    // Traditional sparring ignores `tuls_per_meeting`: every performance after the first is a tie-break.
    let tuls = if mode == Mode::TraditionalSparring {
        1
    } else {
        e.setup.tuls_per_meeting
    };
    let run = e.tul.get_or_insert_with(|| TulRun::new(mode, tuls));
    if mode != Mode::TraditionalSparring {
        run.traditional = None;
    } else if run.traditional.is_none() {
        run.traditional = Some(TraditionalStage::RedReady);
    }
    if is_concluded(&e.state, was_running) && shows_concluded_board(run, &e.state) {
        return;
    }
    let round = e.state.round;
    run.memory.retain(|performance| performance.number < round);
    // Only a tie takes the performance number past the meeting's tuls (ruling T7e).
    if round <= tuls {
        run.counted_from = 0;
        run.tuls_to_count = tuls;
    } else {
        run.counted_from = run.memory.len();
        run.tuls_to_count = 1;
    }
    run.current = TulPerformance::new(round);
    for side in Side::BOTH {
        for judge in JudgeId::ALL {
            let shown = e.state.side(side).points[judge.index()];
            run.current.scores[side.index()][judge.index()].restored_deduction =
                TUL_START_TENTHS.saturating_sub(shown);
        }
    }
    if mode == Mode::TraditionalSparring {
        // The stage is not in a snapshot: the board waits for Red's run, the clock keeps what it shows.
        if let Some(run) = e.tul.as_mut() {
            run.traditional = Some(TraditionalStage::RedReady);
        }
        e.phase = Phase::Ready;
    }
}

/// A snapshot of a concluded bout comes back concluded, silently (T7d, with live votes since the
/// capture of 2026-11-06). Five judges always sum to 5, so four votes are a disqualification (T9c),
/// whatever the stage.
pub(crate) fn conclude_restored(e: &mut Engine, was_running: bool) {
    let disqualified = disqualification_winner(e.state.votes);
    if disqualified.is_none() && !is_concluded(&e.state, was_running) {
        return;
    }
    e.state.flags.in_break = false;
    if let Some(run) = e.tul.as_mut().filter(|run| run.traditional.is_some()) {
        run.traditional = Some(TraditionalStage::Done);
    }
    match disqualified {
        Some(winner) => disqualify(e, winner.other(), WinBy::Disqualification),
        // A traditional board at zero on both sides is the tie by time itself, whatever its votes say,
        // so typed cards go on deciding as they do on the engine that saw the runs.
        None if e.state.mode == Mode::TraditionalSparring => {
            if let Some(run) = e.tul.as_mut() {
                run.current.time_zeroed = [true; 2];
            }
            conclude(e, tul_votes(&[0; JUDGE_COUNT], &[0; JUDGE_COUNT]));
        }
        None => conclude(e, e.state.votes),
    }
}

/// Tul and team tul: the result's stage. Traditional: a board at zero on both sides, not running, is
/// the tie (05-trad 338.5). Any other stopped traditional frame cannot say whether Blue has stopped,
/// so it is not concluded and goes back to Red's run; a decided traditional bout therefore needs the
/// journal's `WinnerConfirmed`.
fn is_concluded(state: &BoutState, was_running: bool) -> bool {
    if state.mode == Mode::TraditionalSparring {
        !was_running
            && state.red.points == [0; JUDGE_COUNT]
            && state.blue.points == [0; JUDGE_COUNT]
    } else {
        state.timer == RESULT_STAGE
    }
}

/// Whether the snapshot is the very board this run concluded on: its performances then still add
/// up to the cells, which could not be rebuilt from sums.
fn shows_concluded_board(run: &TulRun, state: &BoutState) -> bool {
    let (red, blue) = (
        run.sums(state.mode, Side::Red),
        run.sums(state.mode, Side::Blue),
    );
    run.current.number == state.round
        && result_cells(state.mode, &red) == state.red.points
        && result_cells(state.mode, &blue) == state.blue.points
        && tul_votes(&red, &blue) == state.votes
}

/// The sums as the result shows them. Tul and team tul leave the fifth cell at 00 (04-tul-2 144.9),
/// traditional sparring does not (05-trad 7.1).
fn result_cells(mode: Mode, sums: &[u16; JUDGE_COUNT]) -> [u8; JUDGE_COUNT] {
    let mut cells = sums.map(board_cell);
    if mode != Mode::TraditionalSparring {
        cells[JUDGE_COUNT - 1] = 0;
    }
    cells
}

/// The decision on `votes`, shared with `restore`. Silent: the capture has no cue of its own for it.
fn conclude(e: &mut Engine, votes: Votes) {
    e.state.flags.main_timer_running = false;
    match decide(votes) {
        Some(winner) => {
            e.phase = Phase::Finished;
            e.outcome = Some(Outcome {
                winner,
                by: WinBy::Votes,
            });
        }
        None => {
            e.phase = Phase::Awaiting(Awaiting::AnotherTul);
            // A typed score can take a decided traditional bout back to a tie.
            e.outcome = None;
        }
    }
}

/// Individual tul scores on level one whatever the indicator shows, see
/// `INDIVIDUAL_TUL_LEVELS_CHANGE_SCORING`.
fn scoring_level(mode: Mode, level: TulLevel) -> usize {
    if mode == Mode::Tul && !INDIVIDUAL_TUL_LEVELS_CHANGE_SCORING {
        return 0;
    }
    match level {
        TulLevel::One => 0,
        TulLevel::Two | TulLevel::Three => 1,
    }
}

fn button_index(button: TulButton) -> usize {
    match button {
        TulButton::B1 => 0,
        TulButton::B2 => 1,
        TulButton::B3 => 2,
    }
}

fn next_level(e: &mut Engine) -> Result<(), IgnoreReason> {
    if !matches!(e.phase, Phase::Setup | Phase::Ready | Phase::Running) {
        return Err(IgnoreReason::NotInThisPhase);
    }
    let levels = e.state.mode.tul_levels();
    if let Some(run) = e.tul.as_mut() {
        run.level = next_after(levels, run.level);
    }
    Ok(())
}

/// The votes of the five judges on the sums of the counted performances, taken from memory.
pub(crate) fn conclude_on_sums(e: &mut Engine) {
    let mode = e.state.mode;
    let Some(run) = e.tul.as_ref() else {
        return;
    };
    let (red, blue) = (run.sums(mode, Side::Red), run.sums(mode, Side::Blue));
    e.state.red.points = result_cells(mode, &red);
    e.state.blue.points = result_cells(mode, &blue);
    if mode != Mode::TraditionalSparring {
        e.state.timer = RESULT_STAGE;
    }
    let current = tul_votes(&red, &blue);
    e.state.votes = current;
    conclude(e, current);
}

/// After a tie, by `Start` or `Stop`: the next attempt waits at 0:00, the board at 10.0, and counts
/// alone: its votes are not added to the earlier sums (ответ заказчика). Which tul is performed is
/// drawn outside the engine (09 3.2).
fn prepare_another_tul(e: &mut Engine) {
    next_performance(e);
    if let Some(run) = e.tul.as_mut() {
        run.tuls_to_count = 1;
        run.counted_from = run.memory.len();
    }
    e.state.votes = Votes {
        red: 0,
        draw: 0,
        blue: 0,
    };
    if e.state.mode == Mode::TraditionalSparring {
        traditional::to_red_ready(e);
    } else {
        e.state.timer = ClockTime::ZERO;
        e.state.flags.main_timer_running = false;
        e.phase = Phase::Ready;
    }
}

/// The current performance goes to the memory; a new one starts on level one, board 10.0.
fn next_performance(e: &mut Engine) {
    if let Some(run) = e.tul.as_mut() {
        let number = run.current.number.saturating_add(1);
        let finished = std::mem::replace(&mut run.current, TulPerformance::new(number));
        run.memory.push(finished);
        run.level = TulLevel::One;
        e.state.round = number;
    }
    show_current(e);
}

/// The board cell holds at most 200 while a meeting counts at most two tuls.
fn board_cell(sum: u16) -> u8 {
    u8::try_from(sum).unwrap_or(u8::MAX)
}

/// The board shows the current performance, and the votes follow.
pub(crate) fn show_current(e: &mut Engine) {
    let mode = e.state.mode;
    let Some(run) = e.tul.as_ref() else {
        return;
    };
    for side in Side::BOTH {
        for judge in JudgeId::ALL {
            e.state.side_mut(side).points[judge.index()] = run.current.value(mode, side, judge);
        }
    }
    votes_follow_the_board(e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::*;
    use crate::input::*;
    use crate::setup::*;
    use crate::test_support::{reason, tk};
    use crate::types::*;

    fn started(mode: Mode, tuls: u8) -> Engine {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(mode)
            .with_tuls(tuls);
        let mut e = Engine::new(setup).unwrap();
        tk(&mut e, TkButton::Start);
        e
    }

    fn td(e: &mut Engine, j: u8, performer: Side, button: TulButton) -> Vec<Output> {
        e.apply(Input::Judge {
            judge: JudgeId::new(j).unwrap(),
            button: JudgeButton::Tul { performer, button },
        })
    }

    fn tc(e: &mut Engine, j: u8, performer: Side, button: TulButton) -> Vec<Output> {
        e.apply(Input::Judge {
            judge: JudgeId::new(j).unwrap(),
            button: JudgeButton::TulCancel { performer, button },
        })
    }

    fn votes(red: u8, draw: u8, blue: u8) -> Votes {
        Votes { red, draw, blue }
    }

    fn level_code(e: &Engine) -> &'static str {
        let mode = e.state().mode;
        mode.level_indicator(e.tul().unwrap().level).unwrap()
    }

    const TUL_LIKE: [Mode; 3] = [Mode::Tul, Mode::TeamTul, Mode::TraditionalSparring];

    // ---- start of a bout ----

    #[test]
    fn every_mode_starts_at_ten() {
        for m in TUL_LIKE {
            let e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(m)).unwrap();
            assert_eq!(e.state().red.points, [100; 5]);
            assert_eq!(e.state().blue.points, [100; 5]);
            assert_eq!(e.state().timer, ClockTime::ZERO);
            assert_eq!(e.state().round, 1);
            let run = e.tul().unwrap();
            assert_eq!(run.level, TulLevel::One);
            assert_eq!(run.current.number, 1);
            assert_eq!(run.memory, vec![]);
            assert_eq!(run.counted_from, 0);
            let stage = (m == Mode::TraditionalSparring).then_some(TraditionalStage::RedReady);
            assert_eq!(run.traditional, stage);
        }
    }

    #[test]
    fn sparring_modes_have_no_tul_run() {
        let e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        assert!(e.tul().is_none());
        let e =
            Engine::new(BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring))
                .unwrap();
        assert!(e.tul().is_none());
    }

    #[test]
    fn f2_builds_and_drops_the_run_with_the_mode() {
        let mut e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        tk(&mut e, TkButton::F2);
        assert_eq!(e.state().mode, Mode::Tul);
        assert_eq!(e.state().red.points, [100; 5]);
        assert!(e.tul().is_some());
        tk(&mut e, TkButton::F2);
        tk(&mut e, TkButton::F2);
        tk(&mut e, TkButton::F2);
        assert_eq!(e.state().mode, Mode::TeamSparring);
        assert_eq!(e.state().red.points, [0; 5]);
        assert!(e.tul().is_none());
    }

    #[test]
    fn engine_with_a_tul_run_serde_round_trip() {
        let mut e = started(Mode::Tul, 2);
        td(&mut e, 1, Side::Red, TulButton::B1);
        tk(&mut e, TkButton::Start);
        let text = serde_json::to_string(&e).unwrap();
        assert_eq!(serde_json::from_str::<Engine>(&text).unwrap(), e);
    }

    // ---- deductions ----

    #[test]
    fn error_takes_point_two_and_gross_gives_zero() {
        let mut e = started(Mode::Tul, 1);
        td(&mut e, 1, Side::Red, TulButton::B1);
        td(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 96);
        tc(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 98);
        td(&mut e, 1, Side::Red, TulButton::B3);
        assert_eq!(e.state().red.points[0], 0);
        tc(&mut e, 1, Side::Red, TulButton::B3);
        assert_eq!(e.state().red.points[0], 98);
        assert!(matches!(
            tc(&mut e, 2, Side::Red, TulButton::B1)[0],
            Output::Ignored {
                reason: IgnoreReason::NothingToCancel,
                ..
            }
        ));
    }

    #[test]
    fn second_button_changes_no_score_on_level_one() {
        let mut e = started(Mode::Tul, 1);
        td(&mut e, 2, Side::Blue, TulButton::B2);
        assert_eq!(e.state().blue.points, [100; 5]);
        assert_eq!(e.tul().unwrap().current.scores[1][1].presses[0], [0, 1, 0]);
    }

    #[test]
    fn cancel_takes_back_the_same_button_only() {
        let mut e = started(Mode::Tul, 1);
        td(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(
            reason(&tc(&mut e, 1, Side::Red, TulButton::B2)),
            IgnoreReason::NothingToCancel
        );
        assert_eq!(
            reason(&tc(&mut e, 1, Side::Blue, TulButton::B1)),
            IgnoreReason::NothingToCancel
        );
        assert_eq!(e.state().red.points[0], 98);
    }

    #[test]
    fn fifth_judge_scores_in_tul() {
        let mut e = started(Mode::Tul, 1);
        td(&mut e, 5, Side::Blue, TulButton::B1);
        assert_eq!(e.state().blue.points[4], 98);
    }

    #[test]
    fn individual_floors_at_zero_with_at_cap() {
        let mut e = started(Mode::Tul, 1);
        for press in 1..=50u8 {
            td(&mut e, 1, Side::Red, TulButton::B1);
            assert_eq!(e.state().red.points[0], 100 - press * 2);
        }
        assert_eq!(
            reason(&td(&mut e, 1, Side::Red, TulButton::B1)),
            IgnoreReason::AtCap
        );
        assert_eq!(e.state().red.points[0], 0);
        tc(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 2);
    }

    #[test]
    fn a_step_over_the_cap_floors_and_does_not_wrap() {
        let mut e = started(Mode::TeamTul, 1);
        for _ in 0..30 {
            td(&mut e, 1, Side::Red, TulButton::B1);
        }
        tk(&mut e, TkButton::F4);
        for _ in 0..7 {
            td(&mut e, 1, Side::Red, TulButton::B1);
        }
        assert_eq!(e.state().red.points[0], 5);
        td(&mut e, 1, Side::Red, TulButton::B2);
        assert_eq!(e.state().red.points[0], 0);
        tc(&mut e, 1, Side::Red, TulButton::B2);
        assert_eq!(e.state().red.points[0], 5);
    }

    #[test]
    fn nothing_counts_after_a_gross_error() {
        let mut e = started(Mode::Tul, 1);
        td(&mut e, 1, Side::Red, TulButton::B3);
        for button in [TulButton::B1, TulButton::B3] {
            assert_eq!(
                reason(&td(&mut e, 1, Side::Red, button)),
                IgnoreReason::AtCap
            );
        }
        tc(&mut e, 1, Side::Red, TulButton::B3);
        assert_eq!(e.state().red.points[0], 100);
    }

    #[test]
    fn point_buttons_do_not_exist_in_tul() {
        for mode in TUL_LIKE {
            let mut e = started(mode, 1);
            for button in [
                JudgeButton::Point {
                    side: Side::Red,
                    value: 1,
                },
                JudgeButton::Cancel {
                    side: Side::Red,
                    value: 1,
                },
            ] {
                let out = e.apply(Input::Judge {
                    judge: JudgeId::new(1).unwrap(),
                    button,
                });
                assert_eq!(reason(&out), IgnoreReason::NotInThisMode);
            }
            assert_eq!(e.state().red.points, [100; 5]);
        }
    }

    #[test]
    fn presses_count_in_setup_and_ready_but_not_in_a_pause() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul);
        let mut e = Engine::new(setup).unwrap();
        assert_eq!(e.phase(), Phase::Setup);
        td(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 98);
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.phase(), Phase::Ready);
        td(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 96);
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Pause);
        assert_eq!(
            reason(&td(&mut e, 1, Side::Red, TulButton::B1)),
            IgnoreReason::Paused
        );
        assert_eq!(
            reason(&tc(&mut e, 1, Side::Red, TulButton::B1)),
            IgnoreReason::Paused
        );
        assert_eq!(e.state().red.points[0], 96);
    }

    #[test]
    fn presses_are_refused_while_awaiting_and_when_finished() {
        let mut e = started(Mode::Tul, 1);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        assert_eq!(
            reason(&td(&mut e, 1, Side::Red, TulButton::B1)),
            IgnoreReason::NotInThisPhase
        );
        assert_eq!(
            reason(&tc(&mut e, 1, Side::Red, TulButton::B1)),
            IgnoreReason::NotInThisPhase
        );

        let mut e = started(Mode::Tul, 1);
        for j in 1..=2 {
            td(&mut e, j, Side::Blue, TulButton::B1);
        }
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(
            reason(&td(&mut e, 1, Side::Red, TulButton::B1)),
            IgnoreReason::Finished
        );
        assert_eq!(
            reason(&tc(&mut e, 1, Side::Blue, TulButton::B1)),
            IgnoreReason::Finished
        );
    }

    // ---- levels ----

    #[test]
    fn f4_cycles_level_indicators() {
        for (mode, codes) in [
            (Mode::Tul, vec!["717", "727", "737", "717"]),
            (Mode::TeamTul, vec!["818", "828", "818"]),
            (Mode::TraditionalSparring, vec!["919", "929", "919"]),
        ] {
            let mut e = started(mode, 1);
            assert_eq!(level_code(&e), codes[0]);
            for code in &codes[1..] {
                assert_eq!(tk(&mut e, TkButton::F4), vec![]);
                assert_eq!(level_code(&e), *code);
            }
        }
    }

    #[test]
    fn f4_works_in_setup_and_ready_but_not_elsewhere() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamTul);
        let mut e = Engine::new(setup).unwrap();
        td(&mut e, 1, Side::Red, TulButton::B1);
        tk(&mut e, TkButton::F4);
        assert_eq!(e.tul().unwrap().level, TulLevel::Two);
        assert_eq!(e.state().red.points[0], 98); // only the level moved, no new bout

        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.phase(), Phase::Ready);
        tk(&mut e, TkButton::F4);
        assert_eq!(e.tul().unwrap().level, TulLevel::Two);

        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Pause);
        assert_eq!(
            reason(&tk(&mut e, TkButton::F4)),
            IgnoreReason::NotInThisPhase
        );

        let mut e = started(Mode::TeamTul, 1);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        assert_eq!(
            reason(&tk(&mut e, TkButton::F4)),
            IgnoreReason::NotInThisPhase
        );
    }

    #[test]
    fn other_f_keys_stay_in_setup_only() {
        let mut e = started(Mode::Tul, 1);
        for b in [TkButton::F1, TkButton::F2, TkButton::F3] {
            assert_eq!(reason(&tk(&mut e, b)), IgnoreReason::NotInThisPhase);
        }
    }

    #[test]
    fn start_begins_on_level_one() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamTul);
        let mut e = Engine::new(setup).unwrap();
        tk(&mut e, TkButton::F4);
        assert_eq!(e.tul().unwrap().level, TulLevel::Two);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.tul().unwrap().level, TulLevel::One);
    }

    #[test]
    fn individual_higher_levels_do_not_change_scoring() {
        let mut e = started(Mode::Tul, 1);
        tk(&mut e, TkButton::F4);
        td(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 98);
    }

    #[test]
    fn team_levels_are_capped_and_stored_apart() {
        let mut e = started(Mode::TeamTul, 1);
        for _ in 0..30 {
            td(&mut e, 1, Side::Red, TulButton::B1);
        }
        assert_eq!(e.state().red.points[0], 40);
        assert!(matches!(
            td(&mut e, 1, Side::Red, TulButton::B1)[0],
            Output::Ignored {
                reason: IgnoreReason::AtCap,
                ..
            }
        ));
        tk(&mut e, TkButton::F4);
        td(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 35); // 0.5 step
        for _ in 0..7 {
            td(&mut e, 1, Side::Red, TulButton::B1);
        }
        assert_eq!(e.state().red.points[0], 0);
        assert!(matches!(
            td(&mut e, 1, Side::Red, TulButton::B1)[0],
            Output::Ignored {
                reason: IgnoreReason::AtCap,
                ..
            }
        ));
        let s = &e.tul().unwrap().current.scores[0][0];
        assert_eq!(s.level_one_deduction(Mode::TeamTul), 60);
        assert_eq!(s.level_two_deduction(Mode::TeamTul), 40);
    }

    #[test]
    fn level_two_buttons_are_step_double_step_and_whole_level() {
        let mut e = started(Mode::TeamTul, 1);
        tk(&mut e, TkButton::F4);
        td(&mut e, 1, Side::Red, TulButton::B2);
        assert_eq!(e.state().red.points[0], 90);
        td(&mut e, 2, Side::Red, TulButton::B3);
        assert_eq!(e.state().red.points[1], 60);
        assert_eq!(
            reason(&td(&mut e, 2, Side::Red, TulButton::B1)),
            IgnoreReason::AtCap
        );
        let s = &e.tul().unwrap().current.scores[0][1];
        assert_eq!(s.level_two_deduction(Mode::TeamTul), LEVEL_TWO_CAP_TENTHS);
        assert!(!s.is_gross());
    }

    #[test]
    fn cancel_works_on_the_current_scoring_level_only() {
        let mut e = started(Mode::TeamTul, 1);
        td(&mut e, 1, Side::Red, TulButton::B1); // level one
        tk(&mut e, TkButton::F4);
        assert_eq!(
            reason(&tc(&mut e, 1, Side::Red, TulButton::B1)),
            IgnoreReason::NothingToCancel
        );
        td(&mut e, 1, Side::Red, TulButton::B1); // level two
        assert_eq!(e.state().red.points[0], 93);
        tc(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 98);
    }

    #[test]
    fn a_gross_error_counts_past_the_level_one_cap_in_team_tul() {
        // At the cap the button still changes the score, so it is not refused.
        let mut e = started(Mode::TeamTul, 1);
        for _ in 0..30 {
            td(&mut e, 1, Side::Red, TulButton::B1);
        }
        assert_eq!(e.state().red.points[0], 40);
        td(&mut e, 1, Side::Red, TulButton::B3);
        assert_eq!(e.state().red.points[0], 0);
    }

    #[test]
    fn team_judges_score_both_sides_at_any_time() {
        let mut e = started(Mode::TeamTul, 1);
        td(&mut e, 1, Side::Red, TulButton::B1);
        td(&mut e, 1, Side::Blue, TulButton::B1);
        td(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 96);
        assert_eq!(e.state().blue.points[0], 98);
    }

    #[test]
    fn scoring_values_by_mode() {
        let mut s = JudgeTulScore {
            presses: [[35, 0, 0], [20, 0, 0]],
            restored_deduction: 0,
        };
        assert_eq!(s.level_one_deduction(Mode::Tul), 70);
        assert_eq!(s.level_two_deduction(Mode::Tul), 0);
        assert_eq!(s.value(Mode::Tul), 30);
        assert_eq!(s.level_one_deduction(Mode::TeamTul), 60);
        assert_eq!(s.level_two_deduction(Mode::TeamTul), 40);
        assert_eq!(s.value(Mode::TeamTul), 0);
        assert_eq!(s.value(Mode::TraditionalSparring), 0);
        s.restored_deduction = 40;
        assert_eq!(s.value(Mode::Tul), 0);
        s.presses = [[0, 0, 1], [0, 0, 0]];
        s.restored_deduction = 0;
        assert!(s.is_gross());
        assert_eq!(s.value(Mode::Tul), 0);
    }

    #[test]
    fn performance_value_is_zero_when_time_is_zeroed() {
        let mut e = started(Mode::Tul, 1);
        td(&mut e, 1, Side::Red, TulButton::B1);
        let mut p = e.tul().unwrap().current.clone();
        let j = JudgeId::new(1).unwrap();
        assert_eq!(p.value(Mode::Tul, Side::Red, j), 98);
        assert_eq!(p.value(Mode::Tul, Side::Blue, j), 100);
        p.time_zeroed[Side::Red.index()] = true;
        assert_eq!(p.value(Mode::Tul, Side::Red, j), 0);
        assert_eq!(p.value(Mode::Tul, Side::Blue, j), 100);
    }

    // ---- more tuls, memory, sums ----

    #[test]
    fn second_tul_resets_board_and_keeps_memory() {
        let mut e = started(Mode::Tul, 2);
        td(&mut e, 1, Side::Red, TulButton::B1);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.phase(), Phase::Running);
        let run = e.tul().unwrap();
        assert_eq!(run.memory.len(), 1);
        assert_eq!(
            run.memory[0].value(Mode::Tul, Side::Red, JudgeId::new(1).unwrap()),
            98
        );
        assert_eq!(run.current.number, 2);
    }

    #[test]
    fn next_tul_goes_back_to_level_one() {
        let mut e = started(Mode::TeamTul, 2);
        tk(&mut e, TkButton::F4);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.tul().unwrap().level, TulLevel::One);
        assert_eq!(e.phase(), Phase::Running);
    }

    #[test]
    fn total_is_shown_after_the_second_tul() {
        let mut e = started(Mode::Tul, 2);
        td(&mut e, 1, Side::Red, TulButton::B1);
        tk(&mut e, TkButton::Start);
        for j in 1..=2 {
            td(&mut e, j, Side::Blue, TulButton::B1);
        }
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.state().red.points[0], 198);
        assert_eq!(e.state().blue.points[0], 198);
        assert_eq!(e.state().blue.points[3], 200);
        assert_eq!(e.state().blue.points[4], 0);
    }

    #[test]
    fn sums_run_over_the_counted_performances() {
        let mut e = started(Mode::Tul, 2);
        td(&mut e, 1, Side::Red, TulButton::B1);
        tk(&mut e, TkButton::Start);
        td(&mut e, 1, Side::Red, TulButton::B1);
        td(&mut e, 1, Side::Red, TulButton::B1);
        let sums = e.tul().unwrap().sums(Mode::Tul, Side::Red);
        assert_eq!(sums, [194, 200, 200, 200, 200]);
        assert_eq!(
            e.tul().unwrap().sums(Mode::Tul, Side::Blue),
            [200, 200, 200, 200, 200]
        );
    }

    #[test]
    fn winner_finishes_with_the_stage_cue_and_a_stopped_clock() {
        let mut e = started(Mode::Tul, 1);
        for j in 1..=2 {
            td(&mut e, j, Side::Blue, TulButton::B1);
        }
        let out = tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Red,
                by: WinBy::Votes
            })
        );
        assert!(out.contains(&Output::Sound(SoundCue::TulC)));
        assert!(!out.contains(&Output::Sound(SoundCue::Stop)));
        assert!(!e.state().flags.main_timer_running);
    }

    #[test]
    fn winner_by_votes_even_when_the_grand_total_is_lower() {
        let mut e = started(Mode::Tul, 1);
        for j in 1..=3 {
            td(&mut e, j, Side::Blue, TulButton::B1); // Blue 9.8 at judges 1-3
        }
        for j in 4..=5 {
            for _ in 0..25 {
                td(&mut e, j, Side::Red, TulButton::B1); // Red 5.0 at judges 4-5
            }
        }
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.state().votes, votes(3, 0, 2));
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Red,
                by: WinBy::Votes
            })
        );
        let t = |s: &SideState| s.points.iter().map(|p| *p as u16).sum::<u16>();
        // The fifth cell is empty on the result, so the other judges show the lower total.
        assert!(t(&e.state().red) < t(&e.state().blue));
    }

    #[test]
    fn votes_are_on_each_judges_sum() {
        // The same mechanism as PR p. 70: the vote can change once the second tul is added.
        assert_eq!(
            tul_votes(&[98, 98, 96, 100, 100], &[96, 96, 96, 100, 100]),
            votes(2, 3, 0)
        );
        assert_eq!(
            tul_votes(&[198, 198, 196, 196, 196], &[196, 196, 198, 198, 196]),
            votes(2, 1, 2)
        );
        assert_eq!(
            decide_tul(&[198, 198, 196, 196, 196], &[196, 196, 198, 198, 196]),
            None
        );
        assert_eq!(
            decide_tul(&[198, 198, 198, 196, 196], &[196, 196, 196, 198, 198]),
            Some(Side::Red)
        );
    }

    #[test]
    fn tie_means_another_tul() {
        let mut e = started(Mode::Tul, 1);
        td(&mut e, 1, Side::Red, TulButton::B1); // 0-4-1: one vote is not enough
        let out = tk(&mut e, TkButton::Stop);
        assert!(out.contains(&Output::Sound(SoundCue::TulC)));
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        assert_eq!(e.outcome(), None);
        assert!(!e.state().flags.main_timer_running);
        assert_eq!(e.state().votes, votes(0, 4, 1));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().votes, votes(0, 5, 0));
        assert_eq!(e.phase(), Phase::Running);
        assert!(e.state().flags.main_timer_running);
        assert_eq!(e.tul().unwrap().memory.len(), 1);
    }

    #[test]
    fn tiebreak_votes_on_the_new_tul_only() {
        let mut e = started(Mode::Tul, 2);
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().round, 3);
        let run = e.tul().unwrap();
        assert_eq!(run.memory.len(), 2);
        assert_eq!(run.tuls_to_count, 1);
        assert_eq!(run.counted_from, 2);
        for j in 1..=2 {
            td(&mut e, j, Side::Blue, TulButton::B1);
        }
        tk(&mut e, TkButton::Stop);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Red,
                by: WinBy::Votes
            })
        );
        assert_eq!(e.state().votes, votes(2, 3, 0));
        assert_eq!(e.state().red.points, [100, 100, 100, 100, 0]);
        assert_eq!(e.state().blue.points, [98, 98, 100, 100, 0]);
    }

    #[test]
    fn a_second_tie_asks_for_yet_another_tul() {
        let mut e = started(Mode::TeamTul, 1);
        for _ in 0..3 {
            tk(&mut e, TkButton::Stop);
            assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
            tk(&mut e, TkButton::Start);
            assert_eq!(e.phase(), Phase::Running);
        }
        assert_eq!(e.state().round, 4);
        assert_eq!(e.tul().unwrap().memory.len(), 3);
    }

    // ---- clearing ----

    #[test]
    fn start_at_the_last_stage_clears_current_tul_and_keeps_memory() {
        let mut e = started(Mode::Tul, 2);
        td(&mut e, 1, Side::Red, TulButton::B1);
        tk(&mut e, TkButton::Start);
        td(&mut e, 2, Side::Blue, TulButton::B1);
        td(&mut e, 3, Side::Red, TulButton::B3);
        let out = tk(&mut e, TkButton::Start);
        assert!(!out.iter().any(|o| matches!(o, Output::Ignored { .. })));
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().blue.points, [100; 5]);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.phase(), Phase::Running);
        let run = e.tul().unwrap();
        assert_eq!(run.current.number, 2);
        assert_eq!(run.memory.len(), 1);
        assert_eq!(
            run.memory[0].value(Mode::Tul, Side::Red, JudgeId::new(1).unwrap()),
            98
        );
        assert_eq!(
            reason(&tc(&mut e, 2, Side::Blue, TulButton::B1)),
            IgnoreReason::NothingToCancel
        );
    }

    #[test]
    fn stop_after_finish_is_a_new_bout() {
        let mut e = started(Mode::Tul, 2);
        tk(&mut e, TkButton::Start);
        for j in 1..=2 {
            td(&mut e, j, Side::Blue, TulButton::B1);
        }
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Finished);
        let out = tk(&mut e, TkButton::Stop);
        assert!(out.contains(&Output::Sound(SoundCue::TulC)));
        assert_eq!(e.phase(), Phase::Setup);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().red.points, [100; 5]);
        assert_eq!(e.state().blue.points, [100; 5]);
        assert_eq!(e.state().round, 1);
        assert_eq!(e.state().votes, votes(0, 0, 0));
        let run = e.tul().unwrap();
        assert_eq!(run.memory, vec![]);
        assert_eq!(run.current.number, 1);
        assert_eq!(run.tuls_to_count, 2);
    }

    // ---- restore ----

    #[test]
    fn restore_keeps_the_board_as_deductions() {
        let mut e = started(Mode::Tul, 1);
        let mut s = e.state().clone();
        s.timer = ClockTime::ZERO;
        s.red.points[0] = 98;
        s.round = 3;
        e.restore(s);
        assert_eq!(e.state().red.points[0], 98);
        let run = e.tul().unwrap();
        assert_eq!(run.current.number, 3);
        assert_eq!(
            run.current
                .value(Mode::Tul, Side::Red, JudgeId::new(1).unwrap()),
            98
        );
        assert_eq!(run.current.scores[0][0].presses, [[0; 3]; 2]);
        assert_eq!(run.current.scores[0][0].restored_deduction, 2);
        assert_eq!(
            reason(&tc(&mut e, 1, Side::Red, TulButton::B1)),
            IgnoreReason::NothingToCancel
        );
        td(&mut e, 1, Side::Red, TulButton::B1);
        assert_eq!(e.state().red.points[0], 96);
        assert_eq!(e.state().round, 3);
    }

    #[test]
    fn restore_on_the_same_engine_keeps_the_memory() {
        let mut e = started(Mode::Tul, 2);
        td(&mut e, 1, Side::Red, TulButton::B1);
        tk(&mut e, TkButton::Start);
        let snapshot = e.state().clone();
        e.restore(snapshot);
        let run = e.tul().unwrap();
        assert_eq!(run.memory.len(), 1);
        assert_eq!(run.tuls_to_count, 2);
    }

    #[test]
    fn restore_on_a_new_engine_starts_with_an_empty_memory() {
        let mut first = started(Mode::Tul, 2);
        td(&mut first, 1, Side::Red, TulButton::B1);
        tk(&mut first, TkButton::Start);
        td(&mut first, 1, Side::Blue, TulButton::B1);
        let snapshot = first.state().clone();

        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::Tul)
            .with_tuls(2);
        let mut e = Engine::new(setup).unwrap();
        e.restore(snapshot);
        let run = e.tul().unwrap();
        assert_eq!(run.memory, vec![]);
        assert_eq!(run.current.number, 2);
        assert_eq!(e.state().blue.points[0], 98);
    }

    #[test]
    fn restored_zero_floors_later_presses() {
        let mut e = started(Mode::Tul, 1);
        let mut s = e.state().clone();
        s.timer = ClockTime::ZERO;
        s.red.points[0] = 0;
        e.restore(s);
        assert_eq!(
            reason(&td(&mut e, 1, Side::Red, TulButton::B1)),
            IgnoreReason::AtCap
        );
        assert_eq!(e.state().red.points[0], 0);
    }

    // ---- restore of a concluded board (T7d) ----

    fn decided_after_two_tuls() -> Engine {
        let mut e = started(Mode::Tul, 2);
        tk(&mut e, TkButton::Start);
        for j in 1..=2 {
            td(&mut e, j, Side::Blue, TulButton::B1);
        }
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Finished);
        e
    }

    fn tied_after_two_tuls() -> Engine {
        let mut e = started(Mode::Tul, 2);
        td(&mut e, 1, Side::Blue, TulButton::B1);
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        e
    }

    #[test]
    fn restored_decided_tul_stays_decided_on_the_same_engine() {
        let mut e = decided_after_two_tuls();
        let before_run = e.tul().unwrap().clone();
        let snapshot = e.state().clone();
        let out = e.outcome();
        e.restore(snapshot.clone());
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), out);
        assert_eq!(e.state(), &snapshot);
        assert_eq!(e.tul().unwrap(), &before_run); // not rebuilt from the sum cells
        assert_eq!(e.advance(Ticks(e.now().0 + 10_000)), vec![]);
    }

    #[test]
    fn restored_decided_tul_stays_decided_on_a_new_engine() {
        let snapshot = decided_after_two_tuls().state().clone();
        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::Tul)
            .with_tuls(2);
        let mut e = Engine::new(setup).unwrap();
        e.restore(snapshot);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Red,
                by: WinBy::Votes
            })
        );
        assert!(!e.state().flags.main_timer_running);
    }

    #[test]
    fn restored_tie_awaits_another_tul_and_keeps_the_performance() {
        let mut e = tied_after_two_tuls();
        let before_run = e.tul().unwrap().clone();
        let snapshot = e.state().clone();
        e.restore(snapshot);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        assert_eq!(e.outcome(), None);
        assert_eq!(e.tul().unwrap(), &before_run);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().round, 3);
        assert_eq!(e.state().red.points, [100; 5]);
        let run = e.tul().unwrap();
        assert_eq!(run.memory.len(), 2);
        assert_eq!(
            run.memory[0].value(Mode::Tul, Side::Blue, JudgeId::new(1).unwrap()),
            98
        );
    }

    #[test]
    fn restored_tie_on_a_new_engine_awaits_another_tul() {
        let snapshot = tied_after_two_tuls().state().clone();
        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::Tul)
            .with_tuls(2);
        let mut e = Engine::new(setup).unwrap();
        e.restore(snapshot);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().round, 3);
        for j in 1..=2 {
            td(&mut e, j, Side::Red, TulButton::B1);
        }
        tk(&mut e, TkButton::Stop);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Blue,
                by: WinBy::Votes
            })
        );
        assert_eq!(e.state().blue.points, [100, 100, 100, 100, 0]);
    }

    #[test]
    fn another_concluded_board_on_the_same_engine_is_rebuilt() {
        let mut e = decided_after_two_tuls();
        let mut s = e.state().clone();
        s.votes = votes(0, 3, 2);
        s.blue.points = [100; 5];
        s.red.points = [98, 98, 100, 100, 100];
        s.round = 2;
        e.restore(s);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Blue,
                by: WinBy::Votes
            })
        );
        let run = e.tul().unwrap();
        assert_eq!(run.current.scores[0][0].restored_deduction, 2);
        assert_eq!(run.current.scores[0][0].presses, [[0; 3]; 2]);
    }

    // ---- restore and the memory (T7e) ----

    /// The frame of a performance on a clean board.
    fn clean_frame(e: &Engine, round: u8) -> BoutState {
        let mut s = BoutState::blank(e.state().mode);
        s.red.points = [100; 5];
        s.blue.points = [100; 5];
        s.round = round;
        s
    }

    #[test]
    fn restoring_an_earlier_tul_does_not_count_it_twice() {
        let mut e = started(Mode::Tul, 2);
        td(&mut e, 1, Side::Red, TulButton::B1);
        tk(&mut e, TkButton::Start);
        let mut s = clean_frame(&e, 1);
        s.red.points[0] = 98;
        e.restore(s);
        assert_eq!(e.tul().unwrap().memory, vec![]);
        tk(&mut e, TkButton::Start); // the first stage
        tk(&mut e, TkButton::Start); // the restored first tul ends
        assert_eq!(e.state().round, 2);
        assert_eq!(e.tul().unwrap().memory.len(), 1);
        tk(&mut e, TkButton::Stop); // the second tul ends
        assert_eq!(e.state().red.points[0], 198);
        assert_eq!(e.state().red.points[1], 200);
    }

    #[test]
    fn power_on_frame_after_a_tie_forgets_the_tie_break() {
        let mut e = tied_after_two_tuls();
        tk(&mut e, TkButton::Start);
        assert_eq!(e.tul().unwrap().counted_from, 2);
        assert_eq!(e.tul().unwrap().tuls_to_count, 1);
        let frame = clean_frame(&e, 1);
        e.restore(frame);
        assert_eq!(e.phase(), Phase::Ready);
        let run = e.tul().unwrap();
        assert_eq!(run.memory, vec![]);
        assert_eq!(run.counted_from, 0);
        assert_eq!(run.tuls_to_count, 2);
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running); // the meeting has two tuls again
        assert_eq!(e.state().round, 2);
    }

    #[test]
    fn restoring_the_second_tul_after_a_tie_counts_both_again() {
        let mut e = tied_after_two_tuls();
        tk(&mut e, TkButton::Start);
        let frame = clean_frame(&e, 2);
        e.restore(frame);
        let run = e.tul().unwrap();
        assert_eq!(run.memory.len(), 1);
        assert_eq!(run.counted_from, 0);
        assert_eq!(run.tuls_to_count, 2);
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.state().blue.points[0], 198); // the kept first tul is in the sum
    }

    #[test]
    fn restoring_a_tie_break_tul_keeps_the_tie_break() {
        let mut e = tied_after_two_tuls();
        tk(&mut e, TkButton::Start);
        let frame = clean_frame(&e, 3);
        e.restore(frame);
        let run = e.tul().unwrap();
        assert_eq!(run.memory.len(), 2);
        assert_eq!(run.counted_from, 2);
        assert_eq!(run.tuls_to_count, 1);

        // A later tie-break back to the first one: the earlier tie still stands.
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().round, 4);
        let frame = clean_frame(&e, 3);
        e.restore(frame);
        let run = e.tul().unwrap();
        assert_eq!(run.memory.len(), 2);
        assert_eq!(run.counted_from, 2);
        assert_eq!(run.tuls_to_count, 1);
    }

    #[test]
    fn restoring_a_tie_break_tul_on_a_new_engine_votes_on_it_alone() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::Tul)
            .with_tuls(2);
        let mut e = Engine::new(setup).unwrap();
        let mut frame = clean_frame(&e, 3);
        frame.blue.points = [98, 98, 100, 100, 100];
        e.restore(frame);
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Stop);
        assert_eq!(
            e.outcome(),
            Some(Outcome {
                winner: Side::Red,
                by: WinBy::Votes
            })
        );
    }

    // ---- gross error (ответ заказчика) ----

    #[test]
    fn gross_zeroes_the_whole_score_in_every_mode() {
        let s = JudgeTulScore {
            presses: [[1, 0, 1], [2, 0, 0]],
            restored_deduction: 0,
        };
        assert_eq!(s.value(Mode::Tul), 0);
        assert_eq!(s.value(Mode::TeamTul), 0);
        assert_eq!(s.value(Mode::TraditionalSparring), 0);
    }

    #[test]
    fn button_effects_use_the_steps_of_the_rules() {
        assert_eq!(
            TUL_BUTTON_EFFECTS[0][0],
            TulEffect::Deduct(TUL_ERROR_STEP_TENTHS)
        );
        assert_eq!(
            TUL_BUTTON_EFFECTS[1][0],
            TulEffect::Deduct(LEVEL_TWO_STEP_TENTHS)
        );
        assert_eq!(
            TUL_BUTTON_EFFECTS[1][2],
            TulEffect::Deduct(LEVEL_TWO_CAP_TENTHS)
        );
    }
}
