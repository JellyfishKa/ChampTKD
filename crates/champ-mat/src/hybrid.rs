//! Hybrid judging overlay: combines live Rachok hardware frames with phone or screen judges
//! per seat (Judges 1..=5), and recomputes votes identically to `champ-bout`.
//!
//! This enables the killer tournament scenarios:
//! - Rachok + 1..4 spare phones (e.g., replacing a broken handset #3, or adding a 5th judge on
//!   a phone during Tul when the hardware kit only has 4 working handsets).
//! - Seamless hot-takeover: because every merged frame is written into the bout journal,
//!   switching to `Manual` mid-bout preserves all hardware + phone scores without disconnecting
//!   any phones.

use champ_bout::{
    votes as sparring_votes, BoutState, JudgeButton, JudgeId, JudgeTulScore, RoundKind, Side,
    Ticks, TulButton, Votes, JUDGE_COUNT, TUL_START_TENTHS, VOTING_JUDGES,
};
use serde::{Deserialize, Serialize};

const MAX_SPARRING_POINTS: u8 = 99;
const WARNINGS_TO_DISQUALIFY: u8 = 3;

fn blank_tul_board(state: &BoutState) -> bool {
    state.mode.is_tul_like()
        && state.timer == champ_bout::ClockTime::ZERO
        && state.red.points == [0; JUDGE_COUNT]
        && state.blue.points == [0; JUDGE_COUNT]
}

/// Where a judge's card comes from on a mat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum JudgeSource {
    /// Follows the mat's primary device (Rachok in Hardware mode, software engine in Manual/Emulator).
    #[default]
    Default,
    /// Overridden by a connected phone remote (or screen fallback) even while Rachok is active.
    Phone,
}

/// Exact change shown to the operator. A confirmation is valid only while these values match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgeSourceChange {
    pub attempt: u64,
    pub judge: JudgeId,
    pub source: JudgeSource,
    pub before: [u8; 2],
    pub after: [u8; 2],
    pub tul: bool,
}

/// Per-seat source routing for all five judges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HybridConfig {
    pub judges: [JudgeSource; JUDGE_COUNT],
}

impl HybridConfig {
    pub fn is_overridden(&self, judge: JudgeId) -> bool {
        self.judges[judge.index()] == JudgeSource::Phone
    }

    pub fn any_overridden(&self) -> bool {
        self.judges.contains(&JudgeSource::Phone)
    }

    pub fn set(&mut self, judge: JudgeId, source: JudgeSource) {
        self.judges[judge.index()] = source;
    }

    pub fn clear(&mut self) {
        self.judges = [JudgeSource::Default; JUDGE_COUNT];
    }
}

/// Stateful merger sitting between incoming `DeviceEvent::State` frames and `MatSession`.
#[derive(Debug, Clone, Default)]
pub struct HybridOverlay {
    config: HybridConfig,
    /// Last raw (unmerged) frame received from the underlying device.
    last_base: Option<BoutState>,
    /// Merged journal frame used only to detect a phase change on the first live frame.
    restored: Option<BoutState>,
    /// Overridden sparring points `[Red, Blue][judge_idx]`.
    sparring_points: [[u8; JUDGE_COUNT]; 2],
    /// Like the engine's first-technical windows, independent per corner and handset.
    expires: [[Option<Ticks>; JUDGE_COUNT]; 2],
    /// Overridden tul cards `[Red, Blue][judge_idx]` for the current tul pass.
    tul_cards: [[JudgeTulScore; JUDGE_COUNT]; 2],
    /// Saved first-tul scores `[Red, Blue][judge_idx]` when a 2-tul meeting advances `0:01 -> 0:02`,
    /// summed with `tul_cards` on the `0:03` Result stage.
    tul_first_pass: Option<[[u8; JUDGE_COUNT]; 2]>,
    /// A capture freezes the current phone cards until the panel actually advances.
    tul_captured: bool,
}

impl HybridOverlay {
    pub fn config(&self) -> HybridConfig {
        self.config
    }

    pub(crate) fn last_base(&self) -> Option<&BoutState> {
        self.last_base.as_ref()
    }

    pub fn is_overridden(&self, judge: JudgeId) -> bool {
        self.config.is_overridden(judge)
    }

    pub fn any_overridden(&self) -> bool {
        self.config.any_overridden()
    }

    /// Sets the source for `judge`. When enabling `Phone` mid-bout, seeds that seat from the
    /// current base frame so existing points are never wiped to zero.
    pub fn set_source(&mut self, judge: JudgeId, source: JudgeSource) -> Option<BoutState> {
        let prev = self.config.judges[judge.index()];
        self.config.set(judge, source);
        if prev != JudgeSource::Phone && source == JudgeSource::Phone {
            self.seed_judge_from_base(judge, false);
        }
        self.merge_current()
    }

    /// Returns every judge seat to `Default`.
    pub fn clear_overrides(&mut self) -> Option<BoutState> {
        self.config.clear();
        self.merge_current()
    }

    /// Resets per-bout accumulated phone scores (called when a new bout is placed on the board).
    pub fn reset_bout(&mut self) {
        self.last_base = None;
        self.restored = None;
        self.expires = Default::default();
        self.sparring_points = [[0; JUDGE_COUNT]; 2];
        self.tul_cards = [[JudgeTulScore::default(); JUDGE_COUNT]; 2];
        self.tul_first_pass = None;
        self.tul_captured = false;
    }

    pub(crate) fn restoring(&self) -> bool {
        self.restored.is_some()
    }

