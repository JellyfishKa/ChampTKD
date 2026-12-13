//! The rules layer: true results derived from `BoutState` snapshots alone, so an emulator journal
//! and a real device's journal get the same answer. It never reads `Engine`.

use serde::{Deserialize, Serialize};

use crate::decision::{decide, votes_by, VOTING_JUDGES};
use crate::engine::{Outcome, WinBy};
use crate::guesses::{
    TraditionalStopShape, PENALTIES_CARRY_INTO_EXTRA_TIME, TEAM_EXTRA_BOUT_VOTES_ADDED,
    TEAM_TUL_RESULT_CELLS_COMPARABLE, TRADITIONAL_STOP_SHAPE,
    TRADITIONAL_UNMARKED_CLEAR_HOLDS_WINNER,
};
use crate::penalties::{
    disqualification_reason, disqualification_winner, effective, penalty_disqualifies,
    penalty_points, votes_on_disqualification,
};
use crate::setup::BoutSetup;
use crate::team::{
    add_votes, fighters_clear, in_extra_bout, is_idle_frame, starting_tally, TEAM_EXTRA_BOUT_ROUND,
    TEAM_FIGHTS,
};
use crate::traditional::{time_is_valid, TRADITIONAL_MAX_SECONDS};
use crate::tul::{decide_tul, tul_votes, RESULT_STAGE, TUL_START_TENTHS};
use crate::types::{
    BoutState, ClockTime, JudgeId, Mode, RoundKind, Side, TeamTally, Votes, JUDGE_COUNT,
};

