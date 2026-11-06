//! Value types of the bout model: time, sides, judges, modes and the board state.

use serde::{Deserialize, Serialize};

/// Firmware ticks since engine creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Ticks(pub u64);

/// 100 ticks are one firmware second (07-firmware-analysis section 3).
pub const TICKS_PER_SECOND: u64 = 100;
/// Real length of one tick in nanoseconds; UIs convert wall clock time with this.
pub const TICK_NANOS: u64 = 9_947_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Side {
    Red,
    Blue,
}

impl Side {
    pub const BOTH: [Side; 2] = [Side::Red, Side::Blue];

    pub fn other(self) -> Side {
        match self {
            Side::Red => Side::Blue,
            Side::Blue => Side::Red,
        }
    }

    /// Red 0, Blue 1.
    pub fn index(self) -> usize {
        match self {
            Side::Red => 0,
            Side::Blue => 1,
        }
    }
}

pub const JUDGE_COUNT: usize = 5;

/// Judge number 1..=5. Deserialization rejects anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct JudgeId(u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("judge number {0} is outside 1..=5")]
pub struct JudgeIdOutOfRange(pub u8);

impl JudgeId {
    pub const ALL: [JudgeId; JUDGE_COUNT] =
        [JudgeId(1), JudgeId(2), JudgeId(3), JudgeId(4), JudgeId(5)];

    pub fn new(n: u8) -> Option<JudgeId> {
        (1..=JUDGE_COUNT as u8).contains(&n).then_some(JudgeId(n))
    }

    /// Zero-based index 0..=4.
    pub fn index(self) -> usize {
        usize::from(self.0 - 1)
    }

    /// Judge number 1..=5.
    pub fn number(self) -> u8 {
        self.0
    }
}

impl TryFrom<u8> for JudgeId {
    type Error = JudgeIdOutOfRange;

    fn try_from(n: u8) -> Result<JudgeId, JudgeIdOutOfRange> {
        JudgeId::new(n).ok_or(JudgeIdOutOfRange(n))
    }
}