    /// Replay seat assignments and the merged cards. A journal snapshot can seed a
    /// phone, but must never stand in for the physical card during a source change.
    pub(crate) fn replay(journal: &champ_bout::Journal) -> Self {
        use champ_bout::{Mode, OperatorAction, RecordBody, TUL_RESULT_STAGE};

        if !journal.records().iter().any(|r| {
            matches!(
                r.body,
                RecordBody::Operator(OperatorAction::JudgeSourceChanged { phone: true, .. })
            )
        }) {
            return Self::default();
        }
        let mut overlay = Self::default();
        for record in journal.records() {
            match &record.body {
                RecordBody::Operator(OperatorAction::JudgeSourceChanged {
                    judge, phone, ..
                }) => {
                    let source = if *phone {
                        JudgeSource::Phone
                    } else {
                        JudgeSource::Default
                    };
                    overlay.set_source(*judge, source);
                }
                RecordBody::Operator(OperatorAction::TulCaptured { .. }) => {
                    overlay.mark_tul_captured();
                }
                RecordBody::Snapshot { state, .. } => {
                    // Track pass boundaries, including the first pass of a two-tul total.
                    overlay.apply_base(state.clone());
                    if matches!(state.mode, Mode::Tul | Mode::TeamTul)
                        && state.timer.seconds == TUL_RESULT_STAGE
                    {
                        // Totals on the result screen are not single-pass deductions.
                        continue;
                    }
                    for judge in JudgeId::ALL {
                        if overlay.is_overridden(judge) {
                            overlay.seed_restored_judge(judge);
                        }
                    }
                }
                _ => {}
            }
        }
        if overlay.any_overridden() {
            overlay.restored = overlay.last_base.take();
            overlay
        } else {
            Self::default()
        }
    }

    pub(crate) fn mark_tul_captured(&mut self) {
        self.tul_captured = true;
    }

    fn reset_current_tul_pass(&mut self) {
        self.tul_cards = [[JudgeTulScore::default(); JUDGE_COUNT]; 2];
        self.tul_captured = false;
    }

    /// A positive press re-arms just its cell. Repeated frames and partial
    /// cancellations do not. A seat taken over mid-round gets a fresh window.
    pub(crate) fn track_windows(
        &mut self,
        before: Option<&BoutState>,
        state: &BoutState,
        now: Ticks,
    ) {
        if state.round_kind != RoundKind::FirstTechnical {
            self.expires = Default::default();
            return;
        }
        for side in Side::BOTH {
            for judge in JudgeId::ALL {
                let i = judge.index();
                let value = state.side(side).points[i];
                let deadline = &mut self.expires[side.index()][i];
                if !self.config.is_overridden(judge) || value == 0 {
                    *deadline = None;
                } else if deadline.is_none()
                    || before.is_some_and(|s| s.side(side).points[i] < value)
                {
                    *deadline = Some(Ticks(
                        now.0
                            .saturating_add(champ_bout::guesses::FIRST_TECHNICAL_WINDOW_TICKS),
                    ));
                }
            }
        }
    }

    pub(crate) fn windows_due(&self, now: Ticks) -> bool {
        self.expires
            .iter()
            .flatten()
            .any(|d| d.is_some_and(|at| now.0 >= at.0))
    }

    pub(crate) fn expire_windows(&mut self, now: Ticks) -> Option<BoutState> {
        let mut changed = false;
        for side in Side::BOTH {
            for judge in JudgeId::ALL {
                let i = judge.index();
                let deadline = &mut self.expires[side.index()][i];
                if deadline.is_some_and(|at| now.0 >= at.0) {
                    *deadline = None;
                    self.sparring_points[side.index()][i] = 0;
                    changed = true;
                }
            }
        }
        changed.then(|| self.merge_current()).flatten()
    }

    /// Applies an incoming frame from the underlying device, resetting phone cards if the device
    /// started a new phase/round/tul, and returns the merged state.
    pub fn apply_base(&mut self, base: BoutState) -> BoutState {
        let restored = self.restored.take();
        if let Some(prev) = self.last_base.as_ref().or(restored.as_ref()) {
            let tul_advance_to_second =
                matches!(base.mode, champ_bout::Mode::Tul | champ_bout::Mode::TeamTul)
                    && prev.mode == base.mode
                    && prev.timer.minutes == 0
                    && matches!(prev.timer.seconds, 0 | 1)
                    && base.timer.minutes == 0
                    && base.timer.seconds == 2;
            if tul_advance_to_second {
                let mut first = [[0u8; JUDGE_COUNT]; 2];
                for j in JudgeId::ALL {
                    let i = j.index();
                    if self.config.is_overridden(j) {
                        first[0][i] = self.tul_cards[0][i].value(base.mode);
                        first[1][i] = self.tul_cards[1][i].value(base.mode);
                    } else {
                        first[0][i] = prev.red.points[i];
                        first[1][i] = prev.blue.points[i];
                    }
                }
                self.tul_first_pass = Some(first);
            }
            // Some panels start the next performance at 0:00 without a blank
            // frame. A retransmission of the captured pass is not a restart.
            let fresh_tul = self.tul_captured
                && base.mode == champ_bout::Mode::Tul
                && base.timer.minutes == 0
                && base.timer.seconds <= 1
                && (prev.timer != base.timer || prev.red != base.red || prev.blue != base.blue)
                && JudgeId::ALL.into_iter().all(|judge| {
                    self.is_overridden(judge)
                        || Side::BOTH
                            .into_iter()
                            .all(|side| base.side(side).points[judge.index()] == TUL_START_TENTHS)
                });
            if fresh_tul || should_reset_cards(prev, &base, &self.config) {
                self.sparring_points = [[0; JUDGE_COUNT]; 2];
                self.reset_current_tul_pass();
                if !tul_advance_to_second {
                    self.tul_first_pass = None;
                }
            }
        }
        self.last_base = Some(base);
        self.merge_current()
            .expect("last_base was just set to Some")
    }

    /// Applies a judge button press from a phone (or operator screen) to an overridden seat and
    /// returns the updated merged `BoutState` (or `None` if ignored by phase/mode rules).
    pub fn press(&mut self, judge: JudgeId, button: JudgeButton) -> Option<BoutState> {
        self.try_press(judge, button).ok()
    }

