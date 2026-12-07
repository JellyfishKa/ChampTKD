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
    TulButton, Votes, JUDGE_COUNT, TUL_START_TENTHS,
};
use serde::{Deserialize, Serialize};

const MAX_SPARRING_POINTS: u8 = 99;
const WARNINGS_TO_DISQUALIFY: u8 = 3;

/// Where a judge's card comes from on a mat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum JudgeSource {
    /// Follows the mat's primary device (Rachok in Hardware mode, software engine in Manual/Emulator).
    #[default]
    Default,
    /// Overridden by a connected phone remote (or screen fallback) even while Rachok is active.
    Phone,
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
    /// Overridden sparring points `[Red, Blue][judge_idx]`.
    sparring_points: [[u8; JUDGE_COUNT]; 2],
    /// Overridden tul cards `[Red, Blue][judge_idx]`.
    tul_cards: [[JudgeTulScore; JUDGE_COUNT]; 2],
}

impl HybridOverlay {
    pub fn config(&self) -> HybridConfig {
        self.config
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
            self.seed_judge_from_base(judge);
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
        self.sparring_points = [[0; JUDGE_COUNT]; 2];
        self.tul_cards = [[JudgeTulScore::default(); JUDGE_COUNT]; 2];
    }

    /// Applies an incoming frame from the underlying device, resetting phone cards if the device
    /// started a new phase/round/tul, and returns the merged state.
    pub fn apply_base(&mut self, base: BoutState) -> BoutState {
        if let Some(prev) = self.last_base.as_ref() {
            if should_reset_cards(prev, &base, &self.config) {
                self.sparring_points = [[0; JUDGE_COUNT]; 2];
                self.tul_cards = [[JudgeTulScore::default(); JUDGE_COUNT]; 2];
            }
        }
        self.last_base = Some(base);
        self.merge_current()
            .expect("last_base was just set to Some")
    }

