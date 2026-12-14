//! A pass is local to the equipment screen. It never writes to the panel.
use super::{BoutState, CommandError, Duration, Instant, JudgeId, Mode};
use champ_bout::RoundKind;
use serde::{Deserialize, Serialize};

const WINDOW: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HandsetAction {
    Start,
    Next,
    Retry,
    Skip,
    Stop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    #[default]
    Ready,
    Waiting,
    Matched,
    Mismatch,
    Timeout,
    Done,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandsetCheck {
    total: usize,
    phase: Phase,
    expected: Option<JudgeId>,
    actual: Option<JudgeId>,
    confirmed: Vec<JudgeId>,
    skipped: Vec<JudgeId>,
    #[serde(skip)]
    deadline: Option<Instant>,
}

fn judge_count(frame: &BoutState) -> usize {
    match frame.mode {
        Mode::Sparring | Mode::TeamSparring if frame.round_kind != RoundKind::FirstTechnical => 4,
        Mode::Tul | Mode::TeamTul if frame.timer.total_seconds() < 3 => 5,
        _ => 0,
    }
}

pub(super) fn same_round(before: &BoutState, after: &BoutState) -> bool {
    before.mode == after.mode
        && before.round == after.round
        && before.round_kind == after.round_kind
        && before.flags.in_break == after.flags.in_break
        && (!matches!(after.mode, Mode::Tul | Mode::TeamTul) || before.timer == after.timer)
}

/// Only one score cell in a single B0 transition can identify a judge. A BC counter
/// may advance for all five handsets. It has no trustworthy judge number.
pub(super) fn changed_judge(before: &BoutState, after: &BoutState) -> Option<JudgeId> {
    let total = judge_count(after);
    if total == 0
        || after.flags.in_break
        || after.flags.extra_timer_running
        || before.team != after.team
    {
        return None;
    }
    let mut changed = None;
    for (old, new) in [(&before.red, &after.red), (&before.blue, &after.blue)] {
        if old.remarks != new.remarks || old.warnings != new.warnings {
            return None;
        }
        for id in JudgeId::ALL {
            let a = old.points[id.index()];
            let b = new.points[id.index()];
            if a == b {
                continue;
            }
            if changed.is_some() || id.index() >= total {
                return None;
            }
            let valid = match total {
                4 => matches!(b.checked_sub(a), Some(1..=3)),
                // Which deduction works depends on the panel level. A judge
                // may zero one card, but a cleared board proves nothing.
                5 => {
                    a <= 100 && b < a && (after.red.points != [0; 5] || after.blue.points != [0; 5])
                }
                _ => false,
            };
            if !valid {
                return None;
            }
            changed = Some(id);
        }
    }
    changed
}

impl HandsetCheck {
    pub(super) fn reset(&mut self, reason: &str) {
        if !matches!(self.phase, Phase::Ready | Phase::Done) {
            self.log_summary(reason);
        }
        *self = Self::default();
    }

    fn log_summary(&self, reason: &str) {
        tracing::info!(
            reason, total = self.total, confirmed = ?self.confirmed, skipped = ?self.skipped,
            unconfirmed = ?JudgeId::ALL[..self.total].iter()
                .filter(|id| !self.confirmed.contains(id)).collect::<Vec<_>>(),
            "panel handset check finished"
        );
    }

    pub(super) fn observe(&mut self, frame: &BoutState, changed: Option<JudgeId>, now: Instant) {
        self.total = judge_count(frame);
        self.expire(now);
        if self.phase != Phase::Waiting {
            return;
        }
        let Some(id) = changed else { return };
        self.actual = Some(id);
        self.deadline = None;
        if self.expected == Some(id) {
            self.confirmed.push(id);
            self.phase = Phase::Matched;
        } else {
            self.phase = Phase::Mismatch;
        }
        tracing::info!(
            expected = ?self.expected, actual = id.number(), outcome = ?self.phase,
            "panel handset check response"
        );
        if self.phase == Phase::Matched && id.index() + 1 == self.total {
            self.finish();
        }
    }

    pub(super) fn expire(&mut self, now: Instant) {
        if self.deadline.is_some_and(|end| now >= end) {
            self.deadline = None;
            self.phase = Phase::Timeout;
            tracing::warn!(expected = ?self.expected, "panel handset check timed out");
        }
    }

    fn finish(&mut self) {
        self.phase = Phase::Done;
        self.expected = None;
        self.actual = None;
        self.deadline = None;
        self.log_summary("completed");
    }

    pub(super) fn act(
        &mut self,
        action: HandsetAction,
        expected: Option<JudgeId>,
        now: Instant,
    ) -> Result<(), CommandError> {
        let stale = || CommandError::new("HandsetCheckChanged", "handset check step changed");
        self.expire(now);
        if self.total == 0 || self.expected != expected {
            return Err(stale());
        }
        let next = match (action, self.phase) {
            (HandsetAction::Start, Phase::Ready | Phase::Done) => {
                self.confirmed.clear();
                self.skipped.clear();
                0
            }
            (HandsetAction::Stop, _) => {
                let total = self.total;
                self.reset("stopped");
                self.total = total;
                return Ok(());
            }
            (HandsetAction::Next, Phase::Matched) => expected.ok_or_else(stale)?.index() + 1,
            (HandsetAction::Retry, Phase::Timeout | Phase::Mismatch) => {
                expected.ok_or_else(stale)?.index()
            }
            (HandsetAction::Skip, Phase::Timeout | Phase::Mismatch) => {
                let id = expected.ok_or_else(stale)?;
                self.skipped.push(id);
                tracing::warn!(judge = id.number(), "panel handset check skipped");
                id.index() + 1
            }
            _ => return Err(stale()),
        };
        if next == self.total {
            self.finish();
        } else {
            self.phase = Phase::Waiting;
            self.expected = Some(JudgeId::ALL[next]);
            self.actual = None;
            self.deadline = Some(now + WINDOW);
            tracing::info!(
                expected = next + 1,
                total = self.total,
                "panel handset check requested"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equipment::{EquipmentState, JudgeLamps, LinkLine};
    use champ_bout::{DeviceEvent, DeviceRaw, LinkEvent};

    fn begin(mode: Mode, now: Instant) -> (JudgeLamps, BoutState) {
        let mut frame = BoutState::blank(mode);
        match mode {
            Mode::Tul | Mode::TeamTul => {
                frame.timer.seconds = 1;
                frame.blue.points = [100; 5];
                frame.red.points = [100; 5];
            }
            _ => frame.flags.main_timer_running = true,
        }
        let mut lamps = JudgeLamps::default();
        lamps.observe(&DeviceEvent::State(frame.clone()), now);
        lamps.check.act(HandsetAction::Start, None, now).unwrap();
        (lamps, frame)
    }

    fn pass(mode: Mode, missing: &[u8], total: usize) {
        let mut now = Instant::now();
        let (mut lamps, mut frame) = begin(mode, now);
        assert_eq!(lamps.check.total, total);
        for &id in &JudgeId::ALL[..total] {
            assert_eq!(lamps.check.expected, Some(id));
            if missing.contains(&id.number()) {
                now += WINDOW;
                lamps.check.expire(now);
                assert_eq!(lamps.check.phase, Phase::Timeout);
                lamps.check.act(HandsetAction::Skip, Some(id), now).unwrap();
            } else {
                frame.red.points[id.index()] = if total == 4 { 1 } else { 98 };
                lamps.observe(&DeviceEvent::State(frame.clone()), now);
                if id.index() + 1 < total {
                    assert_eq!(lamps.check.phase, Phase::Matched);
                    lamps.check.act(HandsetAction::Next, Some(id), now).unwrap();
                }
            }
        }
        assert_eq!(lamps.check.phase, Phase::Done);
        assert_eq!(lamps.check.confirmed.len(), total - missing.len());
        assert_eq!(
            lamps
                .check
                .skipped
                .iter()
                .map(|id| id.number())
                .collect::<Vec<_>>(),
            missing
        );
        assert!(lamps
            .check
            .confirmed
            .iter()
            .all(|id| !missing.contains(&id.number())));
        lamps.check.act(HandsetAction::Start, None, now).unwrap();
        assert!(lamps.check.confirmed.is_empty() && lamps.check.skipped.is_empty());
        assert_eq!(lamps.check.expected, Some(JudgeId::ALL[0]));
    }

    #[test]
    fn tul_logs_three_of_five_or_four_of_five_without_carrying_over_prior_successes() {
        pass(Mode::Tul, &[1, 4], 5);
        pass(Mode::Tul, &[5], 5);
        pass(Mode::Tul, &[], 5);
        pass(Mode::TeamTul, &[3], 5);
    }

    #[test]
    fn sparring_has_four_slots_including_when_only_three_respond() {
        pass(Mode::Sparring, &[2], 4);
        pass(Mode::Sparring, &[], 4);
        pass(Mode::TeamSparring, &[4], 4);
    }

    #[test]
    fn mismatch_and_late_press_require_retry_before_the_next_response() {
        let now = Instant::now();
        let (mut lamps, mut frame) = begin(Mode::Sparring, now);
        let first = Some(JudgeId::ALL[0]);
        frame.blue.points[2] += 1;
        lamps.observe(&DeviceEvent::State(frame.clone()), now);
        assert_eq!(lamps.check.phase, Phase::Mismatch);
        assert_eq!(lamps.check.actual, Some(JudgeId::ALL[2]));
        assert_eq!(lamps.check.expected, first);
        assert!(lamps
            .check
            .act(HandsetAction::Skip, Some(JudgeId::ALL[2]), now)
            .is_err());
        lamps.check.act(HandsetAction::Retry, first, now).unwrap();
        frame.red.points[0] += 1;
        lamps.observe(&DeviceEvent::State(frame.clone()), now + WINDOW);
        assert_eq!(lamps.check.phase, Phase::Timeout);
        assert!(lamps.check.confirmed.is_empty());
        lamps
            .check
            .act(HandsetAction::Retry, first, now + WINDOW)
            .unwrap();
        frame.red.points[0] += 1;
        lamps.observe(&DeviceEvent::State(frame.clone()), now + WINDOW);
        // A second queued press without an explicit request cannot prove judge 2.
        frame.red.points[1] += 1;
        lamps.observe(&DeviceEvent::State(frame), now + WINDOW);
        assert_eq!(lamps.check.confirmed, [JudgeId::ALL[0]]);
        assert_eq!(lamps.check.phase, Phase::Matched);
    }

    #[test]
    fn simulation_bc_reset_penalty_and_ambiguous_frames_are_not_evidence() {
        let now = Instant::now();
        let (lamps, mut frame) = begin(Mode::Tul, now);
        let mut state = EquipmentState {
            lamps,
            ..EquipmentState::default()
        };
        state.simulate(JudgeId::ALL[0]).unwrap();
        state.lamps.observe(
            &DeviceEvent::Raw(DeviceRaw::TulCounters { hex: "01".into() }),
            now,
        );
        for red in [[100; 5], [98, 98, 100, 100, 100], [100; 5], [0; 5]] {
            frame.red.points = red;
            state.lamps.observe(&DeviceEvent::State(frame.clone()), now);
        }
        frame.blue.points[0] = 98;
        frame.blue.warnings += 1;
        state.lamps.observe(&DeviceEvent::State(frame), now);
        assert_eq!(state.lamps.check.phase, Phase::Waiting);
        assert!(state.lamps.active_at(now).is_empty());
        assert!(state.lamps.check.confirmed.is_empty());
        state.set_bout_on_board(true);
        assert!(state.check_handsets(HandsetAction::Start, None).is_err());
        assert_eq!(state.lamps.check.total, 0);
    }

    #[test]
    fn tul_accepts_a_score_reduction_on_the_current_level_including_the_zero_button() {
        let now = Instant::now();
        let (mut lamps, mut frame) = begin(Mode::Tul, now);
        for (index, points) in [0, 98, 95, 90, 0].into_iter().enumerate() {
            frame.red.points[index] = points;
            lamps.observe(&DeviceEvent::State(frame.clone()), now);
            assert_eq!(lamps.check.confirmed.len(), index + 1);
            if index < 4 {
                lamps
                    .check
                    .act(HandsetAction::Next, Some(JudgeId::ALL[index]), now)
                    .unwrap();
            }
        }
        assert_eq!(lamps.check.phase, Phase::Done);
        frame.red.points = [10, 0, 0, 0, 0];
        frame.blue.points = [0; 5];
        let mut cleared = frame.clone();
        cleared.red.points[0] = 0;
        assert_eq!(changed_judge(&frame, &cleared), None);
    }

    #[test]
    fn restart_loss_port_mode_round_or_tul_stage_change_invalidates_the_pass() {
        let now = Instant::now();
        let mut round = BoutState::blank(Mode::Tul);
        round.timer.seconds = 1;
        round.round += 1;
        let mut stage = BoutState::blank(Mode::Tul);
        stage.timer.seconds = 2;
        for event in [
            DeviceEvent::Link(LinkEvent::Restarted),
            DeviceEvent::Link(LinkEvent::Lost),
            DeviceEvent::State(BoutState::blank(Mode::Sparring)),
            DeviceEvent::State(round),
            DeviceEvent::State(stage),
            DeviceEvent::Raw(DeviceRaw::EventsDropped { count: 1 }),
        ] {
            let (mut lamps, mut frame) = begin(Mode::Tul, now);
            frame.red.points[0] = 98;
            lamps.observe(&DeviceEvent::State(frame), now);
            assert_eq!(lamps.check.confirmed.len(), 1);
            lamps.observe(&event, now);
            assert_eq!(lamps.check.phase, Phase::Ready);
            assert!(lamps.check.confirmed.is_empty());
        }
        let (lamps, _) = begin(Mode::Tul, now);
        let mut state = EquipmentState {
            lamps,
            hardware_link: Some(LinkLine::Connected {
                port: "test 1".into(),
            }),
            ..EquipmentState::default()
        };
        state.observe_hardware(
            LinkLine::Connected {
                port: "test 2".into(),
            },
            None,
        );
        assert_eq!(state.handset_check().total, 0);
    }
}