    pub(crate) fn try_press(
        &mut self,
        judge: JudgeId,
        button: JudgeButton,
    ) -> Result<BoutState, &'static str> {
        if !self.config.is_overridden(judge) {
            return Err("judge_not_phone");
        }
        let base = self.last_base.as_ref().ok_or("panel_no_frame")?;
        let idx = judge.index();
        if base.mode.is_tul_like() {
            // Block late phone presses on the Tul/TeamTul result stage (0:03), matching the emulator.
            if matches!(base.mode, champ_bout::Mode::Tul | champ_bout::Mode::TeamTul)
                && base.timer.minutes == 0
                && base.timer.seconds == 3
            {
                return Err("tul_finished");
            }
            // Level 0 (0.2 / 0.5 / Gross) matches individual Tul and Team/Traditional level 1.
            let level_idx = 0usize;
            match button {
                JudgeButton::Tul { performer, button } => {
                    let b = tul_button_index(button);
                    let card = &mut self.tul_cards[performer.index()][idx];
                    card.presses[level_idx][b] = card.presses[level_idx][b]
                        .checked_add(1)
                        .ok_or("score_limit")?;
                }
                JudgeButton::TulCancel { performer, button } => {
                    let b = tul_button_index(button);
                    let card = &mut self.tul_cards[performer.index()][idx];
                    card.presses[level_idx][b] = card.presses[level_idx][b]
                        .checked_sub(1)
                        .ok_or("no_phone_deduction")?;
                }
                _ => return Err("wrong_mode"),
            }
        } else {
            // Sparring / TeamSparring: Judge 5 never votes; ignore presses during breaks or extra pauses.
            if judge == JudgeId::ALL[4] {
                return Err("judge_not_voting");
            }
            if base.flags.in_break || base.flags.extra_timer_running {
                return Err("scoring_paused");
            }
            match button {
                JudgeButton::Point { side, value } if (1..=3).contains(&value) => {
                    let cell = &mut self.sparring_points[side.index()][idx];
                    let next = cell.saturating_add(value).min(MAX_SPARRING_POINTS);
                    if next == *cell {
                        return Err("score_limit");
                    }
                    *cell = next;
                }
                JudgeButton::Cancel { side, value } if (1..=3).contains(&value) => {
                    let cell = &mut self.sparring_points[side.index()][idx];
                    let next = cell.saturating_sub(value);
                    if next == *cell {
                        return Err("nothing_to_cancel");
                    }
                    *cell = next;
                }
                JudgeButton::Cancel { .. } | JudgeButton::Point { .. } => return Err("bad_value"),
                _ => return Err("wrong_mode"),
            }
        }
        self.merge_current().ok_or("panel_no_frame")
    }

    /// A merged phone card can legitimately have two gross errors. Only
    /// the fully blank start frame is unscored when restoring that card.
    pub(crate) fn seed_restored_judge(&mut self, judge: JudgeId) {
        self.seed_judge_from_base(judge, true);
    }

    fn seed_judge_from_base(&mut self, judge: JudgeId, restored: bool) {
        let Some(base) = self.last_base.as_ref() else {
            return;
        };
        let idx = judge.index();
        if base.mode.is_tul_like() {
            let unscored = if restored {
                blank_tul_board(base)
            } else {
                base.red.points[idx] == 0 && base.blue.points[idx] == 0
            };
            for side in [Side::Red, Side::Blue] {
                let current = base.side(side).points[idx];
                let deduction = if unscored {
                    0
                } else {
                    TUL_START_TENTHS.saturating_sub(current)
                };
                self.tul_cards[side.index()][idx] = JudgeTulScore {
                    presses: [[0; 3]; 2],
                    restored_deduction: deduction,
                };
            }
        } else {
            self.sparring_points[0][idx] = base.red.points[idx];
            self.sparring_points[1][idx] = base.blue.points[idx];
        }
    }

    pub(crate) fn merge_current(&self) -> Option<BoutState> {
        let base = self.last_base.as_ref()?;
        if !self.config.any_overridden() {
            return Some(base.clone());
        }
        // The last team fight closes with a blank 0:00 frame. The rules
        // read its votes from the previous complete board. A phone-only
        // frame here would erase all of the other judges' final votes.
        if base.mode == champ_bout::Mode::TeamSparring
            && base.round_kind == RoundKind::Regular
            && base.timer == champ_bout::ClockTime::ZERO
            && !base.flags.in_break
            && !base.flags.main_timer_running
            && champ_bout::fighters_clear(base)
        {
            return Some(base.clone());
        }
        let mut merged = base.clone();
        let blank_tul = blank_tul_board(&merged);

        let is_tul_result_stage = matches!(
            merged.mode,
            champ_bout::Mode::Tul | champ_bout::Mode::TeamTul
        ) && merged.timer.minutes == 0
            && merged.timer.seconds == 3;

        for judge in JudgeId::ALL {
            if !self.config.is_overridden(judge) {
                continue;
            }
            let idx = judge.index();
            if merged.mode.is_tul_like() {
                if !blank_tul || self.has_tul_press(idx) {
                    let cur_red = self.tul_cards[0][idx].value(merged.mode);
                    let cur_blue = self.tul_cards[1][idx].value(merged.mode);
                    if is_tul_result_stage {
                        if let Some(first) = self.tul_first_pass {
                            merged.red.points[idx] = first[0][idx].saturating_add(cur_red);
                            merged.blue.points[idx] = first[1][idx].saturating_add(cur_blue);
                        } else {
                            merged.red.points[idx] = cur_red;
                            merged.blue.points[idx] = cur_blue;
                        }
                    } else {
                        merged.red.points[idx] = cur_red;
                        merged.blue.points[idx] = cur_blue;
                    }
                }
            } else if VOTING_JUDGES.contains(&judge) {
                merged.red.points[idx] = self.sparring_points[0][idx];
                merged.blue.points[idx] = self.sparring_points[1][idx];
            }
        }

        // The 0-0-0 marker distinguishes a fresh team match from four draws.
        if merged.mode != champ_bout::Mode::TeamSparring || !champ_bout::fighters_clear(&merged) {
            merged.votes = recompute_votes(&merged, base, base.votes, &self.config);
        }
        Some(merged)
    }

    fn has_tul_press(&self, idx: usize) -> bool {
        self.tul_cards
            .iter()
            .any(|side| side[idx].restored_deduction != 0 || side[idx].presses != [[0; 3]; 2])
    }
}

fn tul_button_index(button: TulButton) -> usize {
    match button {
        TulButton::B1 => 0,
        TulButton::B2 => 1,
        TulButton::B3 => 2,
    }
}