    /// Applies a judge button press from a phone (or operator screen) to an overridden seat and
    /// returns the updated merged `BoutState` (or `None` if ignored by phase/mode rules).
    pub fn press(&mut self, judge: JudgeId, button: JudgeButton) -> Option<BoutState> {
        if !self.config.is_overridden(judge) {
            return None;
        }
        let base = self.last_base.as_ref()?;
        let idx = judge.index();
        if base.mode.is_tul_like() {
            // Level 0 (0.2 / 0.5 / Gross) matches individual Tul and Team/Traditional level 1.
            let level_idx = 0usize;
            let changed = match button {
                JudgeButton::Tul { performer, button } => {
                    let b = tul_button_index(button);
                    let card = &mut self.tul_cards[performer.index()][idx];
                    card.presses[level_idx][b] = card.presses[level_idx][b].saturating_add(1);
                    true
                }
                JudgeButton::TulCancel { performer, button } => {
                    let b = tul_button_index(button);
                    let card = &mut self.tul_cards[performer.index()][idx];
                    if card.presses[level_idx][b] > 0 {
                        card.presses[level_idx][b] -= 1;
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            };
            if !changed {
                return None;
            }
        } else {
            // Sparring / TeamSparring: Judge 5 never votes; ignore presses during breaks or extra pauses.
            if judge == JudgeId::ALL[4] || base.flags.in_break || base.flags.extra_timer_running {
                return None;
            }
            let changed = match button {
                JudgeButton::Point { side, value } if (1..=3).contains(&value) => {
                    let cell = &mut self.sparring_points[side.index()][idx];
                    let next = cell.saturating_add(value).min(MAX_SPARRING_POINTS);
                    let did = next != *cell;
                    *cell = next;
                    did
                }
                JudgeButton::Cancel { side, value } if (1..=3).contains(&value) => {
                    let cell = &mut self.sparring_points[side.index()][idx];
                    let next = cell.saturating_sub(value);
                    let did = next != *cell;
                    *cell = next;
                    did
                }
                _ => false,
            };
            if !changed {
                return None;
            }
        }
        self.merge_current()
    }

    fn seed_judge_from_base(&mut self, judge: JudgeId) {
        let Some(base) = self.last_base.as_ref() else {
            return;
        };
        let idx = judge.index();
        if base.mode.is_tul_like() {
            for side in [Side::Red, Side::Blue] {
                let current = base.side(side).points[idx];
                let deduction = if current == 0
                    && base.red.points == [0; JUDGE_COUNT]
                    && base.blue.points == [0; JUDGE_COUNT]
                {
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

    fn merge_current(&self) -> Option<BoutState> {
        let base = self.last_base.as_ref()?;
        if !self.config.any_overridden() {
            return Some(base.clone());
        }
        let mut merged = base.clone();
        let blank_tul = merged.mode.is_tul_like()
            && merged.red.points == [0; JUDGE_COUNT]
            && merged.blue.points == [0; JUDGE_COUNT]
            && merged.timer.minutes == 0
            && merged.timer.seconds == 0;

        for judge in JudgeId::ALL {
            if !self.config.is_overridden(judge) {
                continue;
            }
            let idx = judge.index();
            if merged.mode.is_tul_like() {
                if !blank_tul || self.has_tul_press(idx) {
                    merged.red.points[idx] = self.tul_cards[0][idx].value(merged.mode);
                    merged.blue.points[idx] = self.tul_cards[1][idx].value(merged.mode);
                }
            } else {
                merged.red.points[idx] = self.sparring_points[0][idx];
                merged.blue.points[idx] = self.sparring_points[1][idx];
            }
        }

        merged.votes = recompute_votes(&merged, base.votes);
        Some(merged)
    }

    fn has_tul_press(&self, idx: usize) -> bool {
        self.tul_cards[0][idx].presses != [[0; 3]; 2]
            || self.tul_cards[1][idx].presses != [[0; 3]; 2]
    }
}

fn tul_button_index(button: TulButton) -> usize {
    match button {
        TulButton::B1 => 0,
        TulButton::B2 => 1,
        TulButton::B3 => 2,
    }
}

fn recompute_votes(state: &BoutState, fallback: Votes) -> Votes {
    if state.mode.is_tul_like() {
        if state.red.points == [0; JUDGE_COUNT] && state.blue.points == [0; JUDGE_COUNT] {
            return fallback;
        }
        let mut votes = Votes {
            red: 0,
            draw: 0,
            blue: 0,
        };
        for judge in JudgeId::ALL {
            let i = judge.index();
            match state.red.points[i].cmp(&state.blue.points[i]) {
                std::cmp::Ordering::Greater => votes.red += 1,
                std::cmp::Ordering::Equal => votes.draw += 1,
                std::cmp::Ordering::Less => votes.blue += 1,
            }
        }
        votes
    } else if state.red.warnings >= WARNINGS_TO_DISQUALIFY
        || state.blue.warnings >= WARNINGS_TO_DISQUALIFY
    {
        // Preserve hardware disqualification votes (4-0-0 / 0-0-4).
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
        // Stage transition (e.g. 0:01 -> 0:02 or 0:03 -> 0:01) resets the board for the next tul.
        if prev.timer != next.timer
            && next.timer.minutes == 0
            && matches!(next.timer.seconds, 0..=2)
        {
            return true;
        }
        // Hardware cleared all non-overridden cards back to 10.0 after deductions were entered.
        let prev_had_deduction = JudgeId::ALL.into_iter().any(|j| {
            !config.is_overridden(j)
                && (prev.red.points[j.index()] < TUL_START_TENTHS
                    || prev.blue.points[j.index()] < TUL_START_TENTHS)
        });
        let next_all_start = JudgeId::ALL.into_iter().all(|j| {
            config.is_overridden(j)
                || (next.red.points[j.index()] == TUL_START_TENTHS
                    && next.blue.points[j.index()] == TUL_START_TENTHS)
        });
        return prev_had_deduction && next_all_start;
    }
    // Sparring / TeamSparring: round-kind transition (Regular -> Extra -> FirstTechnical) or full clear.
    if prev.round_kind != next.round_kind {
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
        let judges_to_check = |j: JudgeId| {
            !config.is_overridden(j)
                && !(next.mode == champ_bout::Mode::TeamSparring && j == JudgeId::ALL[4])
        };
        let non_overridden_zero = JudgeId::ALL.into_iter().all(|j| {
            !judges_to_check(j)
                || (next.red.points[j.index()] == 0 && next.blue.points[j.index()] == 0)
        });
        let prev_had_activity = prev.flags.main_timer_running
            || prev.flags.in_break
            || prev.flags.extra_timer_running
            || prev.round != next.round
            || prev.red.remarks > 0
            || prev.blue.remarks > 0
            || prev.red.warnings > 0
            || prev.blue.warnings > 0
            || prev.timer != next.timer
            || JudgeId::ALL.into_iter().any(|j| {
                judges_to_check(j)
                    && (prev.red.points[j.index()] > 0 || prev.blue.points[j.index()] > 0)
            });
        if non_overridden_zero && prev_had_activity {
            return true;
        }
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
}
