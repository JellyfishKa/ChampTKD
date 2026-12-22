//! After a power cycle the controller owns the clock and new key presses.
//! ChampTKD owns the interrupted score. Never send an unverified B2 frame.
use super::{board_idle, next_phone_attempt, MatError, MatSession};
use champ_bout::{
    BoutState, ClockTime, DeviceKind, Journal, JudgeId, LinkEvent, Mode, OperatorAction,
    RecordBody, RoundKind, Side, UnixMillis, TUL_RESULT_STAGE, TUL_START_TENTHS,
};
use serde::Serialize;

#[derive(Default)]
pub(super) struct PanelResume {
    pub(super) fresh: Option<BoutState>,
    pub(super) carry: Option<BoutState>,
    pub(super) after_loss: bool,
    pub(super) started_after_resume: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelResumeOffer {
    pub attempt: u64,
    pub timer: ClockTime,
    pub round: u8,
}

impl PanelResume {
    pub(super) fn replay(journal: &Journal) -> Self {
        let mut state = Self {
            after_loss: true,
            ..Self::default()
        };
        for row in journal.records().iter().rev() {
            match &row.body {
                RecordBody::Operator(OperatorAction::PanelResumed { saved, .. }) => {
                    state.carry = Some((**saved).clone());
                    break;
                }
                RecordBody::Operator(OperatorAction::PanelCarryEnded)
                | RecordBody::Link(LinkEvent::Restarted) => break,
                _ => {}
            }
        }
        state
    }
}

fn paused_blank(raw: &BoutState) -> bool {
    raw.round_kind == RoundKind::Regular
        && !raw.flags.main_timer_running
        && !raw.flags.extra_timer_running
        && !raw.flags.in_break
        && board_idle(raw)
}

// Every B0 contains totals, not a delta. Always start from the saved snapshot,
// even on a retransmission or when a judge cancels the last post-reset press.
fn combine(saved: &BoutState, mut raw: BoutState, started_after_resume: bool) -> BoutState {
    if saved.mode.is_tul_like() {
        let blank = raw.red.points == [0; 5] && raw.blue.points == [0; 5];
        for side in Side::BOTH {
            for (i, point) in raw.side_mut(side).points.iter_mut().enumerate() {
                let deduction = if blank {
                    0
                } else {
                    TUL_START_TENTHS.saturating_sub(*point)
                };
                *point = saved.side(side).points[i].saturating_sub(deduction);
            }
        }
        // The power-on position does not change the number of the interrupted pass.
        if saved.timer != ClockTime::ZERO {
            raw.timer = saved.timer;
        }
        raw.round = saved.round;
        raw.votes = champ_bout::tul_votes(
            &raw.red.points.map(u16::from),
            &raw.blue.points.map(u16::from),
        );
    } else {
        // A reset shows the configured number of rounds until Start, then
        // counts from one. Once play has resumed, a paused blank frame belongs
        // to the live round count rather than the pre-restart round number.
        raw.round = if !started_after_resume && paused_blank(&raw) {
            saved.round
        } else {
            saved.round.saturating_add(raw.round.saturating_sub(1))
        };
        for side in Side::BOTH {
            let from = saved.side(side);
            let dst = raw.side_mut(side);
            for (i, point) in dst.points.iter_mut().take(4).enumerate() {
                *point = point.saturating_add(from.points[i]).min(99);
            }
            dst.remarks = dst.remarks.saturating_add(from.remarks);
            dst.warnings = dst.warnings.saturating_add(from.warnings);
        }
        raw.votes = champ_bout::votes(&raw);
    }
    raw
}

// A 0:03 frame from a rebooted panel cannot contain the earlier deductions.
// Only recompute for the current interrupted attempt, using one final card
// per stage. Do not mix in a preceding tie-break or a new meeting.
fn restore_tul_total(journal: &Journal, total: &mut BoutState) {
    let mut passes = [None, None];
    let mut resumed = false;
    for row in journal.records().iter().rev() {
        match &row.body {
            RecordBody::Operator(OperatorAction::PanelResumed { .. }) => resumed = true,
            RecordBody::Snapshot { state, .. } => match state.timer.seconds {
                TUL_RESULT_STAGE if passes == [None, None] => continue,
                stage @ 1..=2 if state.mode == total.mode => {
                    passes[usize::from(stage - 1)].get_or_insert(state);
                }
                _ => break,
            },
            _ => {}
        }
    }
    let [Some(first), Some(second)] = passes else {
        return;
    };
    if !resumed {
        return;
    }
    for side in Side::BOTH {
        for (i, value) in total.side_mut(side).points.iter_mut().enumerate() {
            *value = first.side(side).points[i].saturating_add(second.side(side).points[i]);
        }
    }
    total.votes = champ_bout::tul_votes(
        &total.red.points.map(u16::from),
        &total.blue.points.map(u16::from),
    );
}

impl MatSession {
    pub(crate) fn panel_carry_active(&self) -> bool {
        self.panel_resume.carry.is_some() && self.slot.kind() == DeviceKind::Hardware
    }