fn recompute_votes(
    state: &BoutState,
    base: &BoutState,
    fallback: Votes,
    config: &HybridConfig,
) -> Votes {
    if state.mode.is_tul_like() {
        if state.red.points == [0; JUDGE_COUNT] && state.blue.points == [0; JUDGE_COUNT] {
            return fallback;
        }
        let j5_blanked_on_result = matches!(
            state.mode,
            champ_bout::Mode::Tul | champ_bout::Mode::TeamTul
        ) && base.timer.minutes == 0
            && base.timer.seconds == 3
            && !config.is_overridden(JudgeId::ALL[4])
            && base.red.points[4] == 0
            && base.blue.points[4] == 0;
        let mut votes = Votes {
            red: 0,
            draw: 0,
            blue: 0,
        };
        let mut base_1_to_4 = Votes {
            red: 0,
            draw: 0,
            blue: 0,
        };
        for judge in JudgeId::ALL {
            let i = judge.index();
            if j5_blanked_on_result && i == 4 {
                // Infer Judge 5's real vote from `base.votes` minus Judges 1..4 on `base`.
                if fallback.red > base_1_to_4.red {
                    votes.red += 1;
                } else if fallback.blue > base_1_to_4.blue {
                    votes.blue += 1;
                } else {
                    votes.draw += 1;
                }
                continue;
            }
            if j5_blanked_on_result {
                match base.red.points[i].cmp(&base.blue.points[i]) {
                    std::cmp::Ordering::Greater => base_1_to_4.red += 1,
                    std::cmp::Ordering::Equal => base_1_to_4.draw += 1,
                    std::cmp::Ordering::Less => base_1_to_4.blue += 1,
                }
            }
            match state.red.points[i].cmp(&state.blue.points[i]) {
                std::cmp::Ordering::Greater => votes.red += 1,
                std::cmp::Ordering::Equal => votes.draw += 1,
                std::cmp::Ordering::Less => votes.blue += 1,
            }
        }
        votes
    } else if state.red.warnings >= WARNINGS_TO_DISQUALIFY
        || state.blue.warnings >= WARNINGS_TO_DISQUALIFY
        || ((fallback
            == Votes {
                red: 4,
                draw: 0,
                blue: 0,
            }
            || fallback
                == Votes {
                    red: 0,
                    draw: 0,
                    blue: 4,
                })
            && fallback != sparring_votes(base))
    {
        // Preserve hardware disqualification votes (3 warnings, PenaltySum, or operator DQ).
        fallback
    } else {
        sparring_votes(state)
    }
}

fn should_reset_cards(prev: &BoutState, next: &BoutState, config: &HybridConfig) -> bool {
    if prev.mode != next.mode {
        return true;
    }
    if next.mode.is_tul_like() {
        // Stage transition resets the board when advancing to 2nd tul (0:00/0:01 -> 0:02)
        // or starting a new tul (0:02/0:03 -> 0:00/0:01). Keep phone cards across 0:00 -> 0:01
        // because Rachok 717 may remain on 0:00 while scoring begins.
        // Do NOT apply to TraditionalSparring, whose timer is a live 0:00..0:75 stopwatch!
        if matches!(next.mode, champ_bout::Mode::Tul | champ_bout::Mode::TeamTul)
            && prev.timer != next.timer
            && next.timer.minutes == 0
            && (next.timer.seconds == 2
                || (prev.timer.minutes == 0
                    && matches!(prev.timer.seconds, 2 | 3)
                    && matches!(next.timer.seconds, 0 | 1)))
        {
            return true;
        }
        // Several hardware deductions can be cancelled in one frame. A return to 10.0,
        // even on every card, is not a phase boundary. Only a blank frame indicates a
        // device clear within a phase; new bouts also reset explicitly via reset_bout.
        let next_all_zero =
            next.red.points == [0; JUDGE_COUNT] && next.blue.points == [0; JUDGE_COUNT];
        let prev_non_zero =
            prev.red.points != [0; JUDGE_COUNT] || prev.blue.points != [0; JUDGE_COUNT];
        return prev_non_zero && next_all_zero;
    }
    // Sparring / TeamSparring: round-kind transition (Regular -> Extra -> FirstTechnical) or full clear.
    if prev.round_kind != next.round_kind {
        return true;
    }
    // At the final signal the panel can report round 1 again. The 0:00
    // frame closes the bout with its cards; a clear restores the preset time.
    if next.mode == champ_bout::Mode::Sparring && next.timer == champ_bout::ClockTime::ZERO {
        return false;
    }
    // In team sparring each regular fight (1..=5) is its own bout: advancing to another
    // fight or starting directly out of the break resets Fight 1's phone scores even when
    // Start skips the idle ready frame.
    if next.mode == champ_bout::Mode::TeamSparring
        && next.round_kind == RoundKind::Regular
        && (prev.round != next.round || (prev.flags.in_break && !next.flags.in_break))
    {
        return true;
    }
    if next.round_kind == RoundKind::Regular
        && !next.flags.main_timer_running
        && !next.flags.in_break
        && !next.flags.extra_timer_running
        && next.red.remarks == 0
        && next.blue.remarks == 0
        && next.red.warnings == 0
        && next.blue.warnings == 0
    {
        let non_overridden_zero = VOTING_JUDGES.into_iter().all(|j| {
            config.is_overridden(j)
                || (next.red.points[j.index()] == 0 && next.blue.points[j.index()] == 0)
        });
        // A regular individual round carries the cards forward. With only phone
        // points, the ready frame after a break looks like a fresh bout. The
        // fifth cell may show votes during the break and is not a judge's score.
        if next.mode == champ_bout::Mode::Sparring
            && prev.flags.in_break
            && prev.round.checked_add(1) == Some(next.round)
        {
            return false;
        }
        // Cancelling the last physical point or penalty at a pause clears
        // those cells too. Require evidence that the clock/round was reset.
        return non_overridden_zero
            && (prev.flags.in_break
                || prev.round != next.round
                || (!prev.flags.extra_timer_running
                    && next.timer.total_seconds() > prev.timer.total_seconds()));
    }
    false
}

#[cfg(test)]
mod tests {
    use champ_bout::{ClockTime, Flags, Mode, SideState};

    use super::*;

