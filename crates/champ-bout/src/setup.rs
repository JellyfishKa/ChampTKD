//! Bout setup: modes, presets, rule durations and validation.

use serde::{Deserialize, Serialize};

use crate::guesses::EXTRA_TIMER_DEFAULT_INDEX;
use crate::penalties::RemarkDeduction;
use crate::team::{fighters_clear, is_idle_frame};
use crate::types::{BoutState, ClockTime, Mode, RoundKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RoundPreset {
    pub seconds: u16,
    pub rounds: u8,
}

/// F1 cycle order, from the manual.
pub const ROUND_PRESETS: [RoundPreset; 7] = [
    RoundPreset {
        seconds: 120,
        rounds: 2,
    },
    RoundPreset {
        seconds: 90,
        rounds: 2,
    },
    RoundPreset {
        seconds: 60,
        rounds: 2,
    },
    RoundPreset {
        seconds: 120,
        rounds: 1,
    },
    RoundPreset {
        seconds: 90,
        rounds: 1,
    },
    RoundPreset {
        seconds: 60,
        rounds: 1,
    },
    RoundPreset {
        seconds: 180,
        rounds: 1,
    },
];

/// Team sparring presets (spec section 7, index in 5:AE).
pub const TEAM_ROUND_PRESETS: [RoundPreset; 3] = [
    RoundPreset {
        seconds: 60,
        rounds: 5,
    },
    RoundPreset {
        seconds: 90,
        rounds: 5,
    },
    RoundPreset {
        seconds: 120,
        rounds: 5,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExtraTimerPreset {
    pub equipment_seconds: u16,
    pub doctor_seconds: u16,
}

impl ExtraTimerPreset {
    /// Service board indicator "9ED": E is the equipment digit, D the doctor digit (1 = 60 s,
    /// 2 = 120 s).
    pub fn indicator(self) -> &'static str {
        match (self.equipment_seconds, self.doctor_seconds) {
            (60, 60) => "911",
            (60, 120) => "912",
            (120, 60) => "921",
            (120, 120) => "922",
            _ => "900",
        }
    }
}

/// F3 cycle order, as (equipment, doctor), from the capture's journal 16:17.
pub const EXTRA_TIMER_PRESETS: [ExtraTimerPreset; 4] = [
    ExtraTimerPreset {
        equipment_seconds: 60,
        doctor_seconds: 60,
    },
    ExtraTimerPreset {
        equipment_seconds: 120,
        doctor_seconds: 60,
    },
    ExtraTimerPreset {
        equipment_seconds: 60,
        doctor_seconds: 120,
    },
    ExtraTimerPreset {
        equipment_seconds: 120,
        doctor_seconds: 120,
    },
];

pub const BREAK_SECONDS_FULL: u16 = 60;
pub const BREAK_SECONDS_HALF: u16 = 30;
/// Extra round length (T32 a, spec section 7).
pub const EXTRA_ROUND_SECONDS: u16 = 60;
/// Team extra bout length (T32 b.ii).
pub const TEAM_EXTRA_BOUT_SECONDS: u16 = 120;
/// The firmware clamps points to 0-99.
pub const MAX_POINTS: u8 = 99;

// 09-judging-rules 2.6: rule durations, independent of firmware presets.
pub const RULE_NO_SHOW_SECONDS: u16 = 60;
pub const RULE_COACH_SECONDS: u16 = 120;
/// Cumulative per bout.
pub const RULE_MEDICAL_SECONDS: u16 = 180;
pub const RULE_EQUIPMENT_SECONDS: u16 = 180;

/// The firmware knows only `Standard` (09 sections 2.2, 2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuleSet {
    Standard,
    FullLight,
    LightLow,
}

/// Spec section 5 [З]; the rules say 4 per member, the setting decides.
pub const DEFAULT_MISSING_MEMBER_PENALTY: u8 = 5;
/// 09 section 5.1: the minimum team is 3.
pub const MAX_MISSING_MEMBERS: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamSetup {
    pub missing_member_penalty: u8,
    pub red_missing: u8,
    pub blue_missing: u8,
}

impl Default for TeamSetup {
    fn default() -> Self {
        TeamSetup {
            missing_member_penalty: DEFAULT_MISSING_MEMBER_PENALTY,
            red_missing: 0,
            blue_missing: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    pub name: String,
    pub club: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoutSetup {
    pub red: Participant,
    pub blue: Participant,
    pub category: String,
    pub bout_number: u16,
    pub mode: Mode,
    pub rules: RuleSet,
    pub round_seconds: u16,
    pub rounds: u8,
    pub break_seconds: u16,
    pub extra_timers: ExtraTimerPreset,
    pub tuls_per_meeting: u8,
    pub team: TeamSetup,
    /// Read in full-light and light-low by the rules layer only; the engine, like the box, takes
    /// every set. Missing in a journal written before it: `EachTime`.
    #[serde(default)]
    pub remark_deduction: RemarkDeduction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum SetupError {
    #[error("round length {0} s is outside 1..=5999")]
    RoundSecondsOutOfRange(u16),
    #[error("round count {0} is outside 1..=9")]
    RoundsOutOfRange(u8),
    #[error("break length {0} s is outside 0..=5999")]
    BreakSecondsOutOfRange(u16),
    #[error("team sparring needs exactly 5 rounds, got {0}")]
    TeamSparringNeedsFiveRounds(u8),
    #[error("tuls per meeting {0} is outside 1..=2")]
    TulsPerMeetingOutOfRange(u8),
    #[error("full-light and light-low rules are for personal sparring only")]
    RuleSetNeedsSparringMode,
    #[error("{0} missing team members; at most 2 are allowed")]
    TooManyMissingMembers(u8),
}

impl BoutSetup {
    pub fn sparring(preset: RoundPreset) -> BoutSetup {
        BoutSetup {
            red: Participant {
                name: String::new(),
                club: String::new(),
            },
            blue: Participant {
                name: String::new(),
                club: String::new(),
            },
            category: String::new(),
            bout_number: 0,
            mode: Mode::Sparring,
            rules: RuleSet::Standard,
            round_seconds: preset.seconds,
            rounds: preset.rounds,
            break_seconds: BREAK_SECONDS_FULL,
            extra_timers: EXTRA_TIMER_PRESETS[EXTRA_TIMER_DEFAULT_INDEX],
            tuls_per_meeting: 1,
            team: TeamSetup::default(),
            remark_deduction: RemarkDeduction::EachTime,
        }
    }

    pub fn with_mode(mut self, mode: Mode) -> BoutSetup {
        self.mode = mode;
        self
    }

    pub fn with_rules(mut self, rules: RuleSet) -> BoutSetup {
        self.rules = rules;
        self
    }

    pub fn with_tuls(mut self, tuls: u8) -> BoutSetup {
        self.tuls_per_meeting = tuls;
        self
    }

    pub fn with_remark_deduction(mut self, deduction: RemarkDeduction) -> BoutSetup {
        self.remark_deduction = deduction;
        self
    }

    pub fn validate(&self) -> Result<(), SetupError> {
        if !self.mode.is_tul_like() && !(1..=5999).contains(&self.round_seconds) {
            return Err(SetupError::RoundSecondsOutOfRange(self.round_seconds));
        }
        if !(1..=9).contains(&self.rounds) {
            return Err(SetupError::RoundsOutOfRange(self.rounds));
        }
        if self.mode == Mode::TeamSparring && self.rounds != 5 {
            return Err(SetupError::TeamSparringNeedsFiveRounds(self.rounds));
        }
        if self.break_seconds > 5999 {
            return Err(SetupError::BreakSecondsOutOfRange(self.break_seconds));
        }
        if matches!(self.mode, Mode::Tul | Mode::TeamTul)
            && !(1..=2).contains(&self.tuls_per_meeting)
        {
            return Err(SetupError::TulsPerMeetingOutOfRange(self.tuls_per_meeting));
        }
        if self.rules != RuleSet::Standard && self.mode != Mode::Sparring {
            return Err(SetupError::RuleSetNeedsSparringMode);
        }
        if self.mode == Mode::TeamSparring {
            let worst = self.team.red_missing.max(self.team.blue_missing);
            if worst > MAX_MISSING_MEMBERS {
                return Err(SetupError::TooManyMissingMembers(worst));
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetupDifference {
    /// Tell the operator to press F2 until the service board shows this code.
    Mode {
        expected_code: &'static str,
        shown: Mode,
    },
    /// Tell the operator to press F1 until the board shows this.
    RoundTime {
        expected: ClockTime,
        shown: ClockTime,
    },
    Rounds {
        expected: u8,
        shown: u8,
    },
}

/// Compares an idle board with the bout. Empty when they agree or when `state` is not idle. Between
/// sparring and team only the time and rounds of a proven team idle are compared, because a cleared
/// team box reads like sparring (06-team 63.439). Press counts are never given: firmware differs.
pub fn setup_differences(setup: &BoutSetup, state: &BoutState) -> Vec<SetupDifference> {
    let idle = !state.flags.main_timer_running
        && !state.flags.extra_timer_running
        && !state.flags.in_break
        && state.round_kind == RoundKind::Regular
        && fighters_clear(state);
    if !idle {
        return Vec::new();
    }
    let team_pair = matches!(
        (setup.mode, state.mode),
        (
            Mode::Sparring | Mode::TeamSparring,
            Mode::Sparring | Mode::TeamSparring
        )
    );
    if setup.mode != state.mode {
        if team_pair {
            return Vec::new();
        }
        return vec![SetupDifference::Mode {
            expected_code: setup.mode.indicator(),
            shown: state.mode,
        }];
    }
    if setup.mode.is_tul_like() {
        return Vec::new();
    }
    if setup.mode == Mode::TeamSparring && !is_idle_frame(state, setup) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let expected = ClockTime {
        minutes: (setup.round_seconds / 60) as u8,
        seconds: (setup.round_seconds % 60) as u8,
    };
    if state.timer != expected {
        out.push(SetupDifference::RoundTime {
            expected,
            shown: state.timer,
        });
    }
    if state.round != setup.rounds {
        out.push(SetupDifference::Rounds {
            expected: setup.rounds,
            shown: state.round,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_manual() {
        assert_eq!(
            ROUND_PRESETS.map(|p| (p.seconds, p.rounds)),
            [
                (120, 2),
                (90, 2),
                (60, 2),
                (120, 1),
                (90, 1),
                (60, 1),
                (180, 1)
            ]
        );
        assert_eq!(
            TEAM_ROUND_PRESETS.map(|p| (p.seconds, p.rounds)),
            [(60, 5), (90, 5), (120, 5)]
        );
        assert_eq!(
            EXTRA_TIMER_PRESETS.map(|p| p.indicator()),
            ["911", "921", "912", "922"]
        );
        assert_eq!(EXTRA_TIMER_PRESETS[2].doctor_seconds, 120);
        assert_eq!(
            ExtraTimerPreset {
                equipment_seconds: 30,
                doctor_seconds: 30
            }
            .indicator(),
            "900"
        );
    }

    #[test]
    fn rule_durations_match_09() {
        assert_eq!(
            (
                RULE_NO_SHOW_SECONDS,
                RULE_COACH_SECONDS,
                RULE_MEDICAL_SECONDS,
                RULE_EQUIPMENT_SECONDS
            ),
            (60, 120, 180, 180)
        );
    }

    #[test]
    fn default_sparring_setup_is_valid() {
        let s = BoutSetup::sparring(ROUND_PRESETS[0]);
        assert_eq!(s.validate(), Ok(()));
        assert_eq!(s.rules, RuleSet::Standard);
        assert_eq!(s.team.missing_member_penalty, 5);
        assert_eq!(s.tuls_per_meeting, 1);
        assert_eq!(s.break_seconds, BREAK_SECONDS_FULL);
        assert_eq!(s.extra_timers, EXTRA_TIMER_PRESETS[0]);
    }

    #[test]
    fn team_sparring_requires_five_rounds() {
        let s = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamSparring);
        assert_eq!(
            s.validate(),
            Err(SetupError::TeamSparringNeedsFiveRounds(2))
        );
        assert_eq!(
            BoutSetup::sparring(TEAM_ROUND_PRESETS[0])
                .with_mode(Mode::TeamSparring)
                .validate(),
            Ok(())
        );
    }

    #[test]
    fn out_of_range_values_rejected() {
        let mut s = BoutSetup::sparring(ROUND_PRESETS[0]);
        s.round_seconds = 0;
        assert_eq!(s.validate(), Err(SetupError::RoundSecondsOutOfRange(0)));
        let mut s = BoutSetup::sparring(ROUND_PRESETS[0]);
        s.rounds = 10;
        assert_eq!(s.validate(), Err(SetupError::RoundsOutOfRange(10)));
        let mut s = BoutSetup::sparring(ROUND_PRESETS[0]);
        s.break_seconds = 6000;
        assert_eq!(s.validate(), Err(SetupError::BreakSecondsOutOfRange(6000)));
    }

    #[test]
    fn tul_ignores_round_seconds() {
        let mut s = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul);
        s.round_seconds = 0;
        assert_eq!(s.validate(), Ok(()));
    }

    #[test]
    fn tuls_per_meeting_is_one_or_two() {
        assert_eq!(
            BoutSetup::sparring(ROUND_PRESETS[0])
                .with_mode(Mode::Tul)
                .with_tuls(2)
                .validate(),
            Ok(())
        );
        assert_eq!(
            BoutSetup::sparring(ROUND_PRESETS[0])
                .with_mode(Mode::TeamTul)
                .with_tuls(3)
                .validate(),
            Err(SetupError::TulsPerMeetingOutOfRange(3))
        );
    }

    #[test]
    fn full_light_needs_sparring_mode() {
        assert_eq!(
            BoutSetup::sparring(ROUND_PRESETS[0])
                .with_rules(RuleSet::FullLight)
                .validate(),
            Ok(())
        );
        assert_eq!(
            BoutSetup::sparring(ROUND_PRESETS[0])
                .with_rules(RuleSet::LightLow)
                .with_mode(Mode::Tul)
                .validate(),
            Err(SetupError::RuleSetNeedsSparringMode)
        );
    }

    #[test]
    fn tells_which_mode_to_set_by_its_code() {
        let want = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul);
        let mut shown = BoutState::blank(Mode::Sparring);
        shown.timer = ClockTime {
            minutes: 2,
            seconds: 0,
        };
        shown.round = 2;
        assert_eq!(
            setup_differences(&want, &shown),
            vec![SetupDifference::Mode {
                expected_code: "717",
                shown: Mode::Sparring
            }]
        );
    }

    #[test]
    fn tells_the_time_when_the_mode_agrees() {
        let want = BoutSetup::sparring(ROUND_PRESETS[2]);
        let mut shown = BoutState::blank(Mode::Sparring);
        shown.timer = ClockTime {
            minutes: 2,
            seconds: 0,
        };
        shown.round = 2;
        assert_eq!(
            setup_differences(&want, &shown),
            vec![SetupDifference::RoundTime {
                expected: ClockTime {
                    minutes: 1,
                    seconds: 0
                },
                shown: ClockTime {
                    minutes: 2,
                    seconds: 0
                }
            }]
        );
    }

    #[test]
    fn says_nothing_during_a_bout() {
        let want = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul);
        let mut shown = BoutState::blank(Mode::Sparring);
        shown.flags.main_timer_running = true;
        assert!(setup_differences(&want, &shown).is_empty());
    }

    #[test]
    fn rounds_differ_and_agreeing_boards_are_silent() {
        let want = BoutSetup::sparring(ROUND_PRESETS[0]);
        let mut shown = BoutState::blank(Mode::Sparring);
        shown.timer = ClockTime {
            minutes: 2,
            seconds: 0,
        };
        shown.round = 1;
        assert_eq!(
            setup_differences(&want, &shown),
            vec![SetupDifference::Rounds {
                expected: 2,
                shown: 1
            }]
        );
        shown.round = 2;
        assert!(setup_differences(&want, &shown).is_empty());
    }

    #[test]
    fn a_cleared_team_box_reads_like_sparring_and_is_not_compared() {
        let want = BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring);
        let shown = BoutState::blank(Mode::Sparring);
        assert!(setup_differences(&want, &shown).is_empty());
    }

    #[test]
    fn too_many_missing_members_rejected() {
        let mut s = BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring);
        s.team.red_missing = 3;
        assert_eq!(s.validate(), Err(SetupError::TooManyMissingMembers(3)));
    }
}