impl From<JudgeId> for u8 {
    fn from(j: JudgeId) -> u8 {
        j.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TulLevel {
    One,
    Two,
    Three,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Mode {
    Sparring,
    Tul,
    TeamTul,
    TraditionalSparring,
    TeamSparring,
}

impl Mode {
    /// Mode code shown on the service board (02-modes).
    pub fn indicator(self) -> &'static str {
        match self {
            Mode::Sparring => "000",
            Mode::Tul => "717",
            Mode::TeamTul => "818",
            Mode::TraditionalSparring => "919",
            // Not recorded on the service board.
            Mode::TeamSparring => "9 60",
        }
    }

    /// F2 cycle order.
    pub fn next(self) -> Mode {
        match self {
            Mode::Sparring => Mode::Tul,
            Mode::Tul => Mode::TeamTul,
            Mode::TeamTul => Mode::TraditionalSparring,
            Mode::TraditionalSparring => Mode::TeamSparring,
            Mode::TeamSparring => Mode::Sparring,
        }
    }

    pub fn is_tul_like(self) -> bool {
        matches!(self, Mode::Tul | Mode::TeamTul | Mode::TraditionalSparring)
    }

    pub fn tul_levels(self) -> &'static [TulLevel] {
        match self {
            Mode::Tul => &[TulLevel::One, TulLevel::Two, TulLevel::Three],
            Mode::TeamTul | Mode::TraditionalSparring => &[TulLevel::One, TulLevel::Two],
            Mode::Sparring | Mode::TeamSparring => &[],
        }
    }

    pub fn level_indicator(self, level: TulLevel) -> Option<&'static str> {
        match (self, level) {
            (Mode::Tul, TulLevel::One) => Some("717"),
            (Mode::Tul, TulLevel::Two) => Some("727"),
            (Mode::Tul, TulLevel::Three) => Some("737"),
            (Mode::TeamTul, TulLevel::One) => Some("818"),
            (Mode::TeamTul, TulLevel::Two) => Some("828"),
            (Mode::TraditionalSparring, TulLevel::One) => Some("919"),
            (Mode::TraditionalSparring, TulLevel::Two) => Some("929"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ClockTime {
    pub minutes: u8,
    pub seconds: u8,
}

impl ClockTime {
    pub const ZERO: ClockTime = ClockTime {
        minutes: 0,
        seconds: 0,
    };

    /// Caps at 99:59.
    pub fn from_seconds(s: u16) -> ClockTime {
        let s = s.min(5999);
        ClockTime {
            minutes: (s / 60) as u8,
            seconds: (s % 60) as u8,
        }
    }

    pub fn total_seconds(self) -> u16 {
        u16::from(self.minutes) * 60 + u16::from(self.seconds)
    }
}

/// Sparring: judge's points (cell 5 unused). Tul-like: judge's score in tenths
/// (100 = 10.0; up to 200 when a two-tul sum is shown).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SideState {
    pub points: [u8; JUDGE_COUNT],
    pub remarks: u8,
    pub warnings: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RoundKind {
    Regular,
    Extra,
    FirstTechnical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Votes {
    pub red: u8,
    pub draw: u8,
    pub blue: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Flags {
    pub in_break: bool,
    pub main_timer_running: bool,
    pub extra_timer_running: bool,
}

/// Sums of judges' votes across fights (09-judging-rules 5.2). `draws` is kept but never decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TeamTally {
    pub red: u8,
    pub blue: u8,
    pub draws: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoutState {
    pub mode: Mode,
    pub timer: ClockTime,
    pub red: SideState,
    pub blue: SideState,
    /// Fight number in TeamSparring (6 = extra bout); tul number in tul-like modes. Before the first
    /// `Start` of a sparring bout the number of rounds or fights; 1 while a tied final round waits for
    /// the extra round; 9 and 0 alternating while the first technical waits, a steady 0 while it runs.
    pub round: u8,
    pub round_kind: RoundKind,
    pub votes: Votes,
    pub flags: Flags,
    /// Some only in TeamSparring. The judge-5 cell of each side shows it at every moment (`06-team`).
    pub team: Option<TeamTally>,
}

impl BoutState {
    /// Timer 0:00, everything zero, round 1, Regular; `team` is Some(zeros) iff TeamSparring.
    pub fn blank(mode: Mode) -> BoutState {
        let side = SideState {
            points: [0; JUDGE_COUNT],
            remarks: 0,
            warnings: 0,
        };
        BoutState {
            mode,
            timer: ClockTime::ZERO,
            red: side,
            blue: side,
            round: 1,
            round_kind: RoundKind::Regular,
            votes: Votes {
                red: 0,
                draw: 0,
                blue: 0,
            },
            flags: Flags {
                in_break: false,
                main_timer_running: false,
                extra_timer_running: false,
            },
            team: (mode == Mode::TeamSparring).then_some(TeamTally {
                red: 0,
                blue: 0,
                draws: 0,
            }),
        }
    }

    /// The judge-5 cells of a team match show the tally.
    pub(crate) fn show_team_tally(&mut self) {
        if let Some(tally) = self.team {
            self.red.points[JUDGE_COUNT - 1] = tally.red;
            self.blue.points[JUDGE_COUNT - 1] = tally.blue;
        }
    }

    pub fn side(&self, s: Side) -> &SideState {
        match s {
            Side::Red => &self.red,
            Side::Blue => &self.blue,
        }
    }

    pub fn side_mut(&mut self, s: Side) -> &mut SideState {
        match s {
            Side::Red => &mut self.red,
            Side::Blue => &mut self.blue,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SoundCue {
    PowerOn,
    FrameFromPc,
    RoundStart,
    Stop,
    LastSeconds,
    TechPauseEnd,
    EquipmentEnd,
    DoctorEnd,
    TulA,
    TulB,
    TulC,
    TulD,
    Silence,
}

impl SoundCue {
    /// The sound code of the firmware table (07-firmware-analysis, 4.5).
    pub fn device_code(self) -> u8 {
        match self {
            SoundCue::Silence => 0x00,
            SoundCue::TechPauseEnd => 0xD0,
            SoundCue::EquipmentEnd => 0xD2,
            SoundCue::DoctorEnd => 0xD3,
            SoundCue::Stop => 0xD4,
            SoundCue::RoundStart => 0xD5,
            SoundCue::PowerOn => 0xD7,
            SoundCue::LastSeconds => 0xD8,
            SoundCue::FrameFromPc => 0xD9,
            SoundCue::TulA => 0xDA,
            SoundCue::TulB => 0xDB,
            SoundCue::TulC => 0xDC,
            SoundCue::TulD => 0xDD,
        }
    }

    /// Inverse of [`SoundCue::device_code`]; D1 and D6 are unassigned.
    pub fn from_device_code(code: u8) -> Option<SoundCue> {
        Some(match code {
            0x00 => SoundCue::Silence,
            0xD0 => SoundCue::TechPauseEnd,
            0xD2 => SoundCue::EquipmentEnd,
            0xD3 => SoundCue::DoctorEnd,
            0xD4 => SoundCue::Stop,
            0xD5 => SoundCue::RoundStart,
            0xD7 => SoundCue::PowerOn,
            0xD8 => SoundCue::LastSeconds,
            0xD9 => SoundCue::FrameFromPc,
            0xDA => SoundCue::TulA,
            0xDB => SoundCue::TulB,
            0xDC => SoundCue::TulC,
            0xDD => SoundCue::TulD,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_codes_match_firmware_table() {
        assert_eq!(SoundCue::Stop.device_code(), 0xD4);
        assert_eq!(SoundCue::LastSeconds.device_code(), 0xD8);
        assert_eq!(SoundCue::Silence.device_code(), 0);
        let all = [
            SoundCue::PowerOn,
            SoundCue::FrameFromPc,
            SoundCue::RoundStart,
            SoundCue::Stop,
            SoundCue::LastSeconds,
            SoundCue::TechPauseEnd,
            SoundCue::EquipmentEnd,
            SoundCue::DoctorEnd,
            SoundCue::TulA,
            SoundCue::TulB,
            SoundCue::TulC,
            SoundCue::TulD,
            SoundCue::Silence,
        ];
        for c in all {
            assert_eq!(SoundCue::from_device_code(c.device_code()), Some(c));
        }
        assert_eq!(SoundCue::from_device_code(0xD1), None);
        assert_eq!(SoundCue::from_device_code(0xD6), None);
    }

    #[test]
    fn clock_time_from_seconds() {
        assert_eq!(
            ClockTime::from_seconds(125),
            ClockTime {
                minutes: 2,
                seconds: 5
            }
        );
        assert_eq!(
            ClockTime::from_seconds(6000),
            ClockTime {
                minutes: 99,
                seconds: 59
            }
        );
        assert_eq!(ClockTime::from_seconds(90).total_seconds(), 90);
    }

    #[test]
    fn judge_id_range() {
        assert!(JudgeId::new(0).is_none());
        assert!(JudgeId::new(6).is_none());
        assert_eq!(JudgeId::new(5).unwrap().index(), 4);
        assert_eq!(JudgeId::new(5).unwrap().number(), 5);
    }

    #[test]
    fn judge_id_deserialize_validates_range() {
        assert_eq!(
            serde_json::from_str::<JudgeId>("3").unwrap(),
            JudgeId::new(3).unwrap()
        );
        assert!(serde_json::from_str::<JudgeId>("9").is_err());
        assert!(serde_json::from_str::<JudgeId>("0").is_err());
        assert_eq!(
            serde_json::to_string(&JudgeId::new(2).unwrap()).unwrap(),
            "2"
        );
    }

    #[test]
    fn side_helpers() {
        assert_eq!(Side::Red.other(), Side::Blue);
        assert_eq!(Side::Blue.other(), Side::Red);
        assert_eq!((Side::Red.index(), Side::Blue.index()), (0, 1));
        assert_eq!(Side::BOTH, [Side::Red, Side::Blue]);
    }

    #[test]
    fn mode_cycle_and_indicators() {
        let mut m = Mode::Sparring;
        let mut seen = vec![];
        for _ in 0..5 {
            seen.push(m.indicator());
            m = m.next();
        }
        assert_eq!(seen, ["000", "717", "818", "919", "9 60"]);
        assert_eq!(m, Mode::Sparring);
    }

    #[test]
    fn level_indicators_per_manual() {
        let codes = |m: Mode| {
            m.tul_levels()
                .iter()
                .map(|l| m.level_indicator(*l).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(codes(Mode::Tul), ["717", "727", "737"]);
        assert_eq!(codes(Mode::TeamTul), ["818", "828"]);
        assert_eq!(codes(Mode::TraditionalSparring), ["919", "929"]);
        assert!(Mode::Sparring.tul_levels().is_empty());
        assert_eq!(Mode::TeamSparring.level_indicator(TulLevel::One), None);
    }

    #[test]
    fn tul_like_modes() {
        assert!(Mode::Tul.is_tul_like());
        assert!(Mode::TeamTul.is_tul_like());
        assert!(Mode::TraditionalSparring.is_tul_like());
        assert!(!Mode::Sparring.is_tul_like());
        assert!(!Mode::TeamSparring.is_tul_like());
    }

    #[test]
    fn blank_state() {
        let s = BoutState::blank(Mode::Sparring);
        assert_eq!(s.round, 1);
        assert_eq!(s.timer, ClockTime::ZERO);
        assert_eq!(s.team, None);
        assert_eq!(
            BoutState::blank(Mode::TeamSparring).team,
            Some(TeamTally {
                red: 0,
                blue: 0,
                draws: 0
            })
        );
    }

    #[test]
    fn side_accessors() {
        let mut s = BoutState::blank(Mode::Sparring);
        s.side_mut(Side::Blue).warnings = 2;
        assert_eq!(s.side(Side::Blue).warnings, 2);
        assert_eq!(s.side(Side::Red).warnings, 0);
    }

    #[test]
    fn state_serde_round_trip() {
        let s = BoutState::blank(Mode::Tul);
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<BoutState>(&j).unwrap(), s);
    }

    #[test]
    fn judge_id_error_serde_round_trip() {
        let e = JudgeIdOutOfRange(9);
        let j = serde_json::to_string(&e).unwrap();
        assert_eq!(serde_json::from_str::<JudgeIdOutOfRange>(&j).unwrap(), e);
    }
}