    fn sparring_frame(red_pts: [u8; 5], blue_pts: [u8; 5]) -> BoutState {
        BoutState {
            mode: Mode::Sparring,
            round: 1,
            round_kind: RoundKind::Regular,
            timer: ClockTime {
                minutes: 1,
                seconds: 45,
            },
            flags: Flags {
                main_timer_running: true,
                extra_timer_running: false,
                in_break: false,
            },
            team: None,
            red: SideState {
                points: red_pts,
                remarks: 0,
                warnings: 0,
            },
            blue: SideState {
                points: blue_pts,
                remarks: 0,
                warnings: 0,
            },
            votes: Votes {
                red: 0,
                draw: 4,
                blue: 0,
            },
        }
    }

    fn tul_frame(red_pts: [u8; 5], blue_pts: [u8; 5], stage_sec: u8) -> BoutState {
        BoutState {
            mode: Mode::Tul,
            round: 1,
            round_kind: RoundKind::Regular,
            timer: ClockTime {
                minutes: 0,
                seconds: stage_sec,
            },
            flags: Flags {
                main_timer_running: false,
                extra_timer_running: false,
                in_break: false,
            },
            team: None,
            red: SideState {
                points: red_pts,
                remarks: 0,
                warnings: 0,
            },
            blue: SideState {
                points: blue_pts,
                remarks: 0,
                warnings: 0,
            },
            votes: Votes {
                red: 0,
                draw: 5,
                blue: 0,
            },
        }
    }

    #[test]
    fn passthrough_when_no_judge_overridden() {
        let mut hybrid = HybridOverlay::default();
        let frame = sparring_frame([2, 0, 1, 0, 0], [0, 3, 0, 0, 0]);
        assert_eq!(hybrid.apply_base(frame.clone()), frame);
    }

    #[test]
    fn sparring_combines_three_rachok_judges_with_one_phone_judge() {
        let mut hybrid = HybridOverlay::default();
        let j3 = JudgeId::new(3).unwrap();
        hybrid.set_source(j3, JudgeSource::Phone);

        // Rachok reports Judges 1 & 2 for Red, Judge 4 for Blue, Judge 3 dead at 0:0.
        let base = sparring_frame([4, 3, 0, 1, 0], [1, 2, 0, 5, 0]);
        let merged = hybrid.apply_base(base);
        assert_eq!(
            merged.votes,
            Votes {
                red: 2,
                draw: 1,
                blue: 1
            }
        );

        // Phone Judge 3 awards +3 to Blue -> now 2:0:2 tie!
        let after_press = hybrid
            .press(
                j3,
                JudgeButton::Point {
                    side: Side::Blue,
                    value: 3,
                },
            )
            .expect("phone press on overridden judge 3");
        assert_eq!(after_press.blue.points[2], 3);
        assert_eq!(
            after_press.votes,
            Votes {
                red: 2,
                draw: 0,
                blue: 2
            }
        );

        // Subsequent Rachok frame keeps phone Judge 3's 3 points intact.
        let next_base = sparring_frame([4, 3, 0, 1, 0], [1, 2, 0, 6, 0]);
        let next_merged = hybrid.apply_base(next_base);
        assert_eq!(next_merged.blue.points[2], 3);
        assert_eq!(next_merged.blue.points[3], 6);
        assert_eq!(
            next_merged.votes,
            Votes {
                red: 2,
                draw: 0,
                blue: 2
            }
        );
    }

    #[test]
    fn tul_combines_four_rachok_judges_with_fifth_judge_on_phone() {
        let mut hybrid = HybridOverlay::default();
        let j5 = JudgeId::new(5).unwrap();
        hybrid.set_source(j5, JudgeSource::Phone);

        // Rachok has 4 working handsets (2 Red, 2 Blue) and broken 5th at 0/0.
        let base = tul_frame([98, 98, 96, 96, 0], [96, 96, 98, 98, 0], 1);
        let merged = hybrid.apply_base(base);
        assert_eq!(merged.red.points[4], 100);
        assert_eq!(merged.blue.points[4], 100);
        assert_eq!(
            merged.votes,
            Votes {
                red: 2,
                draw: 1,
                blue: 2
            }
        );

        // 5th judge on phone deducts 0.2 from Blue -> Red wins 3:0:2!
        let after = hybrid
            .press(
                j5,
                JudgeButton::Tul {
                    performer: Side::Blue,
                    button: TulButton::B1,
                },
            )
            .unwrap();
        assert_eq!(after.blue.points[4], 98);
        assert_eq!(
            after.votes,
            Votes {
                red: 3,
                draw: 0,
                blue: 2
            }
        );

        // Advancing to 2nd tul (0:02) resets phone judge 5 back to 10.0.
        let second_tul = hybrid.apply_base(tul_frame(
            [100, 100, 100, 100, 0],
            [100, 100, 100, 100, 0],
            2,
        ));
        assert_eq!(second_tul.blue.points[4], 100);
        assert_eq!(
            second_tul.votes,
            Votes {
                red: 0,
                draw: 5,
                blue: 0
            }
        );
    }

    #[test]
    fn enabling_phone_override_mid_bout_seeds_existing_rachok_score() {
        let mut hybrid = HybridOverlay::default();
        let j2 = JudgeId::new(2).unwrap();
        let base = sparring_frame([0, 5, 0, 0, 0], [0, 2, 0, 0, 0]);
        hybrid.apply_base(base);

        // Judge 2's handset dies mid-round at 5:2 -> operator switches Judge 2 to Phone.
        let seeded = hybrid.set_source(j2, JudgeSource::Phone).unwrap();
        assert_eq!(seeded.red.points[1], 5);
        assert_eq!(seeded.blue.points[1], 2);

        // Phone adds +1 to Blue -> 5:3 (not 0:1!).
        let updated = hybrid
            .press(
                j2,
                JudgeButton::Point {
                    side: Side::Blue,
                    value: 1,
                },
            )
            .unwrap();
        assert_eq!(updated.red.points[1], 5);
        assert_eq!(updated.blue.points[1], 3);
    }