/// Are penalties already subtracted from the device's point cells?
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DevicePointStorage {
    Raw,
    PenaltiesApplied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Undecided,
    Winner(Outcome),
    ExtraRoundDue,
    FirstTechnicalDue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Prompt {
    /// The rules say so; the device does not stop by itself, its clock runs on until `Stop`
    /// (03-sparring-5). This is the operator's word that the bout is decided, ответ заказчика: «тут уже
    /// председатель сам останавливает, как только хотя бы 1 из них получил 3 и присуждает победу».
    DisqualifyNow {
        side: Side,
        remarks: u8,
        warnings: u8,
    },
    ResultDiffersFromDevice {
        device: Votes,
        computed: Votes,
    },
    TrueScoreBelowZero {
        side: Side,
        judge: JudgeId,
        true_points: i16,
    },
    TeamTallyDiffersFromDevice {
        device: TeamTally,
        computed: TeamTally,
    },
    /// Judges 1 to 4 of a tul result frame against the sum of the stages' cards. The device's total is
    /// never believed. Not raised in team tul while `TEAM_TUL_RESULT_CELLS_COMPARABLE` is false.
    TulTotalDiffersFromDevice {
        side: Side,
        judge: JudgeId,
        device: u16,
        computed: u16,
    },
    /// A traditional attempt the votes give to `winner`, held for the operator: Red's cards were all at
    /// 100 when the second run began, so a clear before it could not be seen and that run may be Red's
    /// again (`TRADITIONAL_UNMARKED_CLEAR_HOLDS_WINNER`).
    TraditionalWinnerHeld {
        winner: Side,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedResult {
    /// [Red, Blue] by judges 1-4.
    pub true_points: [[i16; 4]; 2],
    /// The pressed points before any deduction, of the same period, [Red, Blue] by judges 1-4; a
    /// score the presses took below zero shows as 0. `true_points` is this less the deduction.
    pub raw_points: [[u16; 4]; 2],
    /// Of the current scoring period, [Red, Blue]; the same for `warnings`.
    pub remarks: [u8; 2],
    pub warnings: [u8; 2],
    pub votes: Votes,
    pub device_votes: Votes,
    pub verdict: Verdict,
    pub prompts: Vec<Prompt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMatchResult {
    pub tally: TeamTally,
    /// The closed fights in order, the extra bout last when it was held.
    pub fight_votes: Vec<Votes>,
    /// The fight number of each of `fight_votes` (6 is the extra bout), which skips or repeats when
    /// the board did.
    pub fight_numbers: Vec<u8>,
    pub winner: Option<Side>,
    pub extra_bout_due: bool,
    pub prompts: Vec<Prompt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulCards {
    pub red: [u8; JUDGE_COUNT],
    pub blue: [u8; JUDGE_COUNT],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulAttempt {
    pub number: u8,
    /// Last board of stage 0:01, then of stage 0:02 if there was one. In traditional, the one board.
    pub performances: Vec<TulCards>,
    /// [Red, Blue] per judge over `performances`; judge 5 included.
    pub sums: [[u16; JUDGE_COUNT]; 2],
    pub votes: Votes,
    /// A result stands on the board. In traditional it is true once both runs are done, and as soon as
    /// one side is out of time, while the second side may still run and change it (`05-trad` 251.386
    /// to 338.527).
    pub concluded: bool,
}

impl TulAttempt {
    /// Later hardware attempts can contain two stages. Only ties lead to another extra tul.
    pub fn scored_performances(&self, tie_break: bool) -> &[TulCards] {
        let completed = if self.concluded {
            &self.performances[..]
        } else if tie_break && self.performances.len() > 1 {
            // Moving to stage 2 closes the cards of stage 1.
            &self.performances[..1]
        } else {
            &[]
        };
        if tie_break {
            if let Some(index) = decisive_tie_break(completed) {
                return &completed[..=index];
            }
        }
        completed
    }

    /// The cells that count towards the result. Regular tuls are summed per judge.
    pub fn result_cells(&self, tie_break: bool) -> [[u16; JUDGE_COUNT]; 2] {
        if tie_break {
            return self
                .scored_performances(true)
                .last()
                .map_or([[0; JUDGE_COUNT]; 2], |cards| {
                    [cards.red.map(u16::from), cards.blue.map(u16::from)]
                });
        }
        self.sums
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulMeeting {
    /// The hardware attempts on the board. The first contains the regular performances.
    pub attempts: Vec<TulAttempt>,
    pub winner: Option<Side>,
    pub another_tul_due: bool,
    pub prompts: Vec<Prompt>,
    /// Traditional: the runs of the last attempt that went the distance and ended, so a bout whose
    /// board reads idle between the runs is still in progress. 0 in the other modes.
    pub runs_ended: u8,
}

impl TulMeeting {
    /// Which attempt closed the meeting. A device may start another attempt on a tied total even
    /// when the standalone vote on an earlier extra tul already decided the match.
    pub fn decisive_attempt(&self) -> Option<(usize, Side)> {
        decisive_tul_attempt(&self.attempts)
    }
}

fn decisive_tul_attempt(attempts: &[TulAttempt]) -> Option<(usize, Side)> {
    attempts.iter().enumerate().find_map(|(index, attempt)| {
        let tie_break = index > 0;
        if !attempt.scored_performances(tie_break).is_empty() {
            let [red, blue] = attempt.result_cells(tie_break);
            return decide_tul(&red, &blue).map(|side| (index, side));
        }
        None
    })
}

const NO_VOTES: Votes = Votes {
    red: 0,
    draw: 0,
    blue: 0,
};

/// What the cards of one scoring period say.
struct Period {
    true_points: [[i16; 4]; 2],
    raw_points: [[u16; 4]; 2],
    remarks: [u8; 2],
    warnings: [u8; 2],
    votes: Votes,
    /// The first side over the penalty limit; both cannot arise in a bout, which ends at the first.
    disqualified: Option<Side>,
    /// The last change of the cells added to one: only a press ends a first technical, not a cancel
    /// or a press clearing itself. A period whose cells never changed is a restored board.
    raised_by_a_press: bool,
}

impl Period {
    /// With the device's votes at 0-0-0 this is a board nobody has scored on: the idle frame of a new
    /// bout (ruling T6e), a board the power cut wiped. The device has compared nothing yet, so
    /// neither votes (not four draws) nor a conclusion come from it.
    fn is_untouched(&self) -> bool {
        self.true_points == [[0; 4]; 2] && self.remarks == [0; 2] && self.warnings == [0; 2]
    }
}

/// `states` must not be empty. The period runs from the last change of `round_kind` to the end.
fn current_period(setup: &BoutSetup, storage: DevicePointStorage, states: &[BoutState]) -> Period {
    let start = states
        .windows(2)
        .rposition(|w| w[0].round_kind != w[1].round_kind)
        .map_or(0, |i| i + 1);
    let period = &states[start..];
    let (first, last) = (&period[0], &period[period.len() - 1]);
    let mut result = Period {
        true_points: [[0; 4]; 2],
        raw_points: [[0; 4]; 2],
        remarks: [0; 2],
        warnings: [0; 2],
        votes: NO_VOTES,
        disqualified: None,
        raised_by_a_press: raised_by_a_press(period),
    };
    for side in Side::BOTH {
        // The first period starts from 0. A later one starts from what the device still shows,
        // which is 0 on a device that zeroes the counters.
        let carried = start > 0 && !PENALTIES_CARRY_INTO_EXTRA_TIME;
        let (from_remarks, from_warnings) = if carried {
            (first.side(side).remarks, first.side(side).warnings)
        } else {
            (0, 0)
        };
        let remarks = last.side(side).remarks.saturating_sub(from_remarks);
        let warnings = last.side(side).warnings.saturating_sub(from_warnings);
        result.remarks[side.index()] = remarks;
        result.warnings[side.index()] = warnings;
        for judge in VOTING_JUDGES {
            // Pressed points can exceed a cell, so the deduction is taken apart from them.
            // A first-technical round compares raw cells (03-sparring-4).
            let deduction = if last.round_kind == RoundKind::FirstTechnical {
                0
            } else {
                -penalty_points(setup.rules, setup.remark_deduction, remarks, warnings)
            };
            let pressed = pressed_points(storage, period, side, judge);
            result.raw_points[side.index()][judge.index()] =
                u16::try_from(pressed.max(0)).unwrap_or(0);
            result.true_points[side.index()][judge.index()] = pressed.saturating_add(deduction);
        }
        if result.disqualified.is_none() && penalty_disqualifies(setup.rules, remarks, warnings) {
            result.disqualified = Some(side);
        }
    }
    let true_points = result.true_points;
    result.votes = votes_by(|side, judge| true_points[side.index()][judge.index()]);
    result
}

fn raised_by_a_press(period: &[BoutState]) -> bool {
    let cells = |state: &BoutState| {
        VOTING_JUDGES.map(|judge| {
            [
                state.red.points[judge.index()],
                state.blue.points[judge.index()],
            ]
        })
    };
    period
        .windows(2)
        .rev()
        .find(|w| cells(&w[0]) != cells(&w[1]))
        .is_none_or(|w| {
            let (before, after) = (cells(&w[0]), cells(&w[1]));
            before
                .iter()
                .flatten()
                .zip(after.iter().flatten())
                .any(|(a, b)| b > a)
        })
}

fn pressed_points(
    storage: DevicePointStorage,
    period: &[BoutState],
    side: Side,
    judge: JudgeId,
) -> i16 {
    let cell = |state: &BoutState| i16::from(state.side(side).points[judge.index()]);
    let deduction = |state: &BoutState| {
        let s = state.side(side);
        effective(0, s.remarks, s.warnings)
    };
    match storage {
        DevicePointStorage::Raw => cell(&period[period.len() - 1]),
        // A delta in a frame where the deduction changed belongs to the penalty or its cancel, and
        // may be clipped (ruling T10b).
        DevicePointStorage::PenaltiesApplied => period
            .windows(2)
            .filter(|w| deduction(&w[1]) == deduction(&w[0]))
            .fold(cell(&period[0]), |pressed, w| {
                pressed.saturating_add(cell(&w[1]) - cell(&w[0]))
            }),
    }
}

/// The result of a sparring bout from its snapshots. An empty slice or a tul-like mode gives zeros,
/// `Undecided` and no prompts: tul-like modes go through `derive_tul`, which splits their snapshots into
/// performances. So does a team match, whose cards say nothing of the match: it goes through
/// `derive_team_match`.
pub fn derive(
    setup: &BoutSetup,
    storage: DevicePointStorage,
    states: &[BoutState],
) -> DerivedResult {
    let mut result = DerivedResult {
        true_points: [[0; 4]; 2],
        raw_points: [[0; 4]; 2],
        remarks: [0; 2],
        warnings: [0; 2],
        votes: NO_VOTES,
        device_votes: NO_VOTES,
        verdict: Verdict::Undecided,
        prompts: Vec::new(),
    };
    let Some(last) = states.last() else {
        return result;
    };
    if setup.mode.is_tul_like() || setup.mode == Mode::TeamSparring {
        return result;
    }
    let period = current_period(setup, storage, states);
    result.true_points = period.true_points;
    result.raw_points = period.raw_points;
    result.remarks = period.remarks;
    result.warnings = period.warnings;
    result.device_votes = last.votes;
    if let Some(loser) = period.disqualified {
        let (remarks, warnings) = (
            period.remarks[loser.index()],
            period.warnings[loser.index()],
        );
        result.votes = votes_on_disqualification(loser.other());
        result.verdict = Verdict::Winner(Outcome {
            winner: loser.other(),
            by: disqualification_reason(remarks, warnings),
        });
        // 07 section 8: a device that stopped for this has written the four votes itself. A running
        // one may show the same four as live votes, and has not stopped.
        if last.flags.main_timer_running || result.device_votes != result.votes {
            result.prompts.push(Prompt::DisqualifyNow {
                side: loser,
                remarks,
                warnings,
            });
        }
    } else if !period.is_untouched() || last.votes != NO_VOTES {
        result.votes = period.votes;
        result.verdict = verdict_on_cards(last, &period);
    }
    // Only on a concluded frame: the device floors a warning at 0 (03-sparring-2 52.686), so every live
    // frame with a penalty would differ. `TrueScoreBelowZero` below tells that live. The program's
    // count is the right one, ответ заказчика: «так и должны быть, так как 3 замечания дают общий
    // минус 1б, а каждое предупреждение дает минус 1б сразу».
    if result.verdict != Verdict::Undecided && result.device_votes != result.votes {
        result.prompts.push(Prompt::ResultDiffersFromDevice {
            device: result.device_votes,
            computed: result.votes,
        });
    }
    for side in Side::BOTH {
        for judge in VOTING_JUDGES {
            let true_points = result.true_points[side.index()][judge.index()];
            if true_points < 0 {
                result.prompts.push(Prompt::TrueScoreBelowZero {
                    side,
                    judge,
                    true_points,
                });
            }
        }
    }
    result
}

fn verdict_on_cards(last: &BoutState, period: &Period) -> Verdict {
    let winner = decide(period.votes);
    let won_by = |by: WinBy| winner.map(|winner| Verdict::Winner(Outcome { winner, by }));
    if last.round_kind == RoundKind::FirstTechnical {
        return if period.raised_by_a_press {
            won_by(WinBy::FirstTechnical).unwrap_or(Verdict::Undecided)
        } else {
            Verdict::Undecided
        };
    }
    if !time_is_up(last) {
        return Verdict::Undecided;
    }
    // Real frames end at round 1 after the final round (03-sparring-4); a non-final end has `in_break`
    // and is not up here.
    match last.round_kind {
        RoundKind::Extra => won_by(WinBy::ExtraRound).unwrap_or(Verdict::FirstTechnicalDue),
        _ => won_by(WinBy::Votes).unwrap_or(Verdict::ExtraRoundDue),
    }
}

fn time_is_up(state: &BoutState) -> bool {
    state.timer == ClockTime::ZERO && !state.flags.main_timer_running && !state.flags.in_break
}

/// The engine's closing frame of a match: the board cleared at 0:00, the tally in the fifth cells. The
/// wait for the extra bout reads the same.
fn is_cleared_at_zero(state: &BoutState) -> bool {
    time_is_up(state) && fighters_clear(state)
}

/// The votes of one fight's frames, or the four of a disqualification.
fn fight_votes(setup: &BoutSetup, storage: DevicePointStorage, frames: &[BoutState]) -> Votes {
    let period = current_period(setup, storage, frames);
    match period.disqualified {
        Some(loser) => votes_on_disqualification(loser.other()),
        None => period.votes,
    }
}

/// The four votes of a lost fight, if the tally went up by exactly those between two frames. The cards
/// stay through the break and cannot compute an operator's disqualification, so it shows nowhere else;
/// a fight the cards did make 4-0-0 reads the same (ruling T10c). `seen` are the frames before `after`
/// in its fight, the last being its neighbour. The jump must reach a new high on the side that jumped:
/// at a fight's end the device's cell drops for a moment and comes back (`06-team` 219.937, 220.497,
/// 221.105), and a return to a value already seen is that transient. Task 5 of the stage 2b plan holds
/// the drop for display only; this is the one guard the rules layer needs.
fn tally_jump(seen: &[BoutState], after: &BoutState) -> Option<Votes> {
    let tally = after.team?;
    let before = seen.last()?.team?;
    let jump = Votes {
        red: tally.red.checked_sub(before.red)?,
        draw: tally.draws.checked_sub(before.draws)?,
        blue: tally.blue.checked_sub(before.blue)?,
    };
    let winner = disqualification_winner(jump)?;
    let on_winner = |t: TeamTally| match winner {
        Side::Red => t.red,
        Side::Blue => t.blue,
    };
    seen.iter()
        .filter_map(|state| state.team)
        .all(|earlier| on_winner(earlier) < on_winner(tally))
        .then_some(jump)
}

/// The loser of a first action lost by disqualification, or of its wait: it joins no tally, so only
/// the votes on the last frame show it, as in ruling T9c.
fn lost_first_action(
    setup: &BoutSetup,
    storage: DevicePointStorage,
    this_match: &[BoutState],
) -> Option<Side> {
    let [seen @ .., last] = this_match else {
        return None;
    };
    if seen.is_empty() || !in_extra_bout(last) || tally_jump(seen, last).is_some() {
        return None;
    }
    let shown_loser = disqualification_winner(last.votes)?.other();
    // The first action shows 9 and 0 for a number, and its period starts by itself.
    let cards = if last.round_kind == RoundKind::FirstTechnical {
        this_match
    } else {
        this_match
            .chunk_by(|a, b| a.round == b.round)
            .next_back()
            .unwrap_or(this_match)
    };
    (current_period(setup, storage, cards).votes != last.votes).then_some(shown_loser)
}

/// The frames of the match on the board, with the number of the fight they count for. The
/// start-of-match board, in the engine's shape or a clear of the device's (`team::is_idle_frame`),
/// begins a match, also after one fight, whose number it may share, and its number stands until `Start`
/// makes 1: those frames belong to fight 1. A break keeps the fight
/// just held and its number (`06-team` 155.9 to 159.3), so its frames group with that fight. A loss in
/// a break that closes the match level shows the extra bout's number already; it counts for the fight
/// it closed.
fn team_frames(setup: &BoutSetup, states: &[BoutState]) -> Vec<BoutState> {
    // At the last gong the panel clears the cards and can still show the
    // starting tally when only phones have scored. Keep the preceding
    // fights in this journal. Restoring a standalone clear remains idle.
    let is_idle = |state: &BoutState| {
        !(state.round >= TEAM_FIGHTS && state.timer == ClockTime::ZERO)
            && is_idle_frame(state, setup)
    };
    let from = states.iter().rposition(is_idle).unwrap_or(0);
    let idle_number = states.get(from).map_or(0, |state| state.round);
    let mut in_idle = false;
    let mut frames = states[from..].to_vec();
    let mut held_by_a_break = None;
    for frame in &mut frames {
        in_idle = is_idle(frame)
            || (in_idle
                && frame.round == idle_number
                && !frame.flags.main_timer_running
                && !frame.flags.in_break);
        if in_idle {
            frame.round = 1;
        }
        if let Some(held) = held_by_a_break.filter(|_: &u8| frame.timer == ClockTime::ZERO) {
            frame.round = frame.round.min(held.saturating_add(1));
        }
        held_by_a_break = frame.flags.in_break.then_some(frame.round);
    }
    frames
}

/// Whether the jump between the last frame of one group and the first of the next is the later fight's.
/// It is when a fighter lost during a break, the later frame standing at 0:00 with the next number, or
/// when the earlier frame has closed its fight already. Otherwise it is the earlier fight's closing,
/// which a quick `Start` can overtake on a real device.
fn jump_opens_the_next_fight(before: &BoutState, after: &BoutState) -> bool {
    (before.flags.in_break && after.timer == ClockTime::ZERO) || is_cleared_at_zero(before)
}

/// A team match from its snapshots, grouped by fight number; a fight's votes come from its last frame
/// before `Start`, the cards staying through the break. The device's own tally is reported only, so
/// the `+15` and `-2` pressed on the device (`06-team` 228 to 250) cannot change the result; the one
/// thing read from it is a jump of exactly the four votes of a lost fight (`tally_jump`).
pub fn derive_team_match(
    setup: &BoutSetup,
    storage: DevicePointStorage,
    states: &[BoutState],
) -> TeamMatchResult {
    let states = &team_frames(setup, states);
    let first_action = |state: &BoutState| state.round_kind == RoundKind::FirstTechnical;
    // A fight number going back, or a board leaving the first action, is a new match.
    let start = states
        .windows(2)
        .rposition(|w| !first_action(&w[1]) && (first_action(&w[0]) || w[1].round < w[0].round))
        .map_or(0, |i| i + 1);
    let this_match = &states[start..];
    // The first action shows 9 and 0 for a number: its frames are not fights.
    let fights_end = this_match
        .iter()
        .position(first_action)
        .unwrap_or(this_match.len());
    let (fight_frames, first_action_frames) = this_match.split_at(fights_end);
    let lost_action = lost_first_action(setup, storage, this_match);
    // Waiting for the first action the loss shows on a frame of fight 6; it is no part of that fight.
    let fight_frames = match fight_frames {
        [frames @ .., _] if lost_action.is_some() && first_action_frames.is_empty() => frames,
        frames => frames,
    };

    let mut tally = starting_tally(&setup.team);
    let mut all_votes = Vec::new();
    let mut all_numbers = Vec::new();
    let mut last_closed_fight = 0;
    let mut extra_bout: Option<Option<Votes>> = None;
    let groups: Vec<_> = fight_frames.chunk_by(|a, b| a.round == b.round).collect();
    for (i, group) in groups.iter().enumerate() {
        let held = group
            .iter()
            .rposition(|state| !is_cleared_at_zero(state))
            .map_or(&group[..0], |last| &group[..=last]);
        let is_current = i + 1 == groups.len();
        let last = &group[group.len() - 1];
        // The pair across a boundary may be the later fight's, which may have no other frame.
        let closing_pair = groups
            .get(i + 1)
            .filter(|next| !jump_opens_the_next_fight(last, &next[0]))
            .and_then(|next| tally_jump(group, &next[0]));
        let opening_pair = i
            .checked_sub(1)
            .map(|before| groups[before])
            .filter(|before| jump_opens_the_next_fight(&before[before.len() - 1], &group[0]))
            .and_then(|before| tally_jump(before, &group[0]));
        let closed = !is_current
            || last.flags.in_break
            || (time_is_up(last) && (!held.is_empty() || opening_pair.is_some()));
        let round = group[0].round;
        let jump = opening_pair
            .into_iter()
            .chain((1..group.len()).filter_map(|at| tally_jump(&group[..at], &group[at])))
            .chain(closing_pair)
            .last();
        let votes = closed.then(|| {
            let frames = if held.is_empty() { group } else { held };
            jump.unwrap_or_else(|| fight_votes(setup, storage, frames))
        });
        if round == TEAM_EXTRA_BOUT_ROUND {
            if !held.is_empty() {
                extra_bout = Some(votes);
            }
        } else if closed {
            last_closed_fight = round;
        }
        if let Some(votes) = votes {
            all_votes.push(votes);
            all_numbers.push(round);
            if round != TEAM_EXTRA_BOUT_ROUND || TEAM_EXTRA_BOUT_VOTES_ADDED {
                add_votes(&mut tally, votes);
            }
        }
    }

    let all_fights_held = last_closed_fight >= TEAM_FIGHTS;
    let winner = if let Some(loser) = lost_action {
        Some(loser.other())
    } else if !first_action_frames.is_empty() {
        // Over the frames before it too, so that its period starts from what they carried.
        let period = current_period(setup, storage, this_match);
        match period.disqualified {
            Some(loser) => Some(loser.other()),
            None if period.raised_by_a_press => decide(period.votes),
            None => None,
        }
    } else if let Some(votes) = extra_bout {
        votes.and_then(decide)
    } else if all_fights_held {
        match tally.red.cmp(&tally.blue) {
            std::cmp::Ordering::Greater => Some(Side::Red),
            std::cmp::Ordering::Less => Some(Side::Blue),
            std::cmp::Ordering::Equal => None,
        }
    } else {
        None
    };
    let extra_bout_due = all_fights_held
        && winner.is_none()
        && first_action_frames.is_empty()
        && extra_bout.is_none()
        && tally.red == tally.blue;

    let mut prompts = Vec::new();
    // The device has no cell for draws: red and blue are what it can differ on.
    if let Some(device) = states.last().and_then(|state| state.team) {
        if (device.red, device.blue) != (tally.red, tally.blue) {
            prompts.push(Prompt::TeamTallyDiffersFromDevice {
                device,
                computed: tally,
            });
        }
    }
    TeamMatchResult {
        tally,
        fight_votes: all_votes,
        fight_numbers: all_numbers,
        winner,
        extra_bout_due,
        prompts,
    }
}

pub const TUL_RESULT_STAGE: u8 = RESULT_STAGE.seconds;

/// The stage of a tul or team tul in its timer: 0:01 first tul, 0:02 second, 0:03 result. Anything else
/// is stage 0, such as the 0:30 of a passing `F` key (`02-modes` 190.625).
pub fn tul_stage(timer: ClockTime) -> u8 {
    match timer {
        ClockTime {
            minutes: 0,
            seconds: seconds @ 1..=TUL_RESULT_STAGE,
        } => seconds,
        _ => 0,
    }
}

fn tul_sums(performances: &[TulCards]) -> [[u16; JUDGE_COUNT]; 2] {
    let mut sums = [[0; JUDGE_COUNT]; 2];
    for cards in performances {
        for judge in JudgeId::ALL {
            sums[0][judge.index()] += u16::from(cards.red[judge.index()]);
            sums[1][judge.index()] += u16::from(cards.blue[judge.index()]);
        }
    }
    sums
}

/// The one comparison of an attempt, for the journal and for a tracker's own stage memory. `None` is a
/// tie, and with nothing performed nothing is compared.
pub fn tul_attempt_result(performances: &[TulCards]) -> Option<Side> {
    let [red, blue] = tul_sums(performances);
    decide_tul(&red, &blue)
}

/// The first extra tul with a winner on its own cards.
pub fn decisive_tie_break(performances: &[TulCards]) -> Option<usize> {
    performances
        .iter()
        .position(|cards| tul_attempt_result(std::slice::from_ref(cards)).is_some())
}

fn tul_attempt(number: u8, performances: Vec<TulCards>, concluded: bool) -> TulAttempt {
    let sums = tul_sums(&performances);
    TulAttempt {
        number,
        votes: tul_votes(&sums[0], &sums[1]),
        performances,
        sums,
        concluded,
    }
}

fn cards_of(state: &BoutState) -> TulCards {
    TulCards {
        red: state.red.points,
        blue: state.blue.points,
    }
}

/// An attempt number standing still or going back belongs to a new meeting on the board: only a tie
/// moves it forward.
fn drop_an_earlier_meeting<T>(attempts: &mut Vec<T>, last_number: Option<u8>, number: u8) {
    if last_number.is_some_and(|last| last >= number) {
        attempts.clear();
    }
}

/// An attempt of a mode with stages, while its frames are read.
struct StagedAttempt {
    /// The round its stage 1 showed.
    number: u8,
    /// The round on its last frame. The engine's stage 2 shows the next one.
    round: u8,
    /// Boards of stages 1 and 2; each frame of a stage replaces the last, because a restart of the
    /// stage goes back to 100 and a stage start shows an all-zero board first (`04-tul-2` 143.0).
    stages: [Option<TulCards>; 2],
    /// The result frame, compared and never added.
    device_total: Option<TulCards>,
}

/// Reads two numberings of `round`: the engine's counts performances, so stage 2 of an attempt reads
/// one more and a tie after two tuls makes 3; the tracker's counts attempts, 1 and then 2. So stage 2
/// and the result belong to the open attempt whatever the round, and stage 1 opens one. So does a stage
/// 2 above a concluded attempt's round: `Stop` in stage 1 with the votes tied concludes at round 1, and
/// the engine shows the next attempt, round 2, as stage 2 of a two-tul meeting. Any other stage 2 with no
/// attempt open has no stage 1 to add to, and is passed over.
fn staged_attempts<'a>(states: impl Iterator<Item = &'a BoutState>) -> Vec<StagedAttempt> {
    let mut attempts: Vec<StagedAttempt> = Vec::new();
    let mut previous_stage = 0;
    for state in states {
        let stage = tul_stage(state.timer);
        let open = attempts.last_mut().filter(|a| a.device_total.is_none());
        match (stage, open) {
            (0, _) => {}
            (TUL_RESULT_STAGE, Some(attempt)) => {
                attempt.round = state.round;
                attempt.device_total = Some(cards_of(state));
            }
            // The same result frame again, a typed cell on it included.
            (TUL_RESULT_STAGE, None) => {
                if let Some(attempt) = attempts.last_mut().filter(|a| a.round == state.round) {
                    attempt.device_total = Some(cards_of(state));
                }
            }
            (1, Some(attempt)) if attempt.number == state.round => {
                if previous_stage != 1 {
                    attempt.stages = [None, None];
                }
                attempt.stages[0] = Some(cards_of(state));
            }
            (1, _) => {
                let last_number = attempts.last().map(|a| a.number);
                drop_an_earlier_meeting(&mut attempts, last_number, state.round);
                attempts.push(StagedAttempt {
                    number: state.round,
                    round: state.round,
                    stages: [Some(cards_of(state)), None],
                    device_total: None,
                });
            }
            (_, Some(attempt)) => {
                attempt.round = state.round;
                attempt.stages[1] = Some(cards_of(state));
            }
            (_, None) => {
                if attempts.last().is_some_and(|a| state.round > a.round) {
                    attempts.push(StagedAttempt {
                        number: state.round,
                        round: state.round,
                        stages: [None, Some(cards_of(state))],
                        device_total: None,
                    });
                }
            }
        }
        previous_stage = stage;
    }
    attempts
}

/// Judges 1 to 4 only: the device's total shows judge 5 as 00 (`04-tul-2` 144.972).
fn total_prompts(attempt: &TulAttempt, device: &TulCards, prompts: &mut Vec<Prompt>) {
    let sides = [(Side::Red, &device.red), (Side::Blue, &device.blue)];
    for (index, (side, cells)) in sides.into_iter().enumerate() {
        for judge in VOTING_JUDGES {
            let shown = u16::from(cells[judge.index()]);
            let computed = attempt.sums[index][judge.index()];
            if shown != computed {
                prompts.push(Prompt::TulTotalDiffersFromDevice {
                    side,
                    judge,
                    device: shown,
                    computed,
                });
            }
        }
    }
}

/// One run of a traditional attempt.
struct TraditionalRun {
    /// The highest clock it showed.
    clock: u16,
    /// It stopped on a run's end (`ends_a_run`) and its clock has not moved since.
    ended: bool,
    /// Red's cards had gone below 100 when it started: a clear before it could be seen.
    red_marked_before: bool,
}

/// The open traditional attempt while its frames are read.
#[derive(Default)]
struct TraditionalRuns {
    /// A side's cells were seen above zero.
    seen: [bool; 2],
    /// Red's cards have gone below 100 since the attempt or the last clear began.
    red_marked: bool,
    /// A running frame below the last run's clock starts the next run.
    runs: Vec<TraditionalRun>,
    /// The last frame read ran the clock.
    was_running: bool,
    /// The all-zero board at 0:00 was passed over since the last frame read.
    passed_zero_board: bool,
    /// Concluded on the votes of two runs, not on a side out of time.
    by_votes: bool,
    /// A fresh board at 0:00 was passed over since the attempt concluded.
    held: bool,
}

impl TraditionalRuns {
    /// A running frame: the run goes on, or the next one starts and a run that never ended (an abort,
    /// a pause and `Stop`) is forgotten, as the team runs again.
    fn follow_clock(&mut self, seconds: u16) {
        match self.runs.last_mut() {
            Some(run) if seconds >= run.clock => {
                run.clock = seconds;
                run.ended = false;
            }
            last => {
                if last.is_some_and(|run| !run.ended) {
                    self.runs.pop();
                }
                self.runs.push(TraditionalRun {
                    clock: seconds,
                    ended: false,
                    red_marked_before: self.red_marked,
                });
            }
        }
    }

    /// The runs that went the distance and ended.
    fn valid(&self) -> impl Iterator<Item = &TraditionalRun> {
        self.runs
            .iter()
            .filter(|run| run.ended && time_is_valid(run.clock))
    }
}

/// A run's end: a stopped frame straight from the running clock, in the stop shape or at the autostop.
/// A clock that stood first, and the other shape, are a pause or an abort. Under `ClockToZero` the drop
/// to 0:00 passes the all-zero board; a `Start`'s 0:00 after an abort does not.
fn ends_a_run(shape: TraditionalStopShape, runs: &TraditionalRuns, state: &BoutState) -> bool {
    let seconds = state.timer.total_seconds();
    let in_shape = match shape {
        TraditionalStopShape::ClockToZero => seconds == 0 && runs.passed_zero_board,
        TraditionalStopShape::KeepsSeconds => time_is_valid(seconds),
    };
    runs.was_running
        && !state.flags.main_timer_running
        && (in_shape || seconds == TRADITIONAL_MAX_SECONDS)
}

/// What the traditional frames came to.
struct TraditionalReading {
    attempts: Vec<TulAttempt>,
    /// The last attempt's winner is held (`TRADITIONAL_UNMARKED_CLEAR_HOLDS_WINNER`).
    held: bool,
    /// Runs of the last attempt that went the distance and ended.
    runs_ended: u8,
}

/// A traditional attempt is one board, read as it stands. All zero at 0:00 is no result: the device passes
/// through it after a stop (`05-trad` 196.011, 198.202, 250.602). A fresh board holds a result until a run
/// starts on it, as a tul clear holds one until the next stage 1. A side out of time can be joined by the
/// other, so a concluded board may still change (251.386 to 338.527).
///
/// Two runs whose clocks reached a valid time conclude on the votes once the second has ended: Red, then
/// Blue, then the five judges (`traditional::stop_stopwatch`). Only the frames count, so either numbering
/// of `round` reads alike. A run ends as `TRADITIONAL_STOP_SHAPE` says (`ends_a_run`); a run cut short in
/// `TRADITIONAL_ABORT_SHAPE` is forgotten when the next run starts. A clear brings Red's cards back to 100
/// at 0:00 and starts the runs over; one that cannot be seen holds the winner
/// (`TRADITIONAL_UNMARKED_CLEAR_HOLDS_WINNER`).
fn traditional_attempts<'a>(
    states: impl Iterator<Item = &'a BoutState>,
    shape: TraditionalStopShape,
) -> TraditionalReading {
    let empty = |cells: &[u8; JUDGE_COUNT]| *cells == [0; JUDGE_COUNT];
    let fresh = |cells: &[u8; JUDGE_COUNT]| *cells == [TUL_START_TENTHS; JUDGE_COUNT];
    let mut attempts: Vec<TulAttempt> = Vec::new();
    let mut runs = TraditionalRuns::default();
    for state in states {
        let cards = cards_of(state);
        let at_zero = state.timer == ClockTime::ZERO;
        let running = state.flags.main_timer_running;
        let concluded = attempts.last().is_some_and(|a| a.concluded);
        let holds = concluded && fresh(&cards.red) && fresh(&cards.blue);
        let zero_board = empty(&cards.red) && empty(&cards.blue);
        if at_zero && (holds || zero_board) {
            runs.held |= holds;
            runs.passed_zero_board |= zero_board;
            continue;
        }
        let both_on = !empty(&cards.red) && !empty(&cards.blue);
        let next_board = concluded && if runs.by_votes { runs.held } else { both_on };
        let last = attempts.last();
        if !last.is_some_and(|a| a.number == state.round && !next_board) {
            let last_number = last.map(|a| a.number);
            drop_an_earlier_meeting(&mut attempts, last_number, state.round);
            attempts.push(tul_attempt(state.round, Vec::new(), false));
            runs = TraditionalRuns::default();
        }
        if at_zero && !running && fresh(&cards.red) && runs.red_marked {
            runs.runs.clear();
            runs.red_marked = false;
        }
        if running {
            runs.follow_clock(state.timer.total_seconds());
        } else if ends_a_run(shape, &runs, state) {
            if let Some(run) = runs.runs.last_mut() {
                run.ended = true;
            }
        }
        runs.was_running = running;
        runs.passed_zero_board = false;
        runs.red_marked |= cards.red.iter().any(|&cell| cell < TUL_START_TENTHS);
        runs.seen[0] |= !empty(&cards.red);
        runs.seen[1] |= !empty(&cards.blue);
        let out_of_time =
            (runs.seen[0] && empty(&cards.red)) || (runs.seen[1] && empty(&cards.blue));
        let last_ended = runs.runs.last().is_some_and(|run| run.ended);
        runs.by_votes = !out_of_time && !running && last_ended && runs.valid().count() >= 2;
        runs.held = false;
        if let Some(attempt) = attempts.last_mut() {
            *attempt = tul_attempt(state.round, vec![cards], out_of_time || runs.by_votes);
        }
    }
    let unmarked = runs
        .valid()
        .last()
        .is_some_and(|run| !run.red_marked_before);
    TraditionalReading {
        attempts,
        held: runs.by_votes && unmarked && TRADITIONAL_UNMARKED_CLEAR_HOLDS_WINNER,
        runs_ended: u8::try_from(runs.valid().count()).unwrap_or(u8::MAX),
    }
}

/// A meeting from the operator's saved cards. The configured regular count is mandatory.
pub(crate) fn derive_captured_tul(
    setup: &BoutSetup,
    mut cards: impl Iterator<Item = TulCards>,
) -> TulMeeting {
    let required = usize::from(setup.tuls_per_meeting);
    let regular: Vec<_> = cards.by_ref().take(required).collect();
    let mut attempts = Vec::new();
    if !regular.is_empty() {
        attempts.push(tul_attempt(1, regular.clone(), regular.len() == required));
        for card in cards {
            if decisive_tul_attempt(&attempts).is_some() {
                break;
            }
            let number = u8::try_from(attempts.len() + 1).unwrap_or(u8::MAX);
            attempts.push(tul_attempt(number, vec![card], true));
        }
    }
    let winner = decisive_tul_attempt(&attempts).map(|(_, side)| side);
    TulMeeting {
        another_tul_due: winner.is_none() && attempts.last().is_some_and(|a| a.concluded),
        attempts,
        winner,
        prompts: Vec::new(),
        runs_ended: 0,
    }
}

/// A tul-like meeting from its snapshots; stage 2a's `derive` keeps returning `Undecided` for these modes.
/// Sums are added from the cards of each stage. In traditional the board decides once both runs are done,
/// or a side is out of time (`traditional_attempts`). Neither mode infers who ran: both sides are read
/// from the frames. Frames of another mode, such as a power-on board between stages (`04-tul-2`
/// 131.023), are passed over.
pub fn derive_tul(setup: &BoutSetup, states: &[BoutState]) -> TulMeeting {
    let on_board = states.iter().filter(|state| state.mode == setup.mode);
    let mut prompts = Vec::new();
    let mut winner_held = false;
    let mut runs_ended = 0;
    let attempts: Vec<TulAttempt> = match setup.mode {
        Mode::Tul | Mode::TeamTul => staged_attempts(on_board)
            .into_iter()
            .map(|staged| {
                let performances = staged.stages.into_iter().flatten().collect();
                let concluded = staged.device_total.is_some();
                let attempt = tul_attempt(staged.number, performances, concluded);
                let comparable = setup.mode != Mode::TeamTul || TEAM_TUL_RESULT_CELLS_COMPARABLE;
                if let Some(device) = staged.device_total.as_ref().filter(|_| comparable) {
                    total_prompts(&attempt, device, &mut prompts);
                }
                attempt
            })
            .collect(),
        Mode::TraditionalSparring => {
            let reading = traditional_attempts(on_board, TRADITIONAL_STOP_SHAPE);
            winner_held = reading.held;
            runs_ended = reading.runs_ended;
            reading.attempts
        }
        _ => Vec::new(),
    };
    let decided = if setup.mode == Mode::TraditionalSparring {
        attempts
            .last()
            .filter(|a| a.concluded)
            .and_then(|a| tul_attempt_result(&a.performances))
    } else {
        decisive_tul_attempt(&attempts).map(|(_, side)| side)
    };
    let another_tul_due = attempts.last().is_some_and(|a| a.concluded) && decided.is_none();
    if let Some(winner) = decided.filter(|_| winner_held) {
        prompts.push(Prompt::TraditionalWinnerHeld { winner });
    }
    let winner = decided.filter(|_| !winner_held);
    TulMeeting {
        attempts,
        winner,
        another_tul_due,
        prompts,
        runs_ended,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Awaiting, Engine, Phase};
    use crate::input::{Input, JudgeButton, OperatorInput, Output, TkButton, TulButton};
    use crate::setup::{BoutSetup, RuleSet, ROUND_PRESETS, TEAM_ROUND_PRESETS};
    use crate::team::TEAM_EXTRA_BOUT_ROUND;
    use crate::test_support::{pt, rk, wn};
    use crate::traditional;
    use crate::types::*;

    fn v(red: u8, draw: u8, blue: u8) -> Votes {
        Votes { red, draw, blue }
    }

    fn cards(mode: Mode, red: [u8; 4], blue: [u8; 4]) -> BoutState {
        let mut s = BoutState::blank(mode);
        s.red.points[..4].copy_from_slice(&red);
        s.blue.points[..4].copy_from_slice(&blue);
        s.timer = ClockTime::from_seconds(60);
        s.flags.main_timer_running = true;
        s
    }

    /// The cells and counters as given, timer 1:00, running.
    fn st(red: [u8; 4], blue: [u8; 4], rr: u8, rw: u8, br: u8, bw: u8) -> BoutState {
        let mut s = cards(Mode::Sparring, red, blue);
        s.red.remarks = rr;
        s.red.warnings = rw;
        s.blue.remarks = br;
        s.blue.warnings = bw;
        s
    }

    fn ended(mut s: BoutState) -> BoutState {
        s.timer = ClockTime::ZERO;
        s.flags.main_timer_running = false;
        s
    }

    fn of_kind(mut s: BoutState, kind: RoundKind) -> BoutState {
        s.round_kind = kind;
        s
    }

    /// 1:00 x 1.
    fn one_round() -> BoutSetup {
        BoutSetup::sparring(ROUND_PRESETS[5])
    }

    fn has_disqualify_prompt(d: &DerivedResult) -> bool {
        d.prompts
            .iter()
            .any(|p| matches!(p, Prompt::DisqualifyNow { .. }))
    }

    // ---- true points ----

    #[test]
    fn true_result_is_shown_when_the_device_clips() {
        // The device's comparison floors at zero and reports a draw; the truth is -1 : 0 at every
        // judge.
        let mut s = ended(st([0; 4], [0; 4], 0, 1, 0, 0));
        s.votes = v(0, 4, 0);
        let d = derive(&one_round(), DevicePointStorage::Raw, &[s]);
        assert_eq!(d.true_points[0], [-1; 4]);
        assert_eq!(d.votes, v(0, 0, 4));
        assert_eq!(d.device_votes, v(0, 4, 0));
        assert_eq!(
            d.verdict,
            Verdict::Winner(Outcome {
                winner: Side::Blue,
                by: WinBy::Votes
            })
        );
        assert!(d.prompts.contains(&Prompt::ResultDiffersFromDevice {
            device: v(0, 4, 0),
            computed: v(0, 0, 4)
        }));
        assert!(d.prompts.contains(&Prompt::TrueScoreBelowZero {
            side: Side::Red,
            judge: JudgeId::new(1).unwrap(),
            true_points: -1
        }));
    }

    #[test]
    fn true_result_recomputed_when_the_device_subtracts_and_clips_in_its_cells() {
        // Judge 1 gives 1 point; first warning: device cell 1 -> 0; second warning: the cell stays 0.
        // Truth: 1 - 2 = -1.
        let states = [
            st([1, 0, 0, 0], [0; 4], 0, 0, 0, 0),
            st([0, 0, 0, 0], [0; 4], 0, 1, 0, 0),
            st([0, 0, 0, 0], [0; 4], 0, 2, 0, 0),
        ];
        let d = derive(&one_round(), DevicePointStorage::PenaltiesApplied, &states);
        assert_eq!(d.true_points[0][0], -1);
        assert_eq!(
            derive(&one_round(), DevicePointStorage::Raw, &states).true_points[0][0],
            -2
        );
    }

    #[test]
    fn points_pressed_after_a_clipped_penalty_still_count() {
        let states = [
            st([0; 4], [0; 4], 0, 0, 0, 0),
            st([0; 4], [0; 4], 0, 1, 0, 0),
            st([2, 0, 0, 0], [0; 4], 0, 1, 0, 0),
            st([1, 0, 0, 0], [0; 4], 0, 1, 0, 0),
        ];
        let d = derive(&one_round(), DevicePointStorage::PenaltiesApplied, &states);
        assert_eq!(d.true_points[0], [0, -1, -1, -1]);
    }

    #[test]
    fn a_remark_that_costs_nothing_keeps_its_delta_when_penalties_are_applied() {
        // A second remark is not a point: the point pressed in the same frame stays.
        let states = [
            st([0; 4], [0; 4], 1, 0, 0, 0),
            st([1, 0, 0, 0], [0; 4], 2, 0, 0, 0),
        ];
        let d = derive(&one_round(), DevicePointStorage::PenaltiesApplied, &states);
        assert_eq!(d.true_points[0][0], 1);
    }

    #[test]
    fn a_cancelled_warning_is_not_a_press() {
        // Press 1; warning: cell 1 -> 0; cancel: cell 0 -> 1. One point was pressed.
        let states = [
            st([1, 0, 0, 0], [0; 4], 0, 0, 0, 0),
            st([0, 0, 0, 0], [0; 4], 0, 1, 0, 0),
            st([1, 0, 0, 0], [0; 4], 0, 0, 0, 0),
        ];
        let d = derive(&one_round(), DevicePointStorage::PenaltiesApplied, &states);
        assert_eq!(d.true_points[0][0], 1);
    }

    #[test]
    fn device_votes_are_not_compared_on_a_live_frame() {
        // 03-sparring-2 52.686: the device floors a warning at 0, so every live frame would differ.
        let mut s = st([0; 4], [0; 4], 0, 1, 0, 0);
        s.votes = v(0, 4, 0);
        let d = derive(&one_round(), DevicePointStorage::Raw, &[s]);
        assert_eq!(d.votes, v(0, 0, 4));
        assert_eq!(d.verdict, Verdict::Undecided);
        assert!(!d
            .prompts
            .iter()
            .any(|p| matches!(p, Prompt::ResultDiffersFromDevice { .. })));
        // The negative score is told live all the same.
        assert!(d
            .prompts
            .iter()
            .any(|p| matches!(p, Prompt::TrueScoreBelowZero { .. })));
    }

    #[test]
    fn a_press_is_read_on_the_voting_cells_only() {
        // The fifth cell falling after the press says nothing of the first technical.
        let zero = of_kind(
            ended(st([0; 4], [0; 4], 0, 0, 0, 0)),
            RoundKind::FirstTechnical,
        );
        let pressed = of_kind(
            ended(st([1, 1, 0, 0], [0; 4], 0, 0, 0, 0)),
            RoundKind::FirstTechnical,
        );
        let mut cell_five = pressed.clone();
        cell_five.red.points[4] = 3;
        let mut fallen = pressed.clone();
        fallen.red.points[4] = 2;
        let states = [zero, pressed, cell_five, fallen];
        let d = derive(&one_round(), DevicePointStorage::Raw, &states);
        assert_eq!(
            d.verdict,
            Verdict::Winner(Outcome {
                winner: Side::Red,
                by: WinBy::FirstTechnical
            })
        );
    }

    #[test]
    fn counters_are_reported_per_side() {
        let d = derive(
            &one_round(),
            DevicePointStorage::Raw,
            &[st([0; 4], [0; 4], 1, 2, 3, 0)],
        );
        assert_eq!(d.remarks, [1, 3]);
        assert_eq!(d.warnings, [2, 0]);
        assert_eq!(d.true_points, [[-2; 4], [-1; 4]]);
    }

    // ---- nothing to derive ----

    #[test]
    fn an_empty_journal_gives_zeros() {
        let d = derive(&one_round(), DevicePointStorage::Raw, &[]);
        assert_eq!(d.true_points, [[0; 4]; 2]);
        assert_eq!(d.remarks, [0; 2]);
        assert_eq!(d.warnings, [0; 2]);
        assert_eq!(d.votes, v(0, 0, 0));
        assert_eq!(d.device_votes, v(0, 0, 0));
        assert_eq!(d.verdict, Verdict::Undecided);
        assert!(d.prompts.is_empty());
    }

    #[test]
    fn a_tul_mode_gives_zeros() {
        let setup = one_round().with_mode(Mode::Tul);
        let mut s = BoutState::blank(Mode::Tul);
        s.red.points = [100; 5];
        s.red.warnings = 3;
        s.votes = v(3, 0, 2);
        let d = derive(&setup, DevicePointStorage::Raw, &[s]);
        assert_eq!(d.true_points, [[0; 4]; 2]);
        assert_eq!(d.votes, v(0, 0, 0));
        assert_eq!(d.verdict, Verdict::Undecided);
        assert!(d.prompts.is_empty());
    }

    #[test]
    fn an_untouched_board_has_no_votes_yet_and_no_prompt() {
        // Votes 0-0-0 are the device's "not compared yet": the engine's frames show them too.
        let mut untouched = st([0; 4], [0; 4], 0, 0, 0, 0);
        for s in [untouched.clone(), ended(untouched.clone())] {
            let d = derive(&one_round(), DevicePointStorage::Raw, &[s]);
            assert_eq!(d.votes, v(0, 0, 0));
            assert_eq!(d.verdict, Verdict::Undecided);
            assert!(d.prompts.is_empty());
        }
        // Once the device has compared, a level board is four draws, and at 0:00 a tie.
        untouched.votes = v(0, 4, 0);
        let d = derive(&one_round(), DevicePointStorage::Raw, &[ended(untouched)]);
        assert_eq!(d.votes, v(0, 4, 0));
        assert_eq!(d.verdict, Verdict::ExtraRoundDue);
        assert!(d.prompts.is_empty());
    }

    #[test]
    fn a_board_with_a_harmless_remark_is_compared() {
        let d = derive(
            &one_round(),
            DevicePointStorage::Raw,
            &[st([0; 4], [0; 4], 1, 0, 0, 0)],
        );
        assert_eq!(d.votes, v(0, 4, 0));
    }

    // ---- disqualification by penalties ----

    #[test]
    fn full_light_six_remarks_deduct_two_on_a_real_device() {
        let s = st([3, 0, 0, 0], [0; 4], 6, 0, 0, 0);
        let d = derive(
            &one_round().with_rules(RuleSet::FullLight),
            DevicePointStorage::Raw,
            &[s],
        );
        assert_eq!(d.true_points[0], [1, -2, -2, -2]);
        assert_eq!(d.verdict, Verdict::Undecided);
        assert!(!has_disqualify_prompt(&d));
    }

    #[test]
    fn full_light_nine_remarks_deduct_three_and_prompt_disqualification() {
        let s = st([3, 0, 0, 0], [0; 4], 9, 0, 0, 0);
        let d = derive(
            &one_round().with_rules(RuleSet::LightLow),
            DevicePointStorage::Raw,
            &[s],
        );
        assert_eq!(d.true_points[0][0], 0);
        assert!(d.prompts.contains(&Prompt::DisqualifyNow {
            side: Side::Red,
            remarks: 9,
            warnings: 0
        }));
        assert_eq!(
            d.verdict,
            Verdict::Winner(Outcome {
                winner: Side::Blue,
                by: WinBy::PenaltySum
            })
        );
        assert_eq!(d.votes, v(0, 0, 4));
    }

    #[test]
    fn full_light_three_remarks_and_two_warnings_prompt_disqualification() {
        let d = derive(
            &one_round().with_rules(RuleSet::FullLight),
            DevicePointStorage::Raw,
            &[st([0; 4], [0; 4], 0, 0, 3, 2)],
        );
        assert!(d.prompts.contains(&Prompt::DisqualifyNow {
            side: Side::Blue,
            remarks: 3,
            warnings: 2
        }));
        assert_eq!(d.votes, v(4, 0, 0));
    }

    #[test]
    fn standard_rules_do_not_prompt_on_nine_remarks() {
        let d = derive(
            &one_round(),
            DevicePointStorage::Raw,
            &[st([3, 0, 0, 0], [0; 4], 9, 0, 0, 0)],
        );
        assert!(!has_disqualify_prompt(&d));
        assert_eq!(d.verdict, Verdict::Undecided);
    }

    #[test]
    fn standard_three_warnings_are_lost_by_warnings() {
        let d = derive(
            &one_round(),
            DevicePointStorage::Raw,
            &[st([5; 4], [0; 4], 0, 3, 0, 0)],
        );
        assert_eq!(
            d.verdict,
            Verdict::Winner(Outcome {
                winner: Side::Blue,
                by: WinBy::Warnings
            })
        );
        assert_eq!(d.votes, v(0, 0, 4));
        assert_eq!(d.true_points[0], [2; 4]);
    }

    #[test]
    fn a_device_that_stopped_itself_gets_no_disqualify_prompt() {
        // 07 section 8: at three warnings the device stops and writes the four votes itself.
        let mut s = ended(st([0; 4], [0; 4], 0, 3, 0, 0));
        s.votes = v(0, 0, 4);
        let d = derive(&one_round(), DevicePointStorage::Raw, &[s]);
        assert!(!has_disqualify_prompt(&d));
        assert!(!d
            .prompts
            .iter()
            .any(|p| matches!(p, Prompt::ResultDiffersFromDevice { .. })));
    }

    #[test]
    fn a_running_device_whose_live_votes_read_four_has_not_stopped() {
        let mut s = st([0; 4], [1; 4], 3, 2, 0, 0);
        s.votes = v(0, 0, 4);
        let d = derive(
            &one_round().with_rules(RuleSet::FullLight),
            DevicePointStorage::Raw,
            &[s],
        );
        assert!(d.prompts.contains(&Prompt::DisqualifyNow {
            side: Side::Red,
            remarks: 3,
            warnings: 2
        }));
    }

    #[test]
    fn a_paused_device_over_the_limit_still_needs_the_operator() {
        let mut s = st([0; 4], [0; 4], 9, 0, 0, 0);
        s.flags.main_timer_running = false;
        let d = derive(
            &one_round().with_rules(RuleSet::FullLight),
            DevicePointStorage::Raw,
            &[s],
        );
        assert!(has_disqualify_prompt(&d));
    }

    // ---- when the bout is concluded ----

    #[test]
    fn one_three_zero_on_a_device_is_flagged_as_a_tie() {
        let mut s = ended(st([1, 0, 0, 0], [0; 4], 0, 0, 0, 0));
        s.votes = v(1, 3, 0);
        assert_eq!(
            derive(&one_round(), DevicePointStorage::Raw, &[s]).verdict,
            Verdict::ExtraRoundDue
        );
    }

    #[test]
    fn nothing_is_concluded_while_time_runs_or_in_a_break() {
        let lead = st([1; 4], [0; 4], 0, 0, 0, 0);
        let running = derive(
            &one_round(),
            DevicePointStorage::Raw,
            std::slice::from_ref(&lead),
        );
        assert_eq!(running.verdict, Verdict::Undecided);
        assert_eq!(running.votes, v(4, 0, 0));
        let two_rounds = BoutSetup::sparring(ROUND_PRESETS[2]);
        // The round number does not say it: real frames end at round 1 after the final round.
        let ended_lead = derive(&two_rounds, DevicePointStorage::Raw, &[ended(lead.clone())]);
        assert_eq!(
            ended_lead.verdict,
            Verdict::Winner(Outcome {
                winner: Side::Red,
                by: WinBy::Votes
            })
        );
        let mut in_break = ended(lead);
        in_break.flags.in_break = true;
        let brk = derive(&two_rounds, DevicePointStorage::Raw, &[in_break]);
        assert_eq!(brk.verdict, Verdict::Undecided);
    }

    #[test]
    fn extra_round_uses_only_its_own_period_and_penalties() {
        // The regular round ends level with a warning on Red; the device still shows that warning in
        // the extra round. `PENALTIES_CARRY_INTO_EXTRA_TIME` is false, so it does not count there.
        let states = [
            ended(st([2; 4], [1; 4], 0, 1, 0, 0)),
            of_kind(st([0; 4], [0; 4], 0, 1, 0, 0), RoundKind::Extra),
            of_kind(ended(st([1; 4], [1; 4], 0, 1, 0, 0)), RoundKind::Extra),
        ];
        let d = derive(&one_round(), DevicePointStorage::Raw, &states);
        assert_eq!(d.true_points, [[1; 4], [1; 4]]);
        assert_eq!(d.warnings, [0, 0]);
        assert_eq!(d.votes, v(0, 4, 0));
        assert_eq!(d.verdict, Verdict::FirstTechnicalDue);
    }

    #[test]
    fn a_penalty_given_in_the_extra_round_counts_there() {
        let states = [
            ended(st([1; 4], [1; 4], 0, 1, 2, 0)),
            of_kind(st([0; 4], [0; 4], 0, 1, 2, 0), RoundKind::Extra),
            of_kind(ended(st([1; 4], [1; 4], 0, 2, 3, 0)), RoundKind::Extra),
        ];
        let d = derive(&one_round(), DevicePointStorage::Raw, &states);
        assert_eq!(d.warnings, [1, 0]);
        // One new remark on Blue: the two carried do not make a third in this period.
        assert_eq!(d.remarks, [0, 1]);
        assert_eq!(d.true_points, [[0; 4], [1; 4]]);
        assert_eq!(
            d.verdict,
            Verdict::Winner(Outcome {
                winner: Side::Blue,
                by: WinBy::ExtraRound
            })
        );
    }

    #[test]
    fn a_device_that_zeroes_the_penalties_needs_nothing_subtracted() {
        let states = [
            ended(st([1; 4], [1; 4], 0, 1, 0, 0)),
            of_kind(st([0; 4], [0; 4], 0, 0, 0, 0), RoundKind::Extra),
            of_kind(st([0; 4], [0; 4], 0, 1, 0, 0), RoundKind::Extra),
        ];
        let d = derive(&one_round(), DevicePointStorage::Raw, &states);
        assert_eq!(d.warnings, [1, 0]);
        assert_eq!(d.true_points[0], [-1; 4]);
    }

    #[test]
    fn first_technical_needs_two_judges_on_a_device() {
        let one = of_kind(
            ended(st([1, 0, 0, 0], [0; 4], 0, 0, 0, 0)),
            RoundKind::FirstTechnical,
        );
        let d = derive(&one_round(), DevicePointStorage::Raw, &[one]);
        assert_eq!(d.verdict, Verdict::Undecided);
        let two = of_kind(
            ended(st([1, 1, 0, 0], [0; 4], 0, 0, 0, 0)),
            RoundKind::FirstTechnical,
        );
        let d = derive(&one_round(), DevicePointStorage::Raw, &[two]);
        assert_eq!(
            d.verdict,
            Verdict::Winner(Outcome {
                winner: Side::Red,
                by: WinBy::FirstTechnical
            })
        );
    }

    // ---- team match ----

    fn team_setup() -> BoutSetup {
        BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring)
    }

    /// A finished fight on the board: one card per voter, `r` for Red, `b` for Blue, else level.
    fn fight(round: u8, votes: &str) -> BoutState {
        let (mut red, mut blue) = ([0; 4], [0; 4]);
        for (i, c) in votes.chars().enumerate() {
            match c {
                'r' => red[i] = 1,
                'b' => blue[i] = 1,
                _ => {}
            }
        }
        let mut s = ended(cards(Mode::TeamSparring, red, blue));
        s.round = round;
        s
    }

    /// PR p. 74-75: 1-1-2, 3-1-0, 1-2-1, 1-0-3, 1-3-0 gives 7 : 6.
    fn worked_example() -> Vec<BoutState> {
        vec![
            fight(1, "r-bb"),
            fight(2, "rrr-"),
            fight(3, "r--b"),
            fight(4, "rbbb"),
            fight(5, "r---"),
        ]
    }

    fn team_tally(red: u8, blue: u8, draws: u8) -> TeamTally {
        TeamTally { red, blue, draws }
    }

    #[test]
    fn team_match_from_snapshots_ignores_a_fifteen_on_the_device() {
        let mut states = worked_example();
        states.last_mut().unwrap().team = Some(team_tally(22, 6, 7));
        let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &states);
        assert_eq!(d.tally, team_tally(7, 6, 7));
        assert_eq!(d.winner, Some(Side::Red));
        assert!(!d.extra_bout_due);
        assert_eq!(
            d.fight_votes,
            [v(1, 1, 2), v(3, 1, 0), v(1, 2, 1), v(1, 0, 3), v(1, 3, 0)]
        );
        assert!(d.prompts.contains(&Prompt::TeamTallyDiffersFromDevice {
            device: team_tally(22, 6, 7),
            computed: team_tally(7, 6, 7)
        }));
    }

    #[test]
    fn team_tie_reports_extra_bout_due() {
        let level: Vec<_> = (1..=5).map(|round| fight(round, "rb--")).collect();
        let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &level);
        assert_eq!(d.tally, team_tally(5, 5, 10));
        assert_eq!(d.winner, None);
        assert!(d.extra_bout_due);
    }

    /// Ответ заказчика: «тут уже председатель сам останавливает, как только хотя бы 1 из них получил 3
    /// и присуждает победу».
    #[test]
    fn the_third_warning_prompts_on_a_running_frame_and_decides_at_that_moment() {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]);
        assert_eq!(setup.rules, RuleSet::Standard);
        let mut e = Engine::new(setup.clone()).unwrap();
        let mut states = vec![e.state().clone()];
        let mut record = |out: Vec<Output>| {
            states.extend(out.into_iter().filter_map(|o| match o {
                Output::StateChanged(state) => Some(state),
                _ => None,
            }));
            derive(&setup, DevicePointStorage::Raw, &states)
        };
        record(e.apply(Input::Timekeeper(TkButton::Start)));
        for _ in 0..2 {
            let d = record(wn(&mut e, Side::Blue));
            assert!(d
                .prompts
                .iter()
                .all(|p| !matches!(p, Prompt::DisqualifyNow { .. })));
            assert_eq!(e.outcome(), None);
        }

        let d = record(wn(&mut e, Side::Blue));
        let prompt = Prompt::DisqualifyNow {
            side: Side::Blue,
            remarks: 0,
            warnings: 3,
        };
        assert!(d.prompts.contains(&prompt));
        let decided = Some(Outcome {
            winner: Side::Red,
            by: WinBy::Warnings,
        });
        assert_eq!(e.outcome(), decided);
        assert_eq!(e.phase(), Phase::Running);
        assert!(e.state().flags.main_timer_running);

        // The clock runs on and the prompt stands until `Stop`.
        let shown = e.state().timer;
        let now = e.now().0;
        let d = record(e.advance(Ticks(now + 5 * TICKS_PER_SECOND)));
        assert_ne!(e.state().timer, shown);
        assert!(d.prompts.contains(&prompt));
        assert_eq!(e.outcome(), decided);
        assert_eq!(e.phase(), Phase::Running);

        let d = record(e.apply(Input::Timekeeper(TkButton::Stop)));
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), decided);
        assert!(!d.prompts.contains(&prompt));
    }

    #[test]
    fn team_missing_members_add_their_penalty_and_the_match_keeps_five_fights() {
        let mut setup = team_setup();
        setup.team.red_missing = 1;
        let mut states: Vec<_> = (1..=4).map(|round| fight(round, "rrr-")).collect();
        let d = derive_team_match(&setup, DevicePointStorage::Raw, &states);
        assert_eq!(d.tally, team_tally(12, 5, 4));
        assert_eq!(d.winner, None);
        assert!(!d.extra_bout_due);

        states.push(fight(5, "rrr-"));
        let d = derive_team_match(&setup, DevicePointStorage::Raw, &states);
        assert_eq!(d.tally, team_tally(15, 5, 5));
        assert_eq!(d.winner, Some(Side::Red));
    }

    #[test]
    fn team_disqualification_on_the_board_gives_the_opponent_four_votes() {
        let mut states = worked_example();
        states[0].red.warnings = 3;
        let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &states);
        assert_eq!(d.fight_votes[0], v(0, 0, 4));
        assert_eq!(d.tally, team_tally(6, 8, 6));
        assert_eq!(d.winner, Some(Side::Blue));
    }

    #[test]
    fn a_jump_of_four_votes_is_the_fights_result_when_the_cards_do_not_compute_it() {
        let setup = team_setup();
        let mut states = vec![fight(1, "rr--"), fight(2, "----")];
        states[1].team = Some(team_tally(0, 4, 0));
        let d = derive_team_match(&setup, DevicePointStorage::Raw, &states);
        assert_eq!(d.fight_votes, [v(0, 0, 4)]);
        assert_eq!(d.tally, team_tally(0, 4, 0));
        assert!(d.prompts.is_empty(), "{:?}", d.prompts);
    }

    #[test]
    fn any_other_jump_leaves_the_cards_and_is_flagged() {
        for device in [
            team_tally(0, 3, 0),
            team_tally(0, 4, 1),
            team_tally(4, 4, 0),
        ] {
            let mut states = vec![fight(1, "rr--"), fight(2, "----")];
            states[1].team = Some(device);
            let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &states);
            assert_eq!(d.fight_votes, [v(2, 2, 0)], "{device:?}");
            assert_eq!(d.tally, team_tally(2, 0, 2));
            assert_eq!(d.prompts.len(), 1);
        }
    }

    #[test]
    fn team_extra_bout_decides_when_present() {
        let mut states = worked_example();
        states.push(fight(TEAM_EXTRA_BOUT_ROUND, "bb--"));
        let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &states);
        assert_eq!(d.tally, team_tally(7, 8, 9));
        assert_eq!(d.winner, Some(Side::Blue));
        assert!(!d.extra_bout_due);
    }

    #[test]
    fn team_extra_bout_tied_waits_for_the_first_action_which_then_decides() {
        let mut states = worked_example();
        states.push(fight(TEAM_EXTRA_BOUT_ROUND, "b---"));
        let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &states);
        assert_eq!(d.winner, None);
        assert!(!d.extra_bout_due);
        let tally = d.tally;

        let mut action = of_kind(fight(9, "rr--"), RoundKind::FirstTechnical);
        states.push(action.clone());
        action.round = 0;
        states.push(action);
        let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &states);
        assert_eq!(d.winner, Some(Side::Red));
        assert_eq!(d.tally, tally, "the first action's cards are not fights");
        assert_eq!(d.fight_votes.len(), 6);
    }

    #[test]
    fn team_first_action_has_its_own_penalties() {
        // Red's warning from the extra bout is still on the board; it does not lose the first action.
        let mut states = worked_example();
        let mut extra = fight(TEAM_EXTRA_BOUT_ROUND, "b---");
        extra.red.warnings = 1;
        states.push(extra);
        let mut action = of_kind(fight(9, "rr--"), RoundKind::FirstTechnical);
        action.red.warnings = 1;
        states.push(action);
        let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &states);
        assert_eq!(d.winner, Some(Side::Red));
    }

    #[test]
    fn live_votes_in_the_extra_bout_are_no_loss_when_penalties_are_applied() {
        // Red pressed 2 on every card and took a warning: the cells show 1, the device's votes
        // 4-0-0 are the true ones, and the bout runs on.
        let frame = |red, warnings, votes| {
            let mut s = cards(Mode::TeamSparring, red, [0; 4]);
            s.round = TEAM_EXTRA_BOUT_ROUND;
            s.red.warnings = warnings;
            s.votes = votes;
            s
        };
        let mut states = worked_example();
        states.push(frame([2; 4], 0, v(4, 0, 0)));
        states.push(frame([1; 4], 1, v(4, 0, 0)));
        let d = derive_team_match(&team_setup(), DevicePointStorage::PenaltiesApplied, &states);
        assert_eq!(d.winner, None);
    }

    #[test]
    fn team_match_has_no_winner_before_its_last_fight_ends() {
        let mut states = worked_example();
        states.truncate(2);
        let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &states);
        assert_eq!(d.tally, team_tally(4, 2, 2));
        assert_eq!(d.winner, None);
        assert!(!d.extra_bout_due);
    }

    #[test]
    fn a_team_fight_in_progress_is_not_in_the_tally() {
        let mut states = worked_example();
        states.truncate(1);
        states.push({
            let mut s = cards(Mode::TeamSparring, [1; 4], [0; 4]);
            s.round = 2;
            s
        });
        let d = derive_team_match(&team_setup(), DevicePointStorage::Raw, &states);
        assert_eq!(d.tally, team_tally(1, 2, 1));
        assert_eq!(d.fight_votes.len(), 1);
    }

    #[test]
    fn an_empty_team_journal_gives_the_starting_tally() {
        let mut setup = team_setup();
        setup.team.blue_missing = 2;
        let d = derive_team_match(&setup, DevicePointStorage::Raw, &[]);
        assert_eq!(d.tally, team_tally(10, 0, 0));
        assert!(d.fight_votes.is_empty());
        assert_eq!(d.winner, None);
        assert!(!d.extra_bout_due);
        assert!(d.prompts.is_empty());
    }

    // ---- a whole team journal from the engine ----

    struct Journal {
        engine: Engine,
        states: Vec<BoutState>,
    }

    impl Journal {
        fn new(setup: BoutSetup) -> Journal {
            let engine = Engine::new(setup).unwrap();
            let states = vec![engine.state().clone()];
            Journal { engine, states }
        }

        fn record(&mut self, out: Vec<Output>) {
            self.states.extend(out.into_iter().filter_map(|o| match o {
                Output::StateChanged(s) => Some(s),
                _ => None,
            }));
        }

        fn press(&mut self, button: TkButton) {
            let out = self.engine.apply(Input::Timekeeper(button));
            self.record(out);
        }

        fn run_out(&mut self) {
            let left = u64::from(self.engine.state().timer.total_seconds()) * TICKS_PER_SECOND;
            let out = self.engine.advance(Ticks(self.engine.now().0 + left));
            self.record(out);
        }

        fn point(&mut self, judge: u8, side: Side) {
            let out = pt(&mut self.engine, judge, side, 1);
            self.record(out);
        }

        fn play(&mut self, red: &[u8], blue: &[u8]) {
            if self.engine.phase() == Phase::Break {
                self.run_out();
            }
            self.press(TkButton::Start);
            red.iter().for_each(|j| self.point(*j, Side::Red));
            blue.iter().for_each(|j| self.point(*j, Side::Blue));
            self.run_out();
        }

        fn derived(&self) -> TeamMatchResult {
            derive_team_match(self.engine.setup(), DevicePointStorage::Raw, &self.states)
        }

        /// The computed tally is the device's own, so nothing is flagged.
        fn assert_agrees(&self) {
            let d = self.derived();
            assert_eq!(Some(d.tally), self.engine.state().team);
            assert!(d.prompts.is_empty(), "{:?}", d.prompts);
        }
    }

    /// A sparring journal through extra time: each stage reads as the engine stands, with no prompt.
    #[test]
    fn an_engine_journal_through_extra_time_and_the_first_action() {
        let mut j = Journal::new(one_round());
        let stage = |j: &Journal, verdict: Verdict| {
            let d = derive(j.engine.setup(), DevicePointStorage::Raw, &j.states);
            assert_eq!(d.votes, j.engine.state().votes);
            assert_eq!(d.verdict, verdict);
            assert!(d.prompts.is_empty(), "{:?}", d.prompts);
        };
        stage(&j, Verdict::Undecided);
        j.press(TkButton::Start);
        stage(&j, Verdict::Undecided);
        j.point(1, Side::Red);
        let remark = rk(&mut j.engine, Side::Red); // nothing to deduct yet
        j.record(remark);
        j.run_out();
        stage(&j, Verdict::ExtraRoundDue);
        j.press(TkButton::Start); // the board clears
        stage(&j, Verdict::Undecided);
        j.press(TkButton::Start);
        j.point(2, Side::Blue);
        j.run_out();
        stage(&j, Verdict::FirstTechnicalDue);
        j.press(TkButton::Start);
        stage(&j, Verdict::Undecided);
        j.point(3, Side::Blue);
        stage(&j, Verdict::Undecided);
        j.point(4, Side::Blue);
        let won = Verdict::Winner(Outcome {
            winner: Side::Blue,
            by: WinBy::FirstTechnical,
        });
        stage(&j, won);
        assert_eq!(
            j.engine.outcome(),
            Some(Outcome {
                winner: Side::Blue,
                by: WinBy::FirstTechnical,
            })
        );
    }

    #[test]
    fn an_engine_team_journal_agrees_fight_by_fight() {
        let mut j = Journal::new(team_setup());
        j.assert_agrees();
        let fights: [(&[u8], &[u8]); 5] = [
            (&[1], &[3, 4]),
            (&[1, 2, 3], &[]),
            (&[1], &[4]),
            (&[1], &[2, 3, 4]),
            (&[1], &[]),
        ];
        for (i, (red, blue)) in fights.iter().enumerate() {
            assert_eq!(j.derived().winner, None, "before fight {}", i + 1);
            j.play(red, blue);
            j.assert_agrees();
        }
        let d = j.derived();
        assert_eq!(d.tally, team_tally(7, 6, 7));
        assert_eq!(d.winner, j.engine.outcome().map(|o| o.winner));
        assert_eq!(d.winner, Some(Side::Red));
    }

    #[test]
    fn an_engine_team_journal_through_the_extra_bout_and_first_action() {
        let mut j = Journal::new(team_setup());
        for _ in 0..5 {
            j.play(&[], &[]);
            j.assert_agrees();
        }
        let d = j.derived();
        assert_eq!(d.winner, None);
        assert!(d.extra_bout_due);
        assert_eq!(d.tally, team_tally(0, 0, 20));

        j.press(TkButton::Start); // the board clears
        j.assert_agrees();
        assert!(!j.derived().extra_bout_due);
        j.press(TkButton::Start);
        j.point(1, Side::Red);
        j.run_out(); // 1-3-0: a tie, the first action is due
        j.assert_agrees();
        let d = j.derived();
        assert_eq!(d.winner, None);
        assert!(!d.extra_bout_due);

        j.press(TkButton::Start);
        j.point(2, Side::Blue);
        j.point(3, Side::Blue);
        j.assert_agrees();
        assert_eq!(j.engine.outcome().map(|o| o.winner), Some(Side::Blue));
        assert_eq!(j.derived().winner, Some(Side::Blue));
    }

    #[test]
    fn an_engine_team_journal_with_a_third_warning_and_a_disqualification() {
        let mut j = Journal::new(team_setup());
        // Fight 1: Red leads on two cards, then takes a third warning.
        j.press(TkButton::Start);
        j.point(1, Side::Red);
        j.point(2, Side::Red);
        for _ in 0..3 {
            let warning = wn(&mut j.engine, Side::Red);
            j.record(warning);
        }
        j.assert_agrees();
        // Fight 2: Blue leads on three cards and is disqualified.
        j.play(&[], &[]);
        let d = j.derived();
        assert_eq!(d.fight_votes, [v(0, 0, 4), v(0, 4, 0)]);
        j.run_out();
        j.press(TkButton::Start);
        j.point(1, Side::Blue);
        j.point(2, Side::Blue);
        j.point(3, Side::Blue);
        let out = j
            .engine
            .apply(Input::Operator(OperatorInput::DisqualifyFighter {
                side: Side::Blue,
            }));
        j.record(out);
        j.assert_agrees();
        assert_eq!(j.derived().fight_votes[2], v(4, 0, 0));
        j.play(&[1], &[]);
        j.play(&[1], &[]);
        j.assert_agrees();
        let d = j.derived();
        assert_eq!(d.tally, team_tally(6, 4, 10));
        assert_eq!(d.winner, j.engine.outcome().map(|o| o.winner));
        assert_eq!(d.winner, Some(Side::Red));
    }

    #[test]
    fn a_disqualification_in_the_last_fight_and_in_the_extra_bout() {
        let mut j = Journal::new(team_setup());
        for _ in 0..4 {
            j.play(&[], &[]);
        }
        j.run_out();
        j.press(TkButton::Start);
        j.point(1, Side::Red);
        let lost = |j: &mut Journal, side| {
            let out = j
                .engine
                .apply(Input::Operator(OperatorInput::DisqualifyFighter { side }));
            j.record(out);
        };
        lost(&mut j, Side::Red);
        j.assert_agrees();
        assert_eq!(j.derived().winner, Some(Side::Blue));

        // The same match, level, with the disqualification in the extra bout.
        let mut j = Journal::new(team_setup());
        for _ in 0..5 {
            j.play(&[], &[]);
        }
        j.press(TkButton::Start);
        j.press(TkButton::Start);
        j.point(1, Side::Red);
        lost(&mut j, Side::Red);
        j.assert_agrees();
        assert_eq!(j.engine.outcome().map(|o| o.winner), Some(Side::Blue));
        assert_eq!(j.derived().winner, Some(Side::Blue));
    }

    #[test]
    fn a_disqualification_at_the_first_action_decides_and_joins_no_tally() {
        let lost = |j: &mut Journal| {
            let out = j
                .engine
                .apply(Input::Operator(OperatorInput::DisqualifyFighter {
                    side: Side::Red,
                }));
            j.record(out);
        };
        let level_match = || {
            let mut j = Journal::new(team_setup());
            for _ in 0..5 {
                j.play(&[], &[]);
            }
            j
        };
        // Sent straight to the first action from the wait for the extra bout, then while it waits.
        let mut j = level_match();
        j.press(TkButton::FirstTechnical);
        lost(&mut j);
        j.assert_agrees();
        assert_eq!(j.derived().winner, Some(Side::Blue));
        assert!(!j.derived().extra_bout_due);
        // While it runs.
        let mut j = level_match();
        j.press(TkButton::FirstTechnical);
        j.press(TkButton::Start);
        j.point(1, Side::Red);
        lost(&mut j);
        j.assert_agrees();
        assert_eq!(j.derived().winner, Some(Side::Blue));
        // After a tied extra bout, whose votes stay in the tally.
        let mut j = level_match();
        j.press(TkButton::Start);
        j.press(TkButton::Start);
        j.point(1, Side::Red);
        j.run_out();
        lost(&mut j);
        j.assert_agrees();
        assert_eq!(j.derived().fight_votes.len(), 6);
        assert_eq!(j.derived().winner, Some(Side::Blue));
    }

    #[test]
    fn a_new_match_on_the_same_journal_forgets_the_old_one() {
        let mut j = Journal::new(team_setup());
        j.play(&[1, 2], &[]);
        j.play(&[1, 2], &[]);
        j.press(TkButton::Stop);
        j.assert_agrees();
        j.press(TkButton::Stop);
        j.assert_agrees();
        j.play(&[], &[1, 2]);
        j.assert_agrees();
        assert_eq!(j.derived().tally, team_tally(0, 2, 2));
    }

    #[test]
    fn derive_reads_nothing_from_a_team_match() {
        let mut states = worked_example();
        states.push(fight(5, "rr--")); // a last fight whose cards alone would name a winner
        let d = derive(&team_setup(), DevicePointStorage::Raw, &states);
        assert_eq!(d.true_points, [[0; 4]; 2]);
        assert_eq!(d.remarks, [0; 2]);
        assert_eq!(d.warnings, [0; 2]);
        assert_eq!(d.votes, NO_VOTES);
        assert_eq!(d.device_votes, NO_VOTES);
        assert_eq!(d.verdict, Verdict::Undecided);
        assert!(d.prompts.is_empty());
    }

    #[test]
    fn a_decided_first_action_keeps_the_engine_and_the_snapshots_in_step() {
        let mut j = Journal::new(team_setup());
        for _ in 0..5 {
            j.play(&[], &[]);
        }
        j.press(TkButton::FirstTechnical);
        j.press(TkButton::Start);
        j.point(1, Side::Red);
        j.point(2, Side::Red);
        j.assert_agrees();
        assert_eq!(j.derived().winner, Some(Side::Red));
        assert_eq!(j.engine.outcome().map(|o| o.winner), Some(Side::Red));
        assert_eq!(j.engine.fights().len(), 6);
        // The first action is a fight of the engine's list, and of no tally.
        assert_eq!(j.derived().fight_votes.len(), 5);
    }

    // ---- tul-like modes ----

    fn tul_setup() -> BoutSetup {
        BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::Tul)
            .with_tuls(2)
    }

    fn board(seconds: u8, attempt: u8, red: [u8; 5], blue: [u8; 5]) -> BoutState {
        let mut s = BoutState::blank(Mode::Tul);
        s.timer = ClockTime {
            minutes: 0,
            seconds,
        };
        s.round = attempt;
        s.red.points = red;
        s.blue.points = blue;
        s
    }

    #[test]
    fn sums_take_judge_five_from_the_stages_not_from_the_total() {
        let states = [
            board(1, 1, [0; 5], [0; 5]), // stage start, zero for a moment
            board(1, 1, [100; 5], [100; 5]),
            board(1, 1, [90, 100, 100, 100, 80], [100; 5]),
            board(2, 1, [0; 5], [0; 5]),
            board(2, 1, [100; 5], [100; 5]),
            board(2, 1, [100, 100, 100, 100, 70], [100, 100, 100, 100, 90]),
            board(3, 1, [190, 200, 200, 200, 0], [200, 200, 200, 200, 0]),
        ];
        let m = derive_tul(&tul_setup(), &states);
        let a = &m.attempts[0];
        assert_eq!(a.sums[0], [190, 200, 200, 200, 150]);
        assert_eq!(a.sums[1], [200, 200, 200, 200, 190]);
        assert_eq!(
            a.votes,
            Votes {
                red: 0,
                draw: 3,
                blue: 2
            }
        );
        assert_eq!(m.winner, Some(Side::Blue));
        assert!(m.prompts.is_empty());
    }

    #[test]
    fn a_restarted_stage_counts_its_last_board_only() {
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(2, 1, [80; 5], [80; 5]),
            board(2, 1, [0; 5], [0; 5]),
            board(2, 1, [100; 5], [100; 5]),
            board(3, 1, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
        ];
        assert_eq!(
            derive_tul(&tul_setup(), &states).attempts[0].performances[1].red,
            [100; 5]
        );
    }

    #[test]
    fn stage_two_and_the_result_join_the_open_attempt_whatever_the_round() {
        // The engine's numbering: stage 2 shows round 2, and so does its result.
        let states = [
            board(1, 1, [100; 5], [94; 5]),
            board(2, 2, [98; 5], [100; 5]),
            board(3, 2, [198, 198, 198, 198, 0], [194, 194, 194, 194, 0]),
        ];
        let m = derive_tul(&tul_setup(), &states);
        assert_eq!(m.attempts.len(), 1);
        assert_eq!(m.attempts[0].number, 1);
        assert_eq!(m.attempts[0].sums, [[198; 5], [194; 5]]);
        assert_eq!(m.winner, Some(Side::Red));
        assert!(m.prompts.is_empty(), "{:?}", m.prompts);
    }

    #[test]
    fn stage_two_above_a_concluded_attempt_opens_the_next() {
        // The engine's numbering after `Stop` in stage 1 with the votes tied: the next attempt is round
        // 2, which a two-tul meeting shows as stage 2.
        let tied = [100, 100, 100, 100, 0];
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(3, 1, tied, tied),
            board(2, 2, [98; 5], [100; 5]),
            board(3, 2, [98, 98, 98, 98, 0], tied),
        ];
        let m = derive_tul(&tul_setup(), &states);
        let numbers: Vec<_> = m.attempts.iter().map(|a| a.number).collect();
        assert_eq!(numbers, [1, 2]);
        assert_eq!(m.attempts[1].sums, [[98; 5], [100; 5]]);
        assert_eq!(m.winner, Some(Side::Blue));
        assert!(!m.another_tul_due);
        assert!(m.prompts.is_empty(), "{:?}", m.prompts);
    }

    #[test]
    fn stage_two_not_above_a_concluded_attempt_opens_nothing() {
        let tied = [100, 100, 100, 100, 0];
        let states = [
            board(1, 2, [100; 5], [100; 5]),
            board(3, 2, tied, tied),
            board(2, 2, [98; 5], [100; 5]),
        ];
        let m = derive_tul(&tul_setup(), &states);
        assert_eq!(m.attempts.len(), 1);
        assert!(m.another_tul_due);
    }

    #[test]
    fn with_nothing_open_only_stage_one_opens_an_attempt() {
        // No stage 1 to add to: no attempt, and no winner read from half a meeting.
        let states = [
            board(2, 1, [100; 5], [90; 5]),
            board(3, 1, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0]),
        ];
        let m = derive_tul(&tul_setup(), &states);
        assert!(m.attempts.is_empty());
        assert_eq!(m.winner, None);
    }

    #[test]
    fn a_tie_break_in_the_engines_numbering_is_its_own_attempt() {
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(2, 2, [100; 5], [100; 5]),
            board(3, 2, [200, 200, 200, 200, 0], [200, 200, 200, 200, 0]),
            board(1, 3, [100; 5], [90; 5]),
            board(3, 3, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0]),
        ];
        let m = derive_tul(&tul_setup(), &states);
        let numbers: Vec<_> = m.attempts.iter().map(|a| a.number).collect();
        assert_eq!(numbers, [1, 3]);
        assert_eq!(m.attempts[1].sums, [[100; 5], [90; 5]]);
        assert_eq!(m.winner, Some(Side::Red));
    }

    #[test]
    fn a_result_frame_of_another_round_does_not_change_a_concluded_attempt() {
        let result = [100, 100, 100, 100, 0];
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(3, 1, result, result),
            board(3, 2, [90, 90, 90, 90, 0], result),
        ];
        let m = derive_tul(&tul_setup(), &states);
        assert_eq!(m.attempts.len(), 1);
        assert!(m.prompts.is_empty(), "{:?}", m.prompts);
    }

    #[test]
    fn tie_asks_for_another_tul_and_the_next_attempt_counts_alone() {
        let tie = [
            board(1, 1, [100; 5], [100; 5]),
            board(3, 1, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
        ];
        let m = derive_tul(&tul_setup(), &tie);
        assert!(m.another_tul_due);
        assert_eq!(m.winner, None);
        let mut more = tie.to_vec();
        more.push(board(1, 2, [100; 5], [90, 90, 90, 100, 100]));
        more.push(board(3, 2, [100, 100, 100, 100, 0], [90, 90, 90, 100, 0]));
        let m = derive_tul(&tul_setup(), &more);
        assert_eq!(m.winner, Some(Side::Red));
        assert_eq!(m.attempts.len(), 2);
    }

    #[test]
    fn the_first_decisive_tie_break_performance_wins() {
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(2, 1, [100; 5], [100; 5]),
            board(3, 1, [200, 200, 200, 200, 0], [200, 200, 200, 200, 0]),
            board(1, 2, [100; 5], [90; 5]),
            board(2, 2, [80; 5], [100; 5]),
            board(3, 2, [180, 180, 180, 180, 0], [190, 190, 190, 190, 0]),
        ];
        let at_stage_change = derive_tul(&tul_setup(), &states[..5]);
        assert_eq!(at_stage_change.winner, Some(Side::Red));
        let meeting = derive_tul(&tul_setup(), &states);
        assert_eq!(meeting.winner, Some(Side::Red));
        assert!(!meeting.another_tul_due);
        assert!(meeting.prompts.is_empty());
    }

    #[test]
    fn two_tied_extra_tuls_still_tie_when_their_sum_has_a_winner() {
        let total = [200, 200, 200, 200, 0];
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(2, 1, [100; 5], [100; 5]),
            board(3, 1, total, total),
            board(1, 2, [100, 100, 95, 95, 100], [90, 90, 100, 100, 100]),
            board(2, 2, [95, 95, 100, 100, 100], [100, 100, 90, 90, 100]),
            board(3, 2, [195, 195, 195, 195, 0], [190, 190, 190, 190, 0]),
        ];
        let meeting = derive_tul(&tul_setup(), &states);
        assert_eq!(meeting.winner, None);
        assert!(meeting.another_tul_due);
        assert!(meeting.prompts.is_empty());
    }

    #[test]
    fn device_total_that_disagrees_is_reported_not_believed() {
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(3, 1, [98, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
        ];
        let m = derive_tul(&tul_setup(), &states);
        assert_eq!(m.attempts[0].sums[0][0], 100);
        assert_eq!(
            m.prompts,
            [Prompt::TulTotalDiffersFromDevice {
                side: Side::Red,
                judge: JudgeId::new(1).unwrap(),
                device: 98,
                computed: 100,
            }]
        );
    }

    #[test]
    fn a_power_on_frame_between_stages_does_not_split_the_attempt() {
        let mut blank = BoutState::blank(Mode::Sparring);
        blank.timer = ClockTime {
            minutes: 2,
            seconds: 0,
        };
        blank.round = 2;
        let states = [
            board(1, 1, [90; 5], [100; 5]),
            blank,
            board(2, 1, [100; 5], [100; 5]),
            board(3, 1, [190, 190, 190, 190, 0], [200, 200, 200, 200, 0]),
        ];
        assert_eq!(
            derive_tul(&tul_setup(), &states).attempts[0].sums[0],
            [190; 5]
        );
    }

    #[test]
    fn traditional_out_of_time() {
        let trad = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring);
        let at = |red, blue| {
            let mut s = board(75, 1, red, blue);
            s.mode = Mode::TraditionalSparring;
            s
        };
        assert_eq!(
            derive_tul(&trad, &[at([100; 5], [100; 5]), at([0; 5], [100; 5])]).winner,
            Some(Side::Blue)
        );
        // Blue zeroed with Red untouched on a fresh board: read from the frames (05-trad 101.831).
        assert_eq!(
            derive_tul(&trad, &[at([100; 5], [100; 5]), at([100; 5], [0; 5])]).winner,
            Some(Side::Red)
        );
        let both = derive_tul(&trad, &[at([100; 5], [100; 5]), at([0; 5], [0; 5])]);
        assert_eq!(both.winner, None);
        assert!(both.another_tul_due);
        assert_eq!(derive_tul(&trad, &[at([100; 5], [100; 5])]).winner, None);
    }

    #[test]
    fn nothing_on_the_board_is_no_attempt() {
        let m = derive_tul(&tul_setup(), &[]);
        assert!(m.attempts.is_empty());
        assert_eq!(m.winner, None);
        assert!(!m.another_tul_due);
        let m = derive_tul(&tul_setup(), &[board(0, 1, [0; 5], [0; 5])]);
        assert!(m.attempts.is_empty());
        // A result with nothing added up says nothing: the journal began there.
        let m = derive_tul(
            &tul_setup(),
            &[board(3, 1, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0])],
        );
        assert!(!m.another_tul_due);
        assert_eq!(m.winner, None);
        assert!(m.prompts.is_empty());
    }

    #[test]
    fn a_sparring_setup_has_no_tul_meeting() {
        let m = derive_tul(&one_round(), &[board(1, 1, [100; 5], [100; 5])]);
        assert!(m.attempts.is_empty());
    }

    #[test]
    fn an_open_attempt_is_not_concluded() {
        let m = derive_tul(&tul_setup(), &[board(1, 1, [100; 5], [90; 5])]);
        assert!(!m.attempts[0].concluded);
        assert_eq!(m.winner, None);
        assert!(!m.another_tul_due);
        assert_eq!(m.attempts[0].votes.red, 5, "the live count");
    }

    #[test]
    fn the_next_attempt_ends_the_wait_for_it() {
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(3, 1, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
            board(0, 2, [0; 5], [0; 5]),
        ];
        assert!(
            derive_tul(&tul_setup(), &states).another_tul_due,
            "a clear still waits"
        );
        let mut more = states.to_vec();
        more.push(board(1, 2, [100; 5], [100; 5]));
        let m = derive_tul(&tul_setup(), &more);
        assert!(!m.another_tul_due);
        assert_eq!(m.attempts.len(), 2);
        assert_eq!(m.attempts[1].number, 2);
    }

    #[test]
    fn a_clear_keeps_the_winner_until_the_next_meeting() {
        let won = [
            board(1, 1, [100; 5], [90; 5]),
            board(3, 1, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0]),
            board(0, 1, [0; 5], [0; 5]),
        ];
        assert_eq!(derive_tul(&tul_setup(), &won).winner, Some(Side::Red));
        let mut next = won.to_vec();
        next.push(board(1, 1, [100; 5], [100; 5]));
        let m = derive_tul(&tul_setup(), &next);
        assert_eq!(m.winner, None);
        assert_eq!(m.attempts.len(), 1, "the board started a new meeting");
    }

    #[test]
    fn an_attempt_number_going_back_is_a_new_meeting() {
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(3, 1, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
            board(1, 2, [100; 5], [90; 5]),
            board(3, 2, [100, 100, 100, 100, 0], [90, 90, 90, 90, 0]),
            board(1, 1, [100; 5], [100; 5]),
        ];
        assert_eq!(derive_tul(&tul_setup(), &states).attempts.len(), 1);
    }

    #[test]
    fn stage_one_again_forgets_the_second_stage_of_the_attempt() {
        let states = [
            board(1, 1, [100; 5], [100; 5]),
            board(2, 1, [100; 5], [50; 5]),
            board(0, 1, [0; 5], [0; 5]),
            board(1, 1, [100; 5], [100; 5]),
        ];
        let m = derive_tul(&tul_setup(), &states);
        assert_eq!(m.attempts.len(), 1);
        assert_eq!(m.attempts[0].performances.len(), 1);
    }

    #[test]
    fn team_tul_does_not_compare_cells_nobody_pressed() {
        // 06-team 319.764: judges 4 and 5 read 98 in the result frame. Hardware item H11.
        let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamTul);
        let at = |seconds, red, blue| {
            let mut s = board(seconds, 1, red, blue);
            s.mode = Mode::TeamTul;
            s
        };
        let states = [
            at(1, [100, 94, 100, 100, 100], [100; 5]),
            at(3, [100, 94, 100, 98, 98], [100, 100, 100, 98, 98]),
        ];
        let m = derive_tul(&setup, &states);
        assert_eq!(m.attempts[0].sums[0], [100, 94, 100, 100, 100]);
        assert_eq!(m.attempts[0].sums[1], [100; 5]);
        assert!(m.attempts[0].concluded);
        assert!(m.prompts.is_empty(), "{:?}", m.prompts);
    }

    fn trad_at(seconds: u8, attempt: u8, red: [u8; 5], blue: [u8; 5]) -> BoutState {
        let mut s = board(seconds, attempt, red, blue);
        s.mode = Mode::TraditionalSparring;
        s
    }

    fn trad_setup() -> BoutSetup {
        BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring)
    }

    #[test]
    fn a_zero_board_at_zero_seconds_says_nothing() {
        // 05-trad 196.011, 198.202, 250.602: the device passes through it between boards.
        let live = trad_at(30, 1, [100; 5], [100; 5]);
        let zeros = trad_at(0, 1, [0; 5], [0; 5]);
        let m = derive_tul(&trad_setup(), &[live.clone(), zeros.clone()]);
        assert!(!m.another_tul_due);
        assert_eq!(m.winner, None);

        let zeroed = trad_at(0, 1, [100; 5], [0; 5]);
        let m = derive_tul(&trad_setup(), &[live, zeros.clone(), zeroed.clone(), zeros]);
        assert_eq!(m.winner, Some(Side::Red));
        assert!(!m.another_tul_due);
        assert!(m.attempts[0].concluded);
    }

    #[test]
    fn a_decided_traditional_board_can_still_tie() {
        // 05-trad 251.386 to 338.527: Blue's board went to zero, then Red's run ran out as well.
        let states = [
            trad_at(30, 1, [100; 5], [100; 5]),
            trad_at(0, 1, [100; 5], [0; 5]),
            trad_at(40, 1, [100; 5], [0; 5]),
            trad_at(75, 1, [0; 5], [0; 5]),
        ];
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.attempts.len(), 1);
        assert_eq!(m.winner, None);
        assert!(m.another_tul_due);
    }

    #[test]
    fn a_fresh_board_holds_the_result_until_a_run_starts_on_it() {
        // 05-trad 198.314 to 218.3.
        let decided = [
            trad_at(30, 1, [100; 5], [100; 5]),
            trad_at(0, 1, [100; 5], [0; 5]),
            trad_at(0, 1, [0; 5], [0; 5]),
            trad_at(0, 1, [100; 5], [100; 5]),
        ];
        assert_eq!(derive_tul(&trad_setup(), &decided).winner, Some(Side::Red));
        let mut next = decided.to_vec();
        next.push(trad_at(1, 1, [100; 5], [100; 5]));
        let m = derive_tul(&trad_setup(), &next);
        assert_eq!(m.winner, None);
        assert_eq!(m.attempts.len(), 1, "a new meeting on the same number");
    }

    #[test]
    fn a_tied_traditional_attempt_counts_alone_after_it() {
        let states = [
            trad_at(30, 1, [100; 5], [100; 5]),
            trad_at(75, 1, [0; 5], [100; 5]),
            trad_at(75, 1, [0; 5], [0; 5]),
            trad_at(0, 2, [100; 5], [100; 5]),
            trad_at(30, 2, [100; 5], [100; 5]),
            trad_at(75, 2, [100; 5], [0; 5]),
        ];
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.attempts.len(), 2);
        assert!(m.attempts[0].concluded);
        assert_eq!(m.attempts[0].sums, [[0; 5]; 2]);
        assert_eq!(m.attempts[1].votes.red, 5);
        assert_eq!(m.winner, Some(Side::Red));
    }

    #[test]
    fn a_traditional_board_with_cards_waits_for_the_operator() {
        let states = [
            trad_at(30, 1, [100; 5], [100; 5]),
            trad_at(61, 1, [100; 5], [90; 5]),
        ];
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.winner, None);
        assert!(!m.another_tul_due);
        assert!(!m.attempts[0].concluded);
    }

    #[test]
    fn a_zero_side_never_seen_otherwise_is_no_loss() {
        // 06-team 0.017 opens on 0:75, all zero.
        let m = derive_tul(&trad_setup(), &[trad_at(75, 1, [0; 5], [0; 5])]);
        assert!(!m.another_tul_due);
        assert_eq!(m.winner, None);
    }

    #[test]
    fn the_attempt_result_is_the_engines_comparison() {
        let cards = |red, blue| TulCards { red, blue };
        assert_eq!(tul_attempt_result(&[]), None);
        assert_eq!(
            tul_attempt_result(&[cards([100; 5], [90; 5]), cards([50; 5], [100; 5])]),
            Some(Side::Blue)
        );
        assert_eq!(
            tul_attempt_result(&[cards([100; 5], [100; 5])]),
            decide_tul(&[100; 5], &[100; 5])
        );
    }

    // ---- a traditional bout of two valid runs ----

    impl Journal {
        fn run_for(&mut self, seconds: u64) {
            let out = self
                .engine
                .advance(Ticks(self.engine.now().0 + seconds * TICKS_PER_SECOND));
            self.record(out);
        }

        /// A 0.5 deduction from `performer` on `judge`'s card.
        fn deduct(&mut self, judge: u8, performer: Side) {
            let out = self.engine.apply(Input::Judge {
                judge: JudgeId::new(judge).unwrap(),
                button: JudgeButton::Tul {
                    performer,
                    button: TulButton::B1,
                },
            });
            self.record(out);
        }

        /// One team's run: `Start`, the deductions, `seconds` on the stopwatch, `Stop`.
        fn perform(&mut self, seconds: u64, judges: &[u8], performer: Side) {
            self.press(TkButton::Start);
            judges.iter().for_each(|j| self.deduct(*j, performer));
            self.run_for(seconds);
            self.press(TkButton::Stop);
        }

        /// `derive_tul` over the engine's states says what the engine says.
        fn assert_meeting_agrees(&self) -> TulMeeting {
            let m = derive_tul(self.engine.setup(), &self.states);
            assert_eq!(m.winner, self.engine.outcome().map(|o| o.winner));
            assert_eq!(
                m.another_tul_due,
                self.engine.phase() == Phase::Awaiting(Awaiting::AnotherTul)
            );
            m
        }
    }

    #[test]
    fn two_valid_runs_are_decided_by_the_votes_on_the_engines_states() {
        for (red_cards, blue_cards, winner) in [
            (&[4][..], &[1, 2, 3][..], Side::Red),
            (&[1, 2][..], &[][..], Side::Blue),
        ] {
            let mut j = Journal::new(trad_setup());
            j.perform(65, red_cards, Side::Red);
            // Red alone has run: nothing is decided.
            let m = j.assert_meeting_agrees();
            assert_eq!(m.winner, None);
            assert!(!m.attempts[0].concluded);
            j.perform(65, blue_cards, Side::Blue);
            assert_eq!(j.engine.phase(), Phase::Finished);
            assert_eq!(j.engine.state().timer, ClockTime::ZERO, "the stop shape");
            let m = j.assert_meeting_agrees();
            assert_eq!(m.winner, Some(winner));
            assert!(m.prompts.is_empty(), "{:?}", m.prompts);
            assert_eq!(m.attempts.len(), 1);
            assert_eq!(m.attempts[0].votes, j.engine.state().votes);
            // A new bout keeps the result until a run starts on the fresh board.
            j.press(TkButton::Stop);
            assert_eq!(derive_tul(&trad_setup(), &j.states).winner, Some(winner));
            j.press(TkButton::Start);
            j.run_for(1);
            assert_eq!(derive_tul(&trad_setup(), &j.states).winner, None);
        }
    }

    #[test]
    fn a_pause_in_the_second_run_is_not_its_end_at_any_time() {
        for seconds in [30, 60, 65, 74] {
            let mut j = Journal::new(trad_setup());
            j.perform(65, &[4], Side::Red);
            j.press(TkButton::Start);
            (1..=3).for_each(|judge| j.deduct(judge, Side::Blue));
            j.run_for(seconds);
            j.press(TkButton::Pause);
            assert!(matches!(j.engine.phase(), Phase::Paused { .. }));
            let m = j.assert_meeting_agrees();
            assert_eq!(m.winner, None, "paused at {seconds}");
            assert!(!m.attempts[0].concluded);
            j.press(TkButton::Start);
            j.run_for(65u64.saturating_sub(seconds));
            j.press(TkButton::Stop);
            assert_eq!(j.engine.phase(), Phase::Finished);
            j.assert_meeting_agrees();
        }
    }

    #[test]
    fn a_tie_on_the_votes_of_two_valid_runs_asks_for_another_attempt() {
        let mut j = Journal::new(trad_setup());
        // 0-4-1, as in `champ-rachok`'s conformance test.
        j.perform(65, &[1], Side::Red);
        j.perform(65, &[], Side::Blue);
        assert_eq!(j.engine.state().votes, v(0, 4, 1));
        let m = j.assert_meeting_agrees();
        assert!(m.another_tul_due);
        assert!(m.attempts[0].concluded);
        // The board for the next attempt still waits for it.
        j.press(TkButton::Start);
        assert_eq!(j.engine.phase(), Phase::Ready);
        assert!(derive_tul(&trad_setup(), &j.states).another_tul_due);
        // The redo decides alone.
        j.perform(65, &[4], Side::Red);
        j.perform(65, &[1, 2, 3], Side::Blue);
        let m = j.assert_meeting_agrees();
        assert_eq!(m.winner, Some(Side::Red));
        assert_eq!(m.attempts.len(), 2);
        assert_eq!(m.attempts[1].number, 2);
    }

    #[test]
    fn a_clear_after_reds_run_starts_the_runs_over() {
        // `Stop` in Ready clears back to Red's run (`traditional::clear`); Red performs again.
        let mut j = Journal::new(trad_setup());
        j.perform(65, &[1, 2, 3], Side::Red);
        j.press(TkButton::Stop);
        assert_eq!(j.engine.state().red.points, [100; 5]);
        j.perform(65, &[4], Side::Red);
        let m = j.assert_meeting_agrees();
        assert_eq!(m.winner, None, "Red's second run is not Blue's");
        assert!(!m.attempts[0].concluded);
        j.perform(65, &[1, 2, 3], Side::Blue);
        let m = j.assert_meeting_agrees();
        assert_eq!(m.winner, Some(Side::Red));
    }

    #[test]
    fn a_red_run_with_nothing_taken_holds_the_winner() {
        // A clear after it would not be seen, so the second run may be Red's again.
        let mut j = Journal::new(trad_setup());
        j.perform(65, &[], Side::Red);
        j.perform(65, &[1, 2, 3], Side::Blue);
        assert_eq!(j.engine.outcome().map(|o| o.winner), Some(Side::Red));
        let m = derive_tul(&trad_setup(), &j.states);
        assert!(m.attempts[0].concluded);
        assert_eq!(m.winner, None);
        assert!(!m.another_tul_due);
        assert_eq!(
            m.prompts,
            vec![Prompt::TraditionalWinnerHeld { winner: Side::Red }]
        );
    }

    /// A traditional frame as the tracker reads it, with the device's live votes.
    fn trad_frame(
        seconds: u8,
        attempt: u8,
        running: bool,
        red: [u8; 5],
        blue: [u8; 5],
    ) -> BoutState {
        let mut s = trad_at(seconds, attempt, red, blue);
        s.flags.main_timer_running = running;
        s.votes = tul_votes(&red.map(u16::from), &blue.map(u16::from));
        s
    }

    /// The cleared board the device shows before a run (05-trad 198.202): 0:00, 100 on every card,
    /// votes 0-0-0.
    fn trad_cleared(attempt: u8) -> BoutState {
        trad_at(0, attempt, [100; 5], [100; 5])
    }

    /// A run as the frames of 05-trad show one, up to 1:05: `Start` shows 0:00, stopped, and an
    /// untouched board with the idle votes until the first tick (22.526 to 23.677, 184.0), then the
    /// clock counts from 0:01.
    fn tracker_running(attempt: u8, cards: ([u8; 5], [u8; 5])) -> Vec<BoutState> {
        let (red, blue) = cards;
        let mut start = trad_frame(0, attempt, false, red, blue);
        if red == [100; 5] && blue == [100; 5] {
            start.votes = NO_VOTES;
        }
        let mut frames = vec![start];
        frames.extend([1, 30, 65].map(|s| trad_frame(s, attempt, true, red, blue)));
        frames
    }

    /// The same run ended by `Stop`: the clock back to 0:00 through an all-zero board, the cards
    /// standing (196.011, 250.602). The board of a stop in time is `TRADITIONAL_STOP_SHAPE`'s
    /// open question: 05-trad has only stops out of time.
    fn tracker_run(attempt: u8, cards: ([u8; 5], [u8; 5])) -> Vec<BoutState> {
        let mut frames = tracker_running(attempt, cards);
        frames.push(trad_at(0, attempt, [0; 5], [0; 5]));
        frames.push(trad_frame(0, attempt, false, cards.0, cards.1));
        frames
    }

    #[test]
    fn two_valid_runs_are_decided_by_the_votes_on_the_trackers_states() {
        let red_down = [98, 98, 98, 100, 100];
        let mut states = vec![trad_cleared(1)];
        states.extend(tracker_run(1, (red_down, [100; 5])));
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.winner, None, "red alone has run");
        assert!(!m.another_tul_due);
        states.extend(tracker_run(1, (red_down, [100; 5])));
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.winner, Some(Side::Blue));
        assert_eq!(m.attempts.len(), 1);
        assert_eq!(m.attempts[0].votes, v(0, 2, 3));
    }

    #[test]
    fn a_standing_clock_is_a_pause_on_the_trackers_states() {
        let red_down = [98, 98, 98, 100, 100];
        let mut states = vec![trad_cleared(1)];
        states.extend(tracker_run(1, (red_down, [100; 5])));
        states.extend(tracker_running(1, (red_down, [100; 5])));
        states.push(trad_frame(65, 1, false, red_down, [100; 5]));
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.winner, None);
        assert!(!m.attempts[0].concluded);
        // The clock moves on and the stop ends the run.
        states.push(trad_frame(66, 1, true, red_down, [100; 5]));
        states.push(trad_at(0, 1, [0; 5], [0; 5]));
        states.push(trad_frame(0, 1, false, red_down, [100; 5]));
        assert_eq!(derive_tul(&trad_setup(), &states).winner, Some(Side::Blue));
    }

    #[test]
    fn a_tie_on_the_votes_then_a_redo_on_the_trackers_states() {
        let one_down = [98, 100, 100, 100, 100];
        let mut states = vec![trad_cleared(1)];
        states.extend(tracker_run(1, (one_down, [100; 5])));
        states.extend(tracker_run(1, (one_down, [100; 5])));
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.attempts[0].votes, v(0, 4, 1));
        assert_eq!(m.winner, None);
        assert!(m.another_tul_due);
        // The tracker numbers the next attempt 2, as the engine does.
        states.push(trad_at(0, 1, [0; 5], [0; 5]));
        states.push(trad_cleared(2));
        assert!(derive_tul(&trad_setup(), &states).another_tul_due);
        let red_down = [100, 100, 100, 98, 100];
        states.extend(tracker_run(2, (red_down, [100; 5])));
        let m = derive_tul(&trad_setup(), &states);
        assert!(!m.another_tul_due, "the redo has begun");
        states.extend(tracker_run(2, (red_down, [98, 98, 98, 100, 100])));
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.winner, Some(Side::Red));
        assert_eq!(m.attempts.len(), 2);
        assert_eq!(m.attempts[1].votes, v(3, 1, 1));
    }

    #[test]
    fn an_unmarked_red_run_holds_the_winner_on_the_trackers_states() {
        let mut states = vec![trad_cleared(1)];
        states.extend(tracker_run(1, ([100; 5], [100; 5])));
        states.extend(tracker_run(1, ([100; 5], [98; 5])));
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.winner, None);
        assert_eq!(
            m.prompts,
            vec![Prompt::TraditionalWinnerHeld { winner: Side::Red }]
        );
    }

    #[test]
    fn an_abort_in_blues_run_after_a_minute_is_not_its_end() {
        let mut j = Journal::new(trad_setup());
        j.perform(65, &[4], Side::Red);
        j.press(TkButton::Start);
        (1..=3).for_each(|judge| j.deduct(judge, Side::Blue));
        j.run_for(62);
        j.press(TkButton::RoundAbort);
        assert_eq!(j.engine.phase(), Phase::Ready);
        let m = j.assert_meeting_agrees();
        assert_eq!(m.winner, None);
        assert!(!m.attempts[0].concluded);
        assert_eq!(m.runs_ended, 1);
        // Blue runs again and its stop decides.
        j.perform(65, &[], Side::Blue);
        assert_eq!(j.engine.phase(), Phase::Finished);
        let m = j.assert_meeting_agrees();
        assert_eq!(m.winner, Some(Side::Red));
        assert_eq!(m.runs_ended, 2);
    }

    #[test]
    fn an_abort_in_reds_run_after_a_minute_forgets_that_run() {
        let mut j = Journal::new(trad_setup());
        j.press(TkButton::Start);
        j.deduct(4, Side::Red);
        j.run_for(62);
        j.press(TkButton::RoundAbort);
        let m = j.assert_meeting_agrees();
        assert_eq!(m.runs_ended, 0);
        // Red again: one run, Blue has not run.
        j.perform(65, &[], Side::Red);
        let m = j.assert_meeting_agrees();
        assert_eq!(m.winner, None, "Red's repeat is not Blue's run");
        assert_eq!(m.runs_ended, 1);
        j.perform(65, &[1, 2, 3], Side::Blue);
        let m = j.assert_meeting_agrees();
        assert_eq!(m.winner, Some(Side::Red));
    }

    /// Red's run, then Blue's, each stopped in `shape`, with Red down on judges 1 to 3.
    fn two_runs_in(shape: TraditionalStopShape) -> Vec<BoutState> {
        let red_down = [98, 98, 98, 100, 100];
        let stopped = traditional::stopped_clock(shape, ClockTime::from_seconds(65));
        let mut states = vec![trad_cleared(1)];
        for _ in 0..2 {
            states.extend(tracker_running(1, (red_down, [100; 5])));
            if shape == TraditionalStopShape::ClockToZero {
                states.push(trad_at(0, 1, [0; 5], [0; 5]));
            }
            let mut stop = trad_frame(0, 1, false, red_down, [100; 5]);
            stop.timer = stopped;
            states.push(stop);
        }
        states
    }

    #[test]
    fn each_stop_shape_is_read_as_its_own_end_and_never_as_the_other() {
        use crate::guesses::TraditionalStopShape::{ClockToZero, KeepsSeconds};
        for shape in [ClockToZero, KeepsSeconds] {
            let own = traditional_attempts(two_runs_in(shape).iter(), shape);
            assert!(own.attempts[0].concluded, "{shape:?}");
            assert_eq!(own.runs_ended, 2);
            assert!(!own.held);
            let other = traditional_attempts(two_runs_in(shape.other()).iter(), shape);
            assert!(
                !other.attempts[0].concluded,
                "{shape:?} reads no end in the other"
            );
        }
        assert_eq!(
            derive_tul(&trad_setup(), &two_runs_in(TRADITIONAL_STOP_SHAPE)).winner,
            Some(Side::Blue)
        );
    }

    #[test]
    fn a_start_right_after_an_abort_is_no_stop_on_the_trackers_states() {
        // The tracker still reads the aborted clock running when the `Start` shows 0:00, stopped; no
        // all-zero board comes between, so the run did not end.
        let red_down = [98, 98, 98, 100, 100];
        let mut states = vec![trad_cleared(1)];
        states.extend([1, 30, 62].map(|s| trad_frame(s, 1, true, red_down, [100; 5])));
        states.push(trad_frame(0, 1, false, red_down, [100; 5]));
        states.extend(tracker_run(1, (red_down, [100; 5])));
        let m = derive_tul(&trad_setup(), &states);
        assert_eq!(m.runs_ended, 1, "Red's repeat alone");
        assert_eq!(m.winner, None);
        assert!(!m.attempts[0].concluded);
    }
}