    pub(crate) fn panel_resume_offer(&self) -> Option<PanelResumeOffer> {
        let (saved, _) = self.restarted.as_ref()?;
        let raw = self.panel_resume.fresh.as_ref()?;
        let board = self.board.as_ref()?;
        if self.slot.kind() != DeviceKind::Hardware
            || self.link_lost
            || !matches!(
                self.slot.link_line(),
                Some(crate::device_slot::LinkLine::Connected { .. })
            )
            || board.writer.is_none()
            || board.setup.mode != saved.mode
            || saved.mode != raw.mode
            || !paused_blank(raw)
            || saved.flags.in_break
            || saved.round_kind != RoundKind::Regular
        {
            return None;
        }
        match saved.mode {
            Mode::Sparring if raw.timer != ClockTime::ZERO && saved.timer != ClockTime::ZERO => {}
            Mode::Tul | Mode::TeamTul
                if saved.timer.seconds < TUL_RESULT_STAGE
                    && raw.timer.minutes == 0
                    && (if saved.timer.seconds == 2 {
                        raw.timer.seconds == 2
                    } else {
                        raw.timer.seconds <= 1
                    }) => {}
            _ => return None,
        }
        Some(PanelResumeOffer {
            attempt: board.phone_attempt,
            timer: raw.timer,
            round: raw.round,
        })
    }

    pub(super) fn resume_panel(&mut self, attempt: u64, now: UnixMillis) -> Result<(), MatError> {
        self.panel_resume_offer()
            .filter(|o| o.attempt == attempt)
            .ok_or(MatError::PanelResumeUnavailable)?;
        let saved = self
            .restarted_board()
            .cloned()
            .ok_or(MatError::PanelResumeUnavailable)?;
        let raw = self
            .panel_resume
            .fresh
            .clone()
            .ok_or(MatError::PanelResumeUnavailable)?;
        let board = self.board.as_mut().ok_or(MatError::NotOnBoard)?;
        board.record_operator(
            now,
            OperatorAction::PanelResumed {
                saved: Box::new(saved.clone()),
                panel: Box::new(raw.clone()),
            },
        );
        if board.writer.is_none() {
            return Err(MatError::JournalNotWriting);
        }
        board.phone_attempt = next_phone_attempt();
        board.gate_open = true;
        tracing::info!(mode=?saved.mode, before=?saved.timer, after=?raw.timer,
            round=saved.round, panel_round=raw.round, "physical handsets resumed with journal scores");
        self.restarted = None;
        self.panel_resume.fresh = None;
        self.panel_resume.started_after_resume = false;
        self.panel_resume.carry = Some(saved.clone());
        // The phone overlay still owns the first pass of a two-pattern total.
        // A restart in the second pass must not clear that first pass.
        if !(saved.mode.is_tul_like() && saved.timer.seconds == 2) {
            self.hybrid.reset_bout();
        }
        self.hybrid.apply_base(combine(&saved, raw, false));
        for judge in JudgeId::ALL {
            if self.hybrid.is_overridden(judge) {
                self.hybrid.seed_restored_judge(judge);
            }
        }
        let merged = self
            .hybrid
            .merge_current()
            .ok_or(MatError::PanelResumeUnavailable)?;
        self.apply_merged_frame(merged, now);
        Ok(())
    }

    pub(super) fn end_carry(&mut self, now: UnixMillis) {
        self.panel_resume.started_after_resume = false;
        if self.panel_resume.carry.take().is_some() {
            if let Some(board) = self.board.as_mut() {
                board.record_operator(now, OperatorAction::PanelCarryEnded);
            }
        }
    }