    #[test]
    fn phone_only_points_survive_a_regular_break_but_not_a_bout_clear() {
        for phones in [1, 4] {
            let mut hybrid = HybridOverlay::default();
            for judge in &JudgeId::ALL[..phones] {
                hybrid.set_source(*judge, JudgeSource::Phone);
            }
            let mut frame = sparring_frame([0; 5], [0; 5]);
            hybrid.apply_base(frame.clone());
            let point = JudgeButton::Point {
                side: Side::Red,
                value: 1,
            };
            hybrid.press(JudgeId::ALL[0], point.clone()).unwrap();

            frame.timer = ClockTime::ZERO;
            frame.flags.in_break = true;
            assert_eq!(hybrid.apply_base(frame.clone()).red.points[0], 1);
            frame.round = 2;
            frame.timer = ClockTime::from_seconds(120);
            frame.flags.in_break = false;
            frame.flags.main_timer_running = false;
            let ready = hybrid.apply_base(frame.clone());
            assert_eq!(ready.red.points[0], 1);
            assert_eq!(ready.votes.red, 1);

            let idle = frame.clone();
            frame.timer = ClockTime::from_seconds(119);
            frame.flags.main_timer_running = true;
            hybrid.apply_base(frame.clone());
            let scored = hybrid.press(JudgeId::ALL[0], point).unwrap();
            assert_eq!(scored.red.points[0], 2);
            frame.flags.main_timer_running = false;
            frame.timer = ClockTime::ZERO;
            frame.round = 1;
            for _ in 0..2 {
                let closed = hybrid.apply_base(frame.clone());
                assert_eq!(closed.red.points[0], 2);
                assert_eq!(closed.votes.red, 1);
            }
            assert_eq!(hybrid.apply_base(idle).red.points[0], 0);
        }
    }

    #[test]
    fn cancelling_the_last_panel_penalty_or_point_on_pause_preserves_phone_scores() {
        for penalty in [false, true] {
            let mut hybrid = HybridOverlay::default();
            let judge = JudgeId::ALL[0];
            hybrid.set_source(judge, JudgeSource::Phone);
            let mut frame = sparring_frame([0; 5], [0; 5]);
            if penalty {
                frame.blue.remarks = 1;
            } else {
                frame.blue.points[1] = 2;
            }
            hybrid.apply_base(frame.clone());
            hybrid
                .press(
                    judge,
                    JudgeButton::Point {
                        side: Side::Red,
                        value: 3,
                    },
                )
                .unwrap();
            frame.flags.main_timer_running = false;
            hybrid.apply_base(frame.clone());
            frame.blue.remarks = 0;
            frame.blue.points[1] = 0;
            let paused = hybrid.apply_base(frame);
            assert_eq!(paused.red.points[0], 3);
            assert_eq!(paused.votes.red, 1);
        }
    }

    #[test]
    fn team_tally_and_clear_are_not_phone_cards() {
        let mut hybrid = HybridOverlay::default();
        let judge = JudgeId::ALL[0];
        hybrid.set_source(judge, JudgeSource::Phone);
        hybrid.set_source(JudgeId::ALL[4], JudgeSource::Phone);
        let mut frame = BoutState::blank(Mode::TeamSparring);
        frame.round = 5;
        frame.timer = ClockTime::from_seconds(60);
        assert_eq!(hybrid.apply_base(frame.clone()), frame);
        frame.flags.main_timer_running = true;
        frame.red.points[4] = 7;
        frame.team.as_mut().unwrap().red = 7;
        assert_eq!(hybrid.apply_base(frame.clone()).red.points[4], 7);
        hybrid
            .press(
                judge,
                JudgeButton::Point {
                    side: Side::Blue,
                    value: 1,
                },
            )
            .unwrap();

        // The panel clears the last fight's cards at the gong. Mixing in
        // only the phone would replace the four final cards in the journal.
        frame.timer = ClockTime::ZERO;
        frame.flags.main_timer_running = false;
        assert_eq!(hybrid.apply_base(frame.clone()), frame);
    }

    #[test]
    fn extra_round_transition_resets_overridden_sparring_cards() {
        let mut hybrid = HybridOverlay::default();
        let j1 = JudgeId::new(1).unwrap();
        hybrid.set_source(j1, JudgeSource::Phone);
        hybrid.apply_base(sparring_frame([0, 0, 0, 0, 0], [0, 0, 0, 0, 0]));
        let scored = hybrid
            .press(
                j1,
                JudgeButton::Point {
                    side: Side::Red,
                    value: 2,
                },
            )
            .unwrap();
        assert_eq!(scored.red.points[0], 2);

        let mut extra = sparring_frame([0, 0, 0, 0, 0], [0, 0, 0, 0, 0]);
        extra.round_kind = RoundKind::Extra;
        let reset = hybrid.apply_base(extra);
        assert_eq!(reset.red.points[0], 0);
    }

    #[test]
    fn penalties_and_disqualification_combine_with_phone_judges() {
        let mut hybrid = HybridOverlay::default();
        let j1 = JudgeId::new(1).unwrap();
        hybrid.set_source(j1, JudgeSource::Phone);
        let mut base = sparring_frame([0, 0, 0, 0, 0], [0, 0, 0, 0, 0]);
        base.red.warnings = 1; // -1 effective to Red on every judge
        let merged = hybrid.apply_base(base);
        assert_eq!(
            merged.votes,
            Votes {
                red: 0,
                draw: 0,
                blue: 4
            }
        );

        // Phone Judge 1 gives Red +2 -> effective +1 vs Blue 0 -> Judge 1 flips to Red!
        let after = hybrid
            .press(
                j1,
                JudgeButton::Point {
                    side: Side::Red,
                    value: 2,
                },
            )
            .unwrap();
        assert_eq!(
            after.votes,
            Votes {
                red: 1,
                draw: 0,
                blue: 3
            }
        );

        // 3 warnings -> disqualification votes preserved.
        let mut dq = sparring_frame([0, 0, 0, 0, 0], [0, 0, 0, 0, 0]);
        dq.red.warnings = 3;
        dq.votes = Votes {
            red: 0,
            draw: 0,
            blue: 4,
        };
        let dq_merged = hybrid.apply_base(dq);
        assert_eq!(
            dq_merged.votes,
            Votes {
                red: 0,
                draw: 0,
                blue: 4
            }
        );
    }

