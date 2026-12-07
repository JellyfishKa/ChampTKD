//! The bout state machine: phases, `apply` dispatch and the operator controls.

use serde::{Deserialize, Serialize};

use crate::decision;
use crate::guesses::{
    EXTRA_TIMERS_IN_BREAK, ROUND_START_CUE, START_AFTER_FINISH_RESETS, START_SKIPS_BREAK,
    TECH_PAUSE_SECONDS,
};
use crate::input::{IgnoreReason, Input, OperatorInput, Output, TkButton};
use crate::penalties;
use crate::rule_timers::{RuleClock, RuleTimerKind};
use crate::rules::TulCards;
use crate::scoring;
use crate::setup::{
    BoutSetup, RoundPreset, RuleSet, SetupError, BREAK_SECONDS_FULL, BREAK_SECONDS_HALF,
    EXTRA_ROUND_SECONDS, EXTRA_TIMER_PRESETS, MAX_MISSING_MEMBERS, MAX_POINTS, ROUND_PRESETS,
    TEAM_EXTRA_BOUT_SECONDS, TEAM_ROUND_PRESETS,
};
use crate::team::{self, FightResult, TEAM_EXTRA_BOUT_ROUND};
use crate::timer;
use crate::traditional::{self, TRADITIONAL_MAX_SECONDS};
use crate::tul::{self, TulPerformance, TulRun, TUL_START_TENTHS};
use crate::types::{
    BoutState, ClockTime, JudgeId, Mode, RoundKind, Side, SoundCue, Ticks, JUDGE_COUNT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtraTimerKind {
    Doctor,
    Equipment,
    TechPause,
    Rule(RuleTimerKind, Side),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PauseCause {
    Button,
    Extra(ExtraTimerKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Resume {
    Round,
    Break,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Awaiting {
    ExtraRound,
    FirstTechnical,
    AnotherTul,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Setup,
    Ready,
    Running,
    Paused {
        cause: PauseCause,
        resume_to: Resume,
    },
    Break,
    Awaiting(Awaiting),
    Finished,
}

/// 09-judging-rules 2.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WinBy {
    Votes,
    ExtraRound,
    FirstTechnical,
    Warnings,
    PenaltySum,
    Disqualification,
    NoShow,
    EquipmentNotReplaced,
    CoachNotReplaced,
    MedicalTimeExceeded,
    CannotContinueOpponentAtFault,
    CannotContinueOwnFault,
    BothInjuredOnPoints,
    RefusedOfficials,
    ProtestDecision,
    MatchScore,
    Operator,
}

impl WinBy {
    /// The grounds the chair or the operator records by hand: the engine cannot see them (the
    /// rule timers only prompt) or has no button for them. A decision the engine reaches itself
    /// (votes, warnings, first technical, match score) cannot be declared.
    pub fn is_operator_declared(self) -> bool {
        match self {
            WinBy::Disqualification
            | WinBy::NoShow
            | WinBy::EquipmentNotReplaced
            | WinBy::CoachNotReplaced
            | WinBy::MedicalTimeExceeded
            | WinBy::CannotContinueOpponentAtFault
            | WinBy::CannotContinueOwnFault
            | WinBy::BothInjuredOnPoints
            | WinBy::RefusedOfficials
            | WinBy::ProtestDecision
            | WinBy::Operator => true,
            WinBy::Votes
            | WinBy::ExtraRound
            | WinBy::FirstTechnical
            | WinBy::Warnings
            | WinBy::PenaltySum
            | WinBy::MatchScore => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub winner: Side,
    pub by: WinBy,
}

/// A correction typed in by the operator in manual mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Edit {
    Timer(ClockTime),
    /// A judge's cell. In the tul-like modes the value is in tenths.
    Points {
        side: Side,
        judge: JudgeId,
        value: u8,
    },
    Remarks {
        side: Side,
        value: u8,
    },
    Warnings {
        side: Side,
        value: u8,
    },
    Round(u8),
    DeclareWinner {
        winner: Side,
        by: WinBy,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum EditError {
    #[error("the bout is finished")]
    Finished,
    #[error("{0} is above the limit of a score cell")]
    PointsAboveCap(u8),
    #[error("round {0} is not in this bout")]
    RoundOutOfRange(u8),
    #[error("the timer is longer than the round")]
    TimerAboveRoundLength(ClockTime),
    #[error("{0:?} has 60 seconds or more")]
    TimerNotNormalised(ClockTime),
    #[error("these penalties would end the bout; use the handset button")]
    PenaltiesWouldEndBout,
    #[error("{0:?} is not a ground the operator declares")]
    NotDeclarable(WinBy),
    #[error("judge 5's cell shows the match tally")]
    CellShowsTally,
    #[error("the fight on the board is closed and in the tally")]
    FightClosed,
    #[error("the timer of tul and team tul shows the stage")]
    TimerIsTheStage,
}

/// The highest performance number an operator may set in the tul-like modes (tie-breaks go past
/// `tuls_per_meeting`, ruling T13b).
const TUL_ROUND_LIMIT: u8 = 99;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Engine {
    pub(crate) setup: BoutSetup,
    pub(crate) state: BoutState,
    pub(crate) phase: Phase,
    pub(crate) now: Ticks,
    /// Ticks into the running timer's current second, 0..100 (ruling T3a).
    pub(crate) sub_second: u8,
    pub(crate) extra: Option<(ExtraTimerKind, u16)>,
    pub(crate) rule_clock: RuleClock,
    pub(crate) outcome: Option<Outcome>,
    pub(crate) round_seconds_current: u16,
    /// Ticks since the round number last changed in the wait for a first-technical round.
    pub(crate) round_toggle_ticks: u64,
    /// The board still shows the start-of-bout round number: the next fresh `Start` makes round 1.
    pub(crate) idle_round: bool,
    /// `Sound(Stop)` has gone out for this bout: another `Stop` clears the finished board.
    pub(crate) stop_sounded: bool,
    /// Seconds left of the break; the board shows 0:00 throughout it.
    pub(crate) break_left: u16,
    /// Ticks until the board zeroes by itself in the wait for the extra round.
    pub(crate) extra_round_zero_ticks: Option<u64>,
    /// Ticks until a first-technical press clears itself, [Red, Blue] by judge; 0 is no press.
    pub(crate) first_technical_windows: [[u64; JUDGE_COUNT]; 2],
    /// Some exactly in the tul-like modes.
    pub(crate) tul: Option<TulRun>,
    /// Finished fights of a team match, in order: the extra bout when it was held, then the first
    /// technical action when it decided the match.
    pub(crate) fights: Vec<FightResult>,
}

impl Engine {
    pub fn new(setup: BoutSetup) -> Result<Engine, SetupError> {
        setup.validate()?;
        let mut engine = Engine {
            state: BoutState::blank(setup.mode),
            phase: Phase::Setup,
            now: Ticks(0),
            sub_second: 0,
            extra: None,
            rule_clock: RuleClock::new(),
            outcome: None,
            round_seconds_current: setup.round_seconds,
            round_toggle_ticks: 0,
            idle_round: false,
            stop_sounded: false,
            break_left: 0,
            extra_round_zero_ticks: None,
            first_technical_windows: [[0; JUDGE_COUNT]; 2],
            tul: None,
            fights: Vec::new(),
            setup,
        };
        engine.new_bout();
        Ok(engine)
    }

    pub fn setup(&self) -> &BoutSetup {
        &self.setup
    }

    pub fn state(&self) -> &BoutState {
        &self.state
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.outcome
    }

    pub fn now(&self) -> Ticks {
        self.now
    }

    pub fn extra_timer(&self) -> Option<(ExtraTimerKind, u16)> {
        self.extra
    }

    pub fn tul(&self) -> Option<&TulRun> {
        self.tul.as_ref()
    }

    /// Seconds left of the break; the board shows 0:00 throughout it.
    pub fn break_remaining(&self) -> u16 {
        self.break_left
    }

    /// Emits one `StateChanged` when the input changed `state`, none otherwise. A traditional stop by a
    /// press emits the all-zero board it passes through first (`traditional::passing_board`).
    pub fn apply(&mut self, input: Input) -> Vec<Output> {
        let before = self.state.clone();
        let mut out = Vec::new();
        let result = match &input {
            Input::Judge { judge, button } => scoring::on_judge(self, *judge, button, &mut out),
            Input::Timekeeper(button) => self.on_timekeeper(*button, &mut out),
            Input::Operator(OperatorInput::RuleTimer { kind, side }) => {
                self.start_rule_timer(*kind, *side)
            }
            Input::Operator(OperatorInput::DisqualifyFighter { side }) => {
                penalties::disqualify_fighter(self, *side, &mut out)
            }
            Input::Penalty { side, kind, cancel } => {
                penalties::on_panel(self, *side, *kind, *cancel, &mut out)
            }
        };
        if let Err(reason) = result {
            out.push(Output::Ignored { input, reason });
        }
        self.note_stop_cue(&out);
        if self.state != before {
            out.push(Output::StateChanged(self.state.clone()));
        }
        out
    }

    /// Processes ticks `now + 1..=until` one by one; `until <= now` does nothing.
    /// Fast-forwards in O(1) when the engine is quiescent, and bounds active stepping to prevent
    /// CPU freezes if the host wall clock jumps forward by hours or years.
    pub fn advance(&mut self, until: Ticks) -> Vec<Output> {
        /// 10 minutes of ticks (at 100 Hz) — longer than any bout, break, or extra timer.
        const MAX_STEP_TICKS: u64 = 60_000;
        let mut out = Vec::new();
        let mut stepped = 0u64;
        while self.now < until {
            if timer::is_quiescent(self) || stepped >= MAX_STEP_TICKS {
                self.now = until;
                break;
            }
            let before = self.state.clone();
            timer::tick(self, &mut out);
            stepped += 1;
            if self.state != before {
                out.push(Output::StateChanged(self.state.clone()));
            }
        }
        self.note_stop_cue(&out);
        out
    }

    /// An operator's correction (manual mode). A finished bout refuses every edit but a typed score
    /// of a traditional team out of time, which decides the bout again, silently; an edit that fails
    /// its check changes nothing. Emits one `StateChanged` when the board changed. `DeclareWinner`
    /// leaves the votes as they are.
    pub fn edit(&mut self, edit: Edit) -> Result<Vec<Output>, EditError> {
        let redecides = traditional::redecides_on_typed_score(self, edit);
        if (self.phase == Phase::Finished && !redecides)
            || traditional::refuses_valid_side_in_the_wait(self, edit)
        {
            return Err(EditError::Finished);
        }
        self.check_edit(edit)?;
        let before = self.state.clone();
        let mut out = Vec::new();
        match edit {
            Edit::Timer(time) if self.state.flags.in_break => {
                // The board shows 0:00 throughout a break; what is typed is what is left of it.
                self.break_left = time.total_seconds();
                self.sub_second = 0;
            }
            Edit::Timer(time) => {
                self.state.timer = time;
                self.sub_second = 0;
                if self.phase == Phase::Running && self.countdown_is_out() {
                    timer::end_round(self, &mut out);
                }
            }
            Edit::Points { side, judge, value } => {
                self.state.side_mut(side).points[judge.index()] = value;
                // A typed cell is the operator's word: it holds no window.
                self.first_technical_windows[side.index()][judge.index()] = 0;
                if let Some(run) = self.tul.as_mut() {
                    run.current.lift_time_zero(side);
                    // A typed tul score replaces whatever the presses made of it (spec 5).
                    let score = &mut run.current.scores[side.index()][judge.index()];
                    score.presses = [[0; 3]; 2];
                    score.restored_deduction = TUL_START_TENTHS.saturating_sub(value);
                    tul::votes_follow_the_board(self);
                }
            }
            Edit::Remarks { side, value } => self.state.side_mut(side).remarks = value,
            Edit::Warnings { side, value } => self.state.side_mut(side).warnings = value,
            Edit::Round(round) => {
                self.state.round = round;
                self.idle_round = false;
                if let Some(run) = self.tul.as_mut() {
                    run.current.number = round;
                }
            }
            Edit::DeclareWinner { winner, by } => {
                self.clear_extra_timer();
                self.state.flags.main_timer_running = false;
                self.state.flags.in_break = false;
                self.phase = Phase::Finished;
                self.outcome = Some(Outcome { winner, by });
                out.push(Output::Sound(SoundCue::Stop));
            }
        }
        if !matches!(edit, Edit::Timer(_) | Edit::DeclareWinner { .. }) {
            decision::after_scoring_change(self);
            if matches!(edit, Edit::Points { .. }) {
                decision::check_first_technical(self, &mut out);
            }
            decision::recheck_after_the_horn(self);
        }
        if redecides {
            tul::conclude_on_sums(self);
        }
        self.note_stop_cue(&out);
        if self.state != before {
            out.push(Output::StateChanged(self.state.clone()));
        }
        Ok(out)
    }

    fn check_edit(&self, edit: Edit) -> Result<(), EditError> {
        if matches!(
            edit,
            Edit::Points { .. } | Edit::Remarks { .. } | Edit::Warnings { .. }
        ) && team::refuses_score(&self.state)
        {
            return Err(EditError::FightClosed);
        }
        match edit {
            // `is_last_stage` reads the stage from this clock: a typed time would move it.
            Edit::Timer(_) if matches!(self.state.mode, Mode::Tul | Mode::TeamTul) => {
                return Err(EditError::TimerIsTheStage);
            }
            Edit::Points { judge, .. }
                if self.state.mode == Mode::TeamSparring
                    && !decision::VOTING_JUDGES.contains(&judge) =>
            {
                return Err(EditError::CellShowsTally);
            }
            // 05-trad: the stopwatch counts in the seconds field, 0:00 to 0:75.
            Edit::Timer(time)
                if self.state.mode == Mode::TraditionalSparring && !self.state.flags.in_break =>
            {
                if time.minutes != 0 || u16::from(time.seconds) > TRADITIONAL_MAX_SECONDS {
                    return Err(EditError::TimerAboveRoundLength(time));
                }
            }
            Edit::Timer(time) => {
                if time.seconds >= 60 {
                    return Err(EditError::TimerNotNormalised(time));
                }
                let limit = if self.state.flags.in_break {
                    self.setup.break_seconds
                } else if self.state.round_kind == RoundKind::FirstTechnical {
                    // This board shows no round length.
                    return Ok(());
                } else {
                    self.round_seconds_current
                };
                if time.total_seconds() > limit {
                    return Err(EditError::TimerAboveRoundLength(time));
                }
            }
            Edit::Points { value, .. } => {
                let cap = if self.state.mode.is_tul_like() {
                    TUL_START_TENTHS
                } else {
                    MAX_POINTS
                };
                if value > cap {
                    return Err(EditError::PointsAboveCap(value));
                }
            }
            Edit::Remarks { side, value } => {
                self.check_penalties(value, self.state.side(side).warnings)?
            }
            Edit::Warnings { side, value } => {
                self.check_penalties(self.state.side(side).remarks, value)?
            }
            Edit::Round(round) => {
                let last = if self.state.mode.is_tul_like() {
                    TUL_ROUND_LIMIT
                } else if self.state.mode == Mode::TeamSparring {
                    TEAM_EXTRA_BOUT_ROUND
                } else {
                    self.setup.rounds
                };
                if !(1..=last).contains(&round) {
                    return Err(EditError::RoundOutOfRange(round));
                }
            }
            Edit::DeclareWinner { by, .. } => {
                if !by.is_operator_declared() {
                    return Err(EditError::NotDeclarable(by));
                }
            }
        }
        Ok(())
    }

    fn check_penalties(&self, remarks: u8, warnings: u8) -> Result<(), EditError> {
        if let Some(over) = [remarks, warnings].into_iter().find(|v| *v > MAX_POINTS) {
            return Err(EditError::PointsAboveCap(over));
        }
        if penalties::penalty_disqualifies(self.setup.rules, remarks, warnings) {
            return Err(EditError::PenaltiesWouldEndBout);
        }
        Ok(())
    }

    /// Continues from a snapshot, paused until `Start`. The running fraction of a second and
    /// any active timer are not in the snapshot and are dropped. A snapshot of a concluded bout
    /// stays concluded (ruling T6c).
    pub fn restore(&mut self, state: BoutState) {
        if state.mode != self.setup.mode {
            // The snapshot wins over the setup (ruling T12d); the fights of the other mode are gone.
            self.switch_mode(state.mode);
            self.tul = None;
            self.fights.clear();
        }
        let was_running = state.flags.main_timer_running;
        // A clear of the device reads differently from the engine's idle board (`06-team` 63.439,
        // 252.040): the bout continues from the board the engine shows for it.
        let team_idle = team::is_idle_frame(&state, &self.setup);
        self.state = if team_idle { self.fresh_state() } else { state };
        self.state.show_team_tally();
        self.state.flags.main_timer_running = false;
        self.state.flags.extra_timer_running = false;
        self.idle_round = !self.state.mode.is_tul_like() && self.state == self.fresh_state();
        self.phase = if self.idle_round {
            Phase::Ready
        } else if self.state.flags.in_break {
            Phase::Paused {
                cause: PauseCause::Button,
                resume_to: Resume::Break,
            }
        } else if self.state.timer != ClockTime::ZERO {
            Phase::Paused {
                cause: PauseCause::Button,
                resume_to: Resume::Round,
            }
        } else {
            Phase::Ready
        };
        self.extra = None;
        self.rule_clock.stop();
        self.outcome = None;
        self.sub_second = 0;
        self.round_seconds_current = match self.state.round_kind {
            RoundKind::Extra => EXTRA_ROUND_SECONDS,
            RoundKind::Regular
                if self.state.mode == Mode::TeamSparring
                    && self.state.round == TEAM_EXTRA_BOUT_ROUND =>
            {
                TEAM_EXTRA_BOUT_SECONDS
            }
            RoundKind::Regular | RoundKind::FirstTechnical => self.setup.round_seconds,
        };
        self.round_toggle_ticks = 0;
        self.stop_sounded = false;
        self.extra_round_zero_ticks = None;
        // A snapshot holds no countdown: a restored break runs its whole length, or skips by `Start`.
        self.break_left = if self.state.flags.in_break {
            self.state.timer = ClockTime::ZERO;
            self.setup.break_seconds
        } else {
            0
        };
        decision::rewindow_first_technical(self);
        team::forget_later_fights(self);
        tul::rebuild_from_state(self, was_running);
        decision::conclude_restored(self, was_running);
    }

    /// Finished performances of the current attempt for a restored tul: each card as a restored
    /// deduction, numbered just below the current performance, then the board by `restore`. Outside
    /// the tul-like modes it does nothing.
    pub(crate) fn seed_tul_memory(&mut self, performances: &[TulCards]) {
        let Some(run) = self.tul.as_mut() else {
            return;
        };
        let count = u8::try_from(performances.len()).unwrap_or(u8::MAX);
        let first = run.current.number.saturating_sub(count);
        run.memory = (0..)
            .zip(performances)
            .map(|(i, cards)| {
                let mut performance = TulPerformance::new(first.saturating_add(i));
                for (side, values) in [&cards.red, &cards.blue].into_iter().enumerate() {
                    for (score, value) in performance.scores[side].iter_mut().zip(values) {
                        score.restored_deduction = TUL_START_TENTHS.saturating_sub(*value);
                    }
                }
                performance
            })
            .collect();
        self.restore(self.state.clone());
    }

    /// The start-of-bout board (ruling T3c): every new-bout path comes through here.
    pub(crate) fn fresh_state(&self) -> BoutState {
        start_of_bout_state(&self.setup)
    }

    /// `Sound(Stop)` is what `Finished` + `Stop` has to know about; firmware differs in how many
    /// presses clear the board, so nothing counts presses.
    fn note_stop_cue(&mut self, out: &[Output]) {
        if out.contains(&Output::Sound(SoundCue::Stop)) {
            self.stop_sounded = true;
        }
    }

    /// Everything of the running bout is forgotten; `setup` and `now` stay.
    pub(crate) fn new_bout(&mut self) {
        self.state = self.fresh_state();
        self.phase = Phase::Setup;
        self.idle_round = !self.setup.mode.is_tul_like();
        self.stop_sounded = false;
        self.break_left = 0;
        self.extra_round_zero_ticks = None;
        self.first_technical_windows = [[0; JUDGE_COUNT]; 2];
        self.sub_second = 0;
        self.extra = None;
        self.rule_clock = RuleClock::new();
        self.outcome = None;
        self.round_seconds_current = self.setup.round_seconds;
        self.fights.clear();
        let mode = self.setup.mode;
        self.tul = mode
            .is_tul_like()
            .then(|| TulRun::new(mode, self.setup.tuls_per_meeting));
    }

    /// Drops an extra or rule timer; what the rule timer has counted stays.
    pub(crate) fn clear_extra_timer(&mut self) {
        self.extra = None;
        self.rule_clock.stop();
        self.state.flags.extra_timer_running = false;
    }

    /// A round's countdown stands at 0:00. The clock of a tul-like mode or a first-technical round
    /// is no countdown, and its 0:00 ends nothing.
    fn countdown_is_out(&self) -> bool {
        !self.state.mode.is_tul_like()
            && self.state.round_kind != RoundKind::FirstTechnical
            && self.state.timer == ClockTime::ZERO
    }

    /// The length of the current round as shown on the board; 0:00 in tul-like modes and in a
    /// first-technical round.
    pub(crate) fn round_length(&self) -> ClockTime {
        if self.state.mode.is_tul_like() || self.state.round_kind == RoundKind::FirstTechnical {
            ClockTime::ZERO
        } else {
            ClockTime::from_seconds(self.round_seconds_current)
        }
    }

    fn on_timekeeper(
        &mut self,
        button: TkButton,
        out: &mut Vec<Output>,
    ) -> Result<(), IgnoreReason> {
        if self.state.mode.is_tul_like() {
            if let Some(result) = tul::on_timekeeper(self, button, out) {
                return result;
            }
        }
        match button {
            TkButton::Start => self.on_start(out),
            TkButton::Stop => self.on_stop(out),
            TkButton::Pause => self.on_pause(),
            TkButton::RoundAbort => self.on_round_abort(),
            TkButton::Doctor => {
                let seconds = self.setup.extra_timers.doctor_seconds;
                self.start_extra_button(ExtraTimerKind::Doctor, seconds)
            }
            TkButton::Equipment => {
                let seconds = self.setup.extra_timers.equipment_seconds;
                self.start_extra_button(ExtraTimerKind::Equipment, seconds)
            }
            TkButton::TechPause => {
                self.start_extra_button(ExtraTimerKind::TechPause, TECH_PAUSE_SECONDS)
            }
            TkButton::FirstTechnical => self.on_first_technical(),
            TkButton::F1 | TkButton::F2 | TkButton::F3 | TkButton::F4 => self.on_f_key(button),
        }
    }

    fn on_start(&mut self, out: &mut Vec<Output>) -> Result<(), IgnoreReason> {
        match self.phase {
            Phase::Setup | Phase::Ready => {
                self.begin_round(out);
                Ok(())
            }
            Phase::Awaiting(Awaiting::ExtraRound) => {
                self.extra_round_zero_ticks = None;
                decision::begin_extra_round(self, out);
                Ok(())
            }
            Phase::Awaiting(Awaiting::FirstTechnical) => {
                decision::begin_first_technical(self, out);
                Ok(())
            }
            Phase::Running | Phase::Awaiting(Awaiting::AnotherTul) => {
                Err(IgnoreReason::NotInThisPhase)
            }
            Phase::Paused { cause, resume_to } => {
                self.resume(cause, resume_to, out);
                Ok(())
            }
            Phase::Break if START_SKIPS_BREAK => {
                timer::end_break(self);
                self.begin_round(out);
                Ok(())
            }
            Phase::Break => Err(IgnoreReason::NotInThisPhase),
            Phase::Finished if START_AFTER_FINISH_RESETS => {
                self.new_bout();
                Ok(())
            }
            Phase::Finished => Err(IgnoreReason::Finished),
        }
    }

    /// A fresh `Start` of a round.
    pub(crate) fn begin_round(&mut self, out: &mut Vec<Output>) {
        if self.idle_round {
            self.state.round = 1;
            self.idle_round = false;
        }
        if self.state.timer == ClockTime::ZERO {
            self.state.timer = self.round_length();
        }
        self.state.flags.main_timer_running = true;
        self.sub_second = 0;
        self.round_toggle_ticks = 0;
        self.phase = Phase::Running;
        if let Some(cue) = ROUND_START_CUE {
            out.push(Output::Sound(cue));
        }
        // 03-sparring-1: the votes go live at the start of a round. A decided loss keeps its four.
        if !self.state.mode.is_tul_like() && self.outcome.is_none() {
            self.state.votes = decision::votes(&self.state);
        }
    }

    fn resume(&mut self, cause: PauseCause, resume_to: Resume, out: &mut Vec<Output>) {
        if let PauseCause::Extra(_) = cause {
            // The fraction belongs to the cancelled timer, not to the one that resumes.
            self.sub_second = 0;
        }
        self.extra = None;
        self.rule_clock.stop();
        self.state.flags.extra_timer_running = false;
        self.state.flags.main_timer_running = resume_to != Resume::Ready;
        self.phase = match resume_to {
            Resume::Round => Phase::Running,
            Resume::Break => Phase::Break,
            Resume::Ready => Phase::Ready,
        };
        if resume_to == Resume::Round && self.countdown_is_out() {
            timer::end_round(self, out);
        }
    }

    /// 03-sparring-5, 06-team: `Stop` ends the bout where it stands and only then clears it. The
    /// board stays, a break's flag too: a stopped break is no concluded round. Nothing was decided
    /// unless a loss by penalties already holds.
    fn on_stop(&mut self, out: &mut Vec<Output>) -> Result<(), IgnoreReason> {
        match self.phase {
            Phase::Setup => return Err(IgnoreReason::NotInThisPhase),
            Phase::Finished if self.stop_sounded => self.new_bout(),
            Phase::Finished => out.push(Output::Sound(SoundCue::Stop)),
            _ => {
                out.push(Output::Sound(SoundCue::Stop));
                self.clear_extra_timer();
                self.state.flags.main_timer_running = false;
                self.phase = Phase::Finished;
            }
        }
        Ok(())
    }

    fn on_pause(&mut self) -> Result<(), IgnoreReason> {
        let resume_to = match self.phase {
            Phase::Running => Resume::Round,
            Phase::Break => Resume::Break,
            _ => return Err(IgnoreReason::NotInThisPhase),
        };
        self.state.flags.main_timer_running = false;
        self.phase = Phase::Paused {
            cause: PauseCause::Button,
            resume_to,
        };
        Ok(())
    }

    fn on_round_abort(&mut self) -> Result<(), IgnoreReason> {
        match self.phase {
            Phase::Running if self.state.mode == Mode::TraditionalSparring => {
                traditional::abort(self);
                Ok(())
            }
            Phase::Running => {
                timer::to_ready(self);
                Ok(())
            }
            Phase::Break => {
                timer::end_break(self);
                Ok(())
            }
            _ => Err(IgnoreReason::NotInThisPhase),
        }
    }

    /// The cup regulation: straight to the first technical action from any open phase.
    fn on_first_technical(&mut self) -> Result<(), IgnoreReason> {
        if self.state.mode.is_tul_like() {
            return Err(IgnoreReason::NotInThisMode);
        }
        if self.phase == Phase::Finished {
            return Err(IgnoreReason::Finished);
        }
        if self.state.mode == Mode::TeamSparring && !team::in_extra_bout(&self.state) {
            return Err(IgnoreReason::NotInThisMode);
        }
        // The zeroing ahead would take the penalties that decided a loss off the board.
        if decision::loss_holds(self) {
            return Err(IgnoreReason::Finished);
        }
        self.clear_extra_timer();
        self.state.flags.main_timer_running = false;
        self.state.flags.in_break = false;
        self.idle_round = false;
        self.break_left = 0;
        decision::await_first_technical(self);
        Ok(())
    }

    fn start_extra_button(
        &mut self,
        kind: ExtraTimerKind,
        seconds: u16,
    ) -> Result<(), IgnoreReason> {
        if self.setup.mode.is_tul_like() {
            return Err(IgnoreReason::NotInThisMode);
        }
        // The capture's journal: these run only while the time runs, not from a pause.
        let resume_to = match self.phase {
            Phase::Running => Resume::Round,
            Phase::Break if EXTRA_TIMERS_IN_BREAK => Resume::Break,
            Phase::Paused {
                cause: PauseCause::Button,
                ..
            } => return Err(IgnoreReason::Paused),
            Phase::Paused { .. } => return Err(IgnoreReason::ExtraTimerActive),
            _ => return Err(IgnoreReason::NotInThisPhase),
        };
        self.begin_extra(kind, seconds, resume_to);
        Ok(())
    }

    fn start_rule_timer(&mut self, kind: RuleTimerKind, side: Side) -> Result<(), IgnoreReason> {
        let resume_to = match self.phase {
            Phase::Setup | Phase::Ready => Resume::Ready,
            Phase::Running => Resume::Round,
            Phase::Break => Resume::Break,
            Phase::Paused {
                cause: PauseCause::Button,
                resume_to,
            } => resume_to,
            _ => return Err(IgnoreReason::NotInThisPhase),
        };
        let seconds = self.rule_clock.start(kind, side)?;
        self.begin_extra(ExtraTimerKind::Rule(kind, side), seconds, resume_to);
        Ok(())
    }

    fn begin_extra(&mut self, kind: ExtraTimerKind, seconds: u16, resume_to: Resume) {
        self.extra = Some((kind, seconds));
        self.sub_second = 0;
        self.state.flags.main_timer_running = false;
        self.state.flags.extra_timer_running = true;
        self.phase = Phase::Paused {
            cause: PauseCause::Extra(kind),
            resume_to,
        };
    }

    /// F keys change the engine's own setup (ruling T3d); `validate()` holds after each one.
    fn on_f_key(&mut self, button: TkButton) -> Result<(), IgnoreReason> {
        if self.phase != Phase::Setup {
            // К26 п. 3: the device's +15 keys, cancelled since 01.03.2026 and never implemented.
            let cancelled = self.state.mode == Mode::TeamSparring
                && matches!(button, TkButton::F1 | TkButton::F4);
            return Err(if cancelled {
                IgnoreReason::CancelledByRules
            } else {
                IgnoreReason::NotInThisPhase
            });
        }
        match button {
            TkButton::F1 => self.next_round_preset(),
            TkButton::F2 => self.next_mode(),
            TkButton::F3 => {
                self.setup.extra_timers = next_after(&EXTRA_TIMER_PRESETS, self.setup.extra_timers);
            }
            _ => self.toggle_break()?,
        }
        self.new_bout();
        Ok(())
    }

    fn next_round_preset(&mut self) {
        let presets: &[_] = if self.setup.mode == Mode::TeamSparring {
            &TEAM_ROUND_PRESETS
        } else {
            &ROUND_PRESETS
        };
        let current = RoundPreset {
            seconds: self.setup.round_seconds,
            rounds: self.setup.rounds,
        };
        self.set_round_preset(next_after(presets, current));
    }

    fn set_round_preset(&mut self, preset: RoundPreset) {
        self.setup.round_seconds = preset.seconds;
        self.setup.rounds = preset.rounds;
    }

    fn next_mode(&mut self) {
        self.switch_mode(self.setup.mode.next());
    }

    /// Takes `new` as the setup's mode and repairs the fields that depend on it.
    fn switch_mode(&mut self, new: Mode) {
        let old = self.setup.mode;
        self.setup.mode = new;
        if new == Mode::TeamSparring {
            self.set_round_preset(TEAM_ROUND_PRESETS[0]);
        }
        if old == Mode::TeamSparring {
            self.set_round_preset(ROUND_PRESETS[0]);
        }
        if old == Mode::Sparring {
            self.setup.rules = RuleSet::Standard;
        }
        // Fields the previous mode did not validate.
        self.setup.tuls_per_meeting = self.setup.tuls_per_meeting.clamp(1, 2);
        self.setup.team.red_missing = self.setup.team.red_missing.min(MAX_MISSING_MEMBERS);
        self.setup.team.blue_missing = self.setup.team.blue_missing.min(MAX_MISSING_MEMBERS);
    }

    fn toggle_break(&mut self) -> Result<(), IgnoreReason> {
        if self.setup.mode != Mode::Sparring {
            return Err(IgnoreReason::NotInThisMode);
        }
        self.setup.break_seconds = if self.setup.break_seconds == BREAK_SECONDS_FULL {
            BREAK_SECONDS_HALF
        } else {
            BREAK_SECONDS_FULL
        };
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn state_mut(&mut self) -> &mut BoutState {
        &mut self.state
    }
}

/// The start-of-bout board: the round length and the number of rounds in a sparring mode (01-start,
/// 02-modes, 03-sparring-5), `Start` then makes round 1; the tul-like boards count their tuls.
pub(crate) fn start_of_bout_state(setup: &BoutSetup) -> BoutState {
    let mut state = BoutState::blank(setup.mode);
    if setup.mode.is_tul_like() {
        state.red.points = [TUL_START_TENTHS; JUDGE_COUNT];
        state.blue.points = [TUL_START_TENTHS; JUDGE_COUNT];
    } else {
        state.timer = ClockTime::from_seconds(setup.round_seconds);
        state.round = setup.rounds;
    }
    if setup.mode == Mode::TeamSparring {
        state.team = Some(team::starting_tally(&setup.team));
        state.show_team_tally();
    }
    state
}

/// The entry after `current`, wrapping; the first one when `current` is not in the list.
pub(crate) fn next_after<T: Copy + PartialEq>(list: &[T], current: T) -> T {
    match list.iter().position(|item| *item == current) {
        Some(i) => list[(i + 1) % list.len()],
        None => list[0],
    }
}