    pub(super) fn resume_frame(&mut self, raw: BoutState, now: UnixMillis) -> Option<BoutState> {
        let after_loss = std::mem::take(&mut self.panel_resume.after_loss);
        // Some disconnects hide the first power-on frames. A blank, stopped
        // board after a real link loss must not silently erase a live score.
        if after_loss
            && self.restarted.is_none()
            && paused_blank(&raw)
            && self
                .board
                .as_ref()
                .and_then(|b| b.journal.last_state())
                .is_some_and(|last| {
                    self.panel_would_drop_scores(last, &raw)
                        && !board_idle(last)
                        && !last.flags.in_break
                        && last.round_kind == RoundKind::Regular
                        && if last.mode.is_tul_like() {
                            last.timer.seconds < TUL_RESULT_STAGE
                        } else {
                            last.timer != ClockTime::ZERO
                        }
                })
        {
            let board = self.board.as_mut()?;
            let record = board.journal.record_link(now, LinkEvent::Restarted).clone();
            board.write(record);
            board.phone_attempt = next_phone_attempt();
            tracing::warn!("empty panel after link loss, keeping previous judge cards for review");
            self.on_restart();
        }
        if self.restarted.is_some() {
            if self.panel_resume.fresh.as_ref() != Some(&raw) {
                if let Some(board) = &mut self.board {
                    board.phone_attempt = next_phone_attempt();
                    // Power-on stages (0:00, 0:01) would start a new tul in the
                    // journal. The raw panel state is kept in PanelResumed.
                    if !raw.mode.is_tul_like()
                        && paused_blank(&raw)
                        && raw.mode == board.setup.mode
                        && board.journal.last_state() != Some(&raw)
                    {
                        let record = board.journal.record_snapshot(now, raw.clone()).clone();
                        board.write(record);
                    }
                }
                self.panel_resume.fresh = Some(raw);
            }
            return None;
        }
        if matches!(raw.mode, Mode::Tul | Mode::TeamTul) && raw.timer.seconds == TUL_RESULT_STAGE {
            let mut total = raw;
            if let Some(board) = self.board.as_ref().filter(|b| b.setup.mode == total.mode) {
                restore_tul_total(&board.journal, &mut total);
                self.end_carry(now);
            }
            return Some(total);
        }
        let Some(saved) = &self.panel_resume.carry else {
            return Some(raw);
        };
        // Let on_frame block phone input for a wrong mode without putting
        // that frame into the score journal or consuming the carry.
        if raw.mode != saved.mode {
            return Some(raw);
        }
        // Some panels skip 0:02 and go through a clear after CaptureTul.
        // During the interrupted performance a blank frame alone is not
        // sufficient: it can also be the initial frame after power-on.
        let captured_then_cleared = saved.mode.is_tul_like()
            && raw.timer == ClockTime::ZERO
            && board_idle(&raw)
            && self.board.as_ref().is_some_and(|board| {
                board
                    .journal
                    .records()
                    .iter()
                    .rev()
                    .find_map(|r| match &r.body {
                        RecordBody::Operator(OperatorAction::TulCaptured { .. }) => Some(true),
                        RecordBody::Operator(OperatorAction::PanelResumed { .. }) => Some(false),
                        _ => None,
                    })
                    == Some(true)
            });
        if raw.round_kind != RoundKind::Regular
            || (saved.mode.is_tul_like() && raw.timer.seconds >= 2 && saved.timer.seconds != 2)
            || captured_then_cleared
        {
            self.end_carry(now);
            return Some(raw);
        }
        if !paused_blank(&raw) {
            self.panel_resume.started_after_resume = true;
        }
        let started_after_resume = self.panel_resume.started_after_resume;
        Some(combine(saved, raw, started_after_resume))
    }

    fn panel_would_drop_scores(&self, last: &BoutState, raw: &BoutState) -> bool {
        if raw.mode != last.mode {
            return true;
        }
        let restored = self
            .panel_resume
            .carry
            .as_ref()
            .map(|saved| combine(saved, raw.clone(), self.panel_resume.started_after_resume));
        // A clock reset can also clear the hybrid overlay, even if only
        // the phone judges scored. Preview exactly what on_frame would show.
        let candidate = self
            .hybrid
            .clone()
            .apply_base(restored.unwrap_or_else(|| raw.clone()));
        Side::BOTH.into_iter().any(|side| {
            let previous = last.side(side);
            let next = candidate.side(side);
            previous.remarks != next.remarks
                || previous.warnings != next.warnings
                || previous.points != next.points
        })
    }
}