    #[test]
    fn hardware_single_judge_cancel_does_not_wipe_phone_tul_card() {
        let mut hybrid = HybridOverlay::default();
        let j5 = JudgeId::new(5).unwrap();
        hybrid.set_source(j5, JudgeSource::Phone);

        // Judge 1 on Rachok has 9.8 for Red; Judges 2..4 at 10.0/10.0.
        hybrid.apply_base(tul_frame(
            [98, 100, 100, 100, 0],
            [100, 100, 100, 100, 0],
            1,
        ));

        // Judge 5 on phone deducts 0.2 from Blue -> Red 10.0 vs Blue 9.8 (votes: 1-3-1).
        let after_phone = hybrid
            .press(
                j5,
                JudgeButton::Tul {
                    performer: Side::Blue,
                    button: TulButton::B1,
                },
            )
            .unwrap();
        assert_eq!(after_phone.blue.points[4], 98);
        assert_eq!(
            after_phone.votes,
            Votes {
                red: 1,
                draw: 3,
                blue: 1
            }
        );

        // Judge 1 on Rachok cancels their single deduction back to 10.0.
        // Judge 5's phone card MUST stay at 10.0/9.8 and votes MUST be 1-4-0, NOT 0-5-0.
        let after_cancel = hybrid.apply_base(tul_frame(
            [100, 100, 100, 100, 0],
            [100, 100, 100, 100, 0],
            1,
        ));
        assert_eq!(after_cancel.red.points[4], 100);
        assert_eq!(after_cancel.blue.points[4], 98);
        assert_eq!(
            after_cancel.votes,
            Votes {
                red: 1,
                draw: 4,
                blue: 0
            }
        );
    }

    #[test]
    fn hardware_cancellations_preserve_phone_until_a_real_tul_boundary() {
        for stage in [0, 1, 2] {
            for other in 0..4 {
                let mut hybrid = HybridOverlay::default();
                let mut blue = [100; 5];
                blue[other] = 98;
                hybrid.apply_base(tul_frame([98, 100, 100, 100, 100], blue, stage));
                let phone = JudgeId::ALL[4];
                hybrid.set_source(phone, JudgeSource::Phone);
                hybrid
                    .press(
                        phone,
                        JudgeButton::Tul {
                            performer: Side::Blue,
                            button: TulButton::B1,
                        },
                    )
                    .unwrap();

                // Both corners of one judge or two different judges returned to 10.0.
                let restored = hybrid.apply_base(tul_frame([100; 5], [100; 5], stage));
                assert_eq!(restored.blue.points[4], 98);
                assert_eq!(
                    restored.votes,
                    Votes {
                        red: 1,
                        draw: 4,
                        blue: 0
                    }
                );

                // The next complex starts with clean cards even when the phone stays connected.
                let next_stage = if stage == 2 { 1 } else { 2 };
                let next = hybrid.apply_base(tul_frame([100; 5], [100; 5], next_stage));
                assert_eq!(next.blue.points, [100; 5]);
                assert_eq!(next.votes.draw, 5);
            }
        }
    }

    #[test]
    fn hardware_clear_resets_a_phone_seeded_from_an_existing_tul_card() {
        let mut hybrid = HybridOverlay::default();
        hybrid.apply_base(tul_frame([100; 5], [100, 100, 100, 100, 94], 1));
        let switched = hybrid
            .set_source(JudgeId::ALL[4], JudgeSource::Phone)
            .unwrap();
        assert_eq!(switched.blue.points[4], 94);
        hybrid.apply_base(tul_frame([0; 5], [0; 5], 0));
        let restarted = hybrid.apply_base(tul_frame([100; 5], [100; 5], 1));
        assert_eq!(restarted.blue.points[4], 100);
    }

    #[test]
    fn switching_judge_to_phone_in_second_tul_preserves_hardware_first_tul_sum() {
        let mut hybrid = HybridOverlay::default();
        let j5 = JudgeId::new(5).unwrap();

        // Pass 1 (0:01): Judge 5 is on Rachok with 9.0 / 9.8.
        hybrid.apply_base(tul_frame(
            [100, 100, 100, 100, 90],
            [100, 100, 100, 100, 98],
            1,
        ));
        // Advance to Pass 2 (0:02): all cards reset to 10.0.
        hybrid.apply_base(tul_frame(
            [100, 100, 100, 100, 100],
            [100, 100, 100, 100, 100],
            2,
        ));
        // Now switch Judge 5 to Phone during Pass 2 and finish Pass 2 at 10.0 / 10.0.
        hybrid.set_source(j5, JudgeSource::Phone);

        // Result stage (0:03): hardware reports 19.0 / 19.8; hybrid must ALSO report 19.0 / 19.8.
        let result = hybrid.apply_base(tul_frame(
            [200, 200, 200, 200, 190],
            [200, 200, 200, 200, 198],
            3,
        ));
        assert_eq!(result.red.points[4], 190);
        assert_eq!(result.blue.points[4], 198);
        assert_eq!(
            result.votes,
            Votes {
                red: 0,
                draw: 4,
                blue: 1
            }
        );
    }

    #[test]
    fn late_phone_press_is_ignored_on_tul_result_stage() {
        let mut hybrid = HybridOverlay::default();
        let j1 = JudgeId::new(1).unwrap();
        hybrid.set_source(j1, JudgeSource::Phone);

        hybrid.apply_base(tul_frame(
            [100, 100, 100, 100, 100],
            [100, 100, 100, 100, 100],
            1,
        ));
        let result = hybrid.apply_base(tul_frame(
            [100, 100, 100, 100, 100],
            [100, 100, 100, 100, 100],
            3,
        ));
        assert_eq!(
            result.votes,
            Votes {
                red: 0,
                draw: 5,
                blue: 0
            }
        );

        let late = hybrid.press(
            j1,
            JudgeButton::Tul {
                performer: Side::Blue,
                button: TulButton::B1,
            },
        );
        assert!(late.is_none(), "late phone tap on 0:03 must be rejected");
    }

