//! Judges' votes and sparring penalties (09 §2.3, §2.4).
use serde::{Deserialize, Serialize};

use crate::{FlRemarkDeduction, SparringVariant};

/// Red is the upper slot of a pair (09 §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Side {
    Red,
    Blue,
}

impl Side {
    pub fn other(self) -> Side {
        match self {
            Side::Red => Side::Blue,
            Side::Blue => Side::Red,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Vote {
    Red,
    Blue,
    Tie,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
pub struct VoteTally {
    pub red: u8,
    pub blue: u8,
    pub tie: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum VoteDecision {
    Winner(Side),
    Tie,
}

impl VoteTally {
    pub fn from_votes(votes: &[Vote]) -> VoteTally {
        let mut tally = VoteTally::default();
        for vote in votes {
            match vote {
                Vote::Red => tally.red = tally.red.saturating_add(1),
                Vote::Blue => tally.blue = tally.blue.saturating_add(1),
                Vote::Tie => tally.tie = tally.tie.saturating_add(1),
            }
        }
        tally
    }

    /// Winner = strictly more votes than the opponent and at least two; everything else is a tie.
    pub fn decision(self) -> VoteDecision {
        if self.red > self.blue && self.red >= 2 {
            VoteDecision::Winner(Side::Red)
        } else if self.blue > self.red && self.blue >= 2 {
            VoteDecision::Winner(Side::Blue)
        } else {
            VoteDecision::Tie
        }
    }
}

pub fn vote_from_points(red: i32, blue: i32) -> Vote {
    match red.cmp(&blue) {
        std::cmp::Ordering::Greater => Vote::Red,
        std::cmp::Ordering::Less => Vote::Blue,
        std::cmp::Ordering::Equal => Vote::Tie,
    }
}

/// Raw points from one side judge, before deductions.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
pub struct JudgeTotal {
    pub red: u16,
    pub blue: u16,
}

/// Warnings (предупреждения) and remarks (замечания) of one side.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
pub struct SideStats {
    pub warnings: u8,
    pub remarks: u8,
}

pub fn deduction(stats: SideStats, variant: SparringVariant, rule: FlRemarkDeduction) -> u16 {
    let warnings = u16::from(stats.warnings);
    let sets = u16::from(stats.remarks / 3);
    match variant {
        SparringVariant::Standard => sets + warnings,
        SparringVariant::FullLight | SparringVariant::LightLow => match rule {
            FlRemarkDeduction::EachTime => sets + warnings,
            FlRemarkDeduction::Once => sets.min(1) + warnings,
        },
    }
}

pub fn penalties_disqualify(stats: SideStats, variant: SparringVariant) -> bool {
    match variant {
        SparringVariant::Standard => stats.warnings >= 3,
        SparringVariant::FullLight | SparringVariant::LightLow => {
            u16::from(stats.warnings) + u16::from(stats.remarks / 3) >= 3
        }
    }
}

/// Net points = raw − deduction; they may be negative (spec §5).
pub fn sparring_tally(
    judges: &[JudgeTotal],
    red: SideStats,
    blue: SideStats,
    variant: SparringVariant,
    rule: FlRemarkDeduction,
) -> VoteTally {
    let red_cut = i32::from(deduction(red, variant, rule));
    let blue_cut = i32::from(deduction(blue, variant, rule));
    let votes: Vec<Vote> = judges
        .iter()
        .map(|j| vote_from_points(i32::from(j.red) - red_cut, i32::from(j.blue) - blue_cut))
        .collect();
    VoteTally::from_votes(&votes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FlRemarkDeduction, SparringVariant, DEFAULT_FL_REMARK_DEDUCTION};

    fn t(red: u8, tie: u8, blue: u8) -> VoteTally {
        VoteTally { red, blue, tie }
    }
    #[test]
    fn four_judges_need_more_votes_and_at_least_two() {
        use VoteDecision::*;
        assert_eq!(t(3, 0, 1).decision(), Winner(Side::Red));
        assert_eq!(t(1, 0, 3).decision(), Winner(Side::Blue));
        assert_eq!(t(2, 2, 0).decision(), Winner(Side::Red));
        assert_eq!(t(2, 1, 1).decision(), Winner(Side::Red));
        assert_eq!(t(1, 3, 0).decision(), Tie);
        assert_eq!(t(0, 3, 1).decision(), Tie);
        for tied in [t(0, 4, 0), t(1, 2, 1), t(2, 0, 2)] {
            assert_eq!(tied.decision(), Tie);
        }
    }
    #[test]
    fn five_judges_use_the_same_rule() {
        assert_eq!(t(2, 2, 1).decision(), VoteDecision::Winner(Side::Red));
        assert_eq!(t(3, 0, 2).decision(), VoteDecision::Winner(Side::Red));
        assert_eq!(t(1, 4, 0).decision(), VoteDecision::Tie);
        assert_eq!(t(2, 1, 2).decision(), VoteDecision::Tie);
    }
    #[test]
    fn standard_penalties() {
        use SparringVariant::Standard as S;
        let o = DEFAULT_FL_REMARK_DEDUCTION;
        assert_eq!(
            deduction(
                SideStats {
                    warnings: 1,
                    remarks: 2
                },
                S,
                o
            ),
            1
        );
        assert_eq!(
            deduction(
                SideStats {
                    warnings: 1,
                    remarks: 3
                },
                S,
                o
            ),
            2
        );
        assert!(!penalties_disqualify(
            SideStats {
                warnings: 2,
                remarks: 9
            },
            S
        ));
        assert!(penalties_disqualify(
            SideStats {
                warnings: 3,
                remarks: 0
            },
            S
        ));
    }
    #[test]
    fn full_light_remarks_add_up_to_disqualification() {
        for v in [SparringVariant::FullLight, SparringVariant::LightLow] {
            assert!(penalties_disqualify(
                SideStats {
                    warnings: 2,
                    remarks: 3
                },
                v
            ));
            assert!(penalties_disqualify(
                SideStats {
                    warnings: 0,
                    remarks: 9
                },
                v
            ));
            assert!(!penalties_disqualify(
                SideStats {
                    warnings: 1,
                    remarks: 5
                },
                v
            ));
        }
    }
    #[test]
    fn full_light_remark_point_is_deducted_every_time_by_default() {
        assert_eq!(DEFAULT_FL_REMARK_DEDUCTION, FlRemarkDeduction::EachTime);
        for v in [SparringVariant::FullLight, SparringVariant::LightLow] {
            for (remarks, points) in [(2, 0), (3, 1), (5, 1), (6, 2), (8, 2)] {
                assert_eq!(
                    deduction(
                        SideStats {
                            warnings: 0,
                            remarks
                        },
                        v,
                        FlRemarkDeduction::EachTime
                    ),
                    points
                );
            }
            assert_eq!(
                deduction(
                    SideStats {
                        warnings: 1,
                        remarks: 6
                    },
                    v,
                    FlRemarkDeduction::EachTime
                ),
                3
            );
            assert_eq!(
                deduction(
                    SideStats {
                        warnings: 1,
                        remarks: 6
                    },
                    v,
                    FlRemarkDeduction::Once
                ),
                2
            );
        }
    }
    #[test]
    fn tally_uses_net_points_which_may_go_negative() {
        let j = [JudgeTotal { red: 0, blue: 0 }; 4];
        let tally = sparring_tally(
            &j,
            SideStats {
                warnings: 1,
                remarks: 0,
            },
            SideStats::default(),
            SparringVariant::Standard,
            DEFAULT_FL_REMARK_DEDUCTION,
        );
        assert_eq!(tally, t(0, 0, 4));
    }
    #[test]
    fn tally_counts_each_judge_separately() {
        let j = [
            JudgeTotal { red: 3, blue: 5 },
            JudgeTotal { red: 3, blue: 4 },
            JudgeTotal { red: 3, blue: 5 },
            JudgeTotal { red: 4, blue: 3 },
        ];
        assert_eq!(
            sparring_tally(
                &j,
                SideStats::default(),
                SideStats::default(),
                SparringVariant::Standard,
                DEFAULT_FL_REMARK_DEDUCTION
            ),
            t(1, 0, 3)
        );
    }
}