    #[test]
    fn phone_tul_press_at_zero_survives_transition_to_one_and_two() {
        let mut hybrid = HybridOverlay::default();
        let j1 = JudgeId::new(1).unwrap();
        hybrid.set_source(j1, JudgeSource::Phone);

        // Scoring begins while Rachok still shows 0:00 (scoring level 0 / ready).
        hybrid.apply_base(tul_frame(
            [100, 100, 100, 100, 100],
            [100, 100, 100, 100, 100],
            0,
        ));
        let pressed = hybrid
            .press(
                j1,
                JudgeButton::Tul {
                    performer: Side::Red,
                    button: TulButton::B1,
                },
            )
            .expect("phone tap at 0:00 must succeed");
        assert_eq!(pressed.red.points[0], 98);

        // Operator advances Rachok 0:00 -> 0:01: phone score MUST stay intact!
        let at_one = hybrid.apply_base(tul_frame(
            [100, 100, 100, 100, 100],
            [100, 100, 100, 100, 100],
            1,
        ));
        assert_eq!(at_one.red.points[0], 98);

        // Advance 0:01 -> 0:02: pass 1 score (9.8) is saved and cards reset to 10.0 for pass 2.
        let at_two = hybrid.apply_base(tul_frame(
            [100, 100, 100, 100, 100],
            [100, 100, 100, 100, 100],
            2,
        ));
        assert_eq!(at_two.red.points[0], 100);

        // Final result (0:03): pass 1 (9.8) + pass 2 (10.0) = 19.8 vs Blue 20.0.
        let result = hybrid.apply_base(tul_frame(
            [200, 200, 200, 200, 200],
            [200, 200, 200, 200, 200],
            3,
        ));
        assert_eq!(result.red.points[0], 198);
        assert_eq!(result.blue.points[0], 200);
    }

    #[test]
    fn team_sparring_start_skipping_break_resets_phone_scores() {
        let mut hybrid = HybridOverlay::default();
        let j1 = JudgeId::new(1).unwrap();
        hybrid.set_source(j1, JudgeSource::Phone);

        let mut fight1 = sparring_frame([0; 5], [0; 5]);
        fight1.mode = Mode::TeamSparring;
        fight1.team = Some(champ_bout::TeamTally {
            red: 0,
            blue: 0,
            draws: 0,
        });
        hybrid.apply_base(fight1.clone());
        let scored = hybrid
            .press(
                j1,
                JudgeButton::Point {
                    side: Side::Red,
                    value: 2,
                },
            )
            .unwrap();
        assert_eq!(scored.red.points[0], 2);

        // Fight 1 ends into the break: Fight 1 scores stay visible during the break.
        let mut in_break = fight1.clone();
        in_break.timer = ClockTime::ZERO;
        in_break.flags.main_timer_running = false;
        in_break.flags.in_break = true;
        assert_eq!(hybrid.apply_base(in_break).red.points[0], 2);

        // Operator presses Start to skip the break straight into running Fight 2.
        let mut fight2_running = fight1;
        fight2_running.round = 2;
        fight2_running.timer = ClockTime::from_seconds(119);
        fight2_running.flags.main_timer_running = true;
        fight2_running.flags.in_break = false;
        let reset = hybrid.apply_base(fight2_running);
        assert_eq!(reset.red.points[0], 0);
        assert_eq!(reset.blue.points[0], 0);
    }

    #[test]
    fn extra_timer_expiring_preserves_phone_sparring_points_mid_round() {
        let mut hybrid = HybridOverlay::default();
        for judge in &JudgeId::ALL[..4] {
            hybrid.set_source(*judge, JudgeSource::Phone);
        }

        let mut frame = sparring_frame([0; 5], [0; 5]);
        frame.timer = ClockTime::from_seconds(90);
        hybrid.apply_base(frame.clone());
        let scored = hybrid
            .press(
                JudgeId::ALL[0],
                JudgeButton::Point {
                    side: Side::Red,
                    value: 2,
                },
            )
            .unwrap();
        assert_eq!(scored.red.points[0], 2);

        // Medical/equipment extra timer starts with Judge 5 cell non-zero noise.
        frame.flags.main_timer_running = false;
        frame.flags.extra_timer_running = true;
        frame.timer = ClockTime::from_seconds(85);
        frame.red.points[4] = 9;
        assert_eq!(hybrid.apply_base(frame.clone()).red.points[0], 2);

        // Extra timer expires (back to paused mid-round): phone points must stay intact.
        frame.flags.extra_timer_running = false;
        frame.red.points[4] = 0;
        let resumed = hybrid.apply_base(frame);
        assert_eq!(resumed.red.points[0], 2);
        assert_eq!(resumed.votes.red, 1);
    }

    #[test]
    fn reset_current_tul_pass_keeps_first_pass_and_resets_cards_to_ten() {
        let mut hybrid = HybridOverlay::default();
        let j1 = JudgeId::new(1).unwrap();
        hybrid.set_source(j1, JudgeSource::Phone);

        hybrid.apply_base(tul_frame([100; 5], [100; 5], 1));
        hybrid
            .press(
                j1,
                JudgeButton::Tul {
                    performer: Side::Red,
                    button: TulButton::B1,
                },
            )
            .unwrap();
        // Advance 0:01 -> 0:02: pass 1 score (9.8) is saved into tul_first_pass.
        hybrid.apply_base(tul_frame([100; 5], [100; 5], 2));
        let deduct = JudgeButton::Tul {
            performer: Side::Blue,
            button: TulButton::B1,
        };
        hybrid.press(j1, deduct.clone()).unwrap();
        let pass2_scored = hybrid.press(j1, deduct).unwrap();
        assert_eq!(pass2_scored.blue.points[0], 96);

        // Reset current pass: pass 2 returns to 10.0, while tul_first_pass (9.8) is kept.
        hybrid.reset_current_tul_pass();
        let pass2_reset = hybrid.apply_base(tul_frame([100; 5], [100; 5], 2));
        assert_eq!(pass2_reset.red.points[0], 100);
        assert_eq!(pass2_reset.blue.points[0], 100);

        let result = hybrid.apply_base(tul_frame([200; 5], [200; 5], 3));
        assert_eq!(result.red.points[0], 198);
        assert_eq!(result.blue.points[0], 200);
    }
}
