use serde::{Deserialize, Serialize};

use crate::{
    BoutState, ClockTime, Flags, JudgeId, Mode, RoundKind, Side, SideState, TeamTally, Votes,
};

/// One changed field between two snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Points {
        side: Side,
        judge: JudgeId,
        from: u8,
        to: u8,
    },
    Remarks {
        side: Side,
        from: u8,
        to: u8,
    },
    Warnings {
        side: Side,
        from: u8,
        to: u8,
    },
    Timer {
        from: ClockTime,
        to: ClockTime,
    },
    Round {
        from: u8,
        to: u8,
    },
    RoundKind {
        from: RoundKind,
        to: RoundKind,
    },
    Votes {
        from: Votes,
        to: Votes,
    },
    Flags {
        from: Flags,
        to: Flags,
    },
    Mode {
        from: Mode,
        to: Mode,
    },
    Team {
        from: Option<TeamTally>,
        to: Option<TeamTally>,
    },
}

/// The changed fields of a snapshot pair, in a fixed order: mode, timer, red points
/// (judge 1..5), red remarks, red warnings, the same for blue, round, round kind, votes,
/// flags, team tally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateDiff {
    pub changes: Vec<Change>,
}

/// The first-technical display alternates the round number between 9 and 0.
fn is_first_technical_blink(from: u8, to: u8) -> bool {
    matches!((from, to), (9, 0) | (0, 9))
}

impl StateDiff {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Any points, remarks, warnings, round, round kind or team tally change, except a round
    /// change between 9 and 0 (the first-technical display).
    pub fn touches_scoring(&self) -> bool {
        self.changes.iter().any(|c| match c {
            Change::Points { .. }
            | Change::Remarks { .. }
            | Change::Warnings { .. }
            | Change::RoundKind { .. }
            | Change::Team { .. } => true,
            Change::Round { from, to } => !is_first_technical_blink(*from, *to),
            Change::Timer { .. }
            | Change::Votes { .. }
            | Change::Flags { .. }
            | Change::Mode { .. } => false,
        })
    }

    pub fn timer_went_up(&self) -> bool {
        self.changes
            .iter()
            .any(|c| matches!(c, Change::Timer { from, to } if to > from))
    }

    /// Signed change of one judge's points for one side; 0 when unchanged.
    pub fn point_delta(&self, side: Side, judge: JudgeId) -> i16 {
        self.changes
            .iter()
            .find_map(|c| match c {
                Change::Points {
                    side: s,
                    judge: j,
                    from,
                    to,
                } if *s == side && *j == judge => Some(i16::from(*to) - i16::from(*from)),
                _ => None,
            })
            .unwrap_or(0)
    }
}

fn side_state(state: &BoutState, side: Side) -> &SideState {
    match side {
        Side::Red => &state.red,
        Side::Blue => &state.blue,
    }
}

fn side_state_mut(state: &mut BoutState, side: Side) -> &mut SideState {
    match side {
        Side::Red => &mut state.red,
        Side::Blue => &mut state.blue,
    }
}

pub fn diff(prev: &BoutState, next: &BoutState) -> StateDiff {
    let mut changes = Vec::new();
    if prev.mode != next.mode {
        changes.push(Change::Mode {
            from: prev.mode,
            to: next.mode,
        });
    }
    if prev.timer != next.timer {
        changes.push(Change::Timer {
            from: prev.timer,
            to: next.timer,
        });
    }
    for side in Side::BOTH {
        let (p, n) = (side_state(prev, side), side_state(next, side));
        for judge in JudgeId::ALL {
            let (from, to) = (p.points[judge.index()], n.points[judge.index()]);
            if from != to {
                changes.push(Change::Points {
                    side,
                    judge,
                    from,
                    to,
                });
            }
        }
        if p.remarks != n.remarks {
            changes.push(Change::Remarks {
                side,
                from: p.remarks,
                to: n.remarks,
            });
        }
        if p.warnings != n.warnings {
            changes.push(Change::Warnings {
                side,
                from: p.warnings,
                to: n.warnings,
            });
        }
    }
    if prev.round != next.round {
        changes.push(Change::Round {
            from: prev.round,
            to: next.round,
        });
    }
    if prev.round_kind != next.round_kind {
        changes.push(Change::RoundKind {
            from: prev.round_kind,
            to: next.round_kind,
        });
    }
    if prev.votes != next.votes {
        changes.push(Change::Votes {
            from: prev.votes,
            to: next.votes,
        });
    }
    if prev.flags != next.flags {
        changes.push(Change::Flags {
            from: prev.flags,
            to: next.flags,
        });
    }
    if prev.team != next.team {
        changes.push(Change::Team {
            from: prev.team,
            to: next.team,
        });
    }
    StateDiff { changes }
}

/// Sets each changed field to its `to` value; `from` is ignored.
pub fn apply(prev: &BoutState, d: &StateDiff) -> BoutState {
    let mut state = prev.clone();
    for change in &d.changes {
        match *change {
            Change::Points {
                side, judge, to, ..
            } => side_state_mut(&mut state, side).points[judge.index()] = to,
            Change::Remarks { side, to, .. } => side_state_mut(&mut state, side).remarks = to,
            Change::Warnings { side, to, .. } => side_state_mut(&mut state, side).warnings = to,
            Change::Timer { to, .. } => state.timer = to,
            Change::Round { to, .. } => state.round = to,
            Change::RoundKind { to, .. } => state.round_kind = to,
            Change::Votes { to, .. } => state.votes = to,
            Change::Flags { to, .. } => state.flags = to,
            Change::Mode { to, .. } => state.mode = to,
            Change::Team { to, .. } => state.team = to,
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[test]
    fn diff_of_equal_states_is_empty() {
        let s = BoutState::blank(Mode::Sparring);
        assert!(diff(&s, &s).is_empty());
    }

    #[test]
    fn diff_lists_changed_fields_only() {
        let a = BoutState::blank(Mode::Sparring);
        let mut b = a.clone();
        b.red.points[2] = 3;
        b.timer = ClockTime {
            minutes: 1,
            seconds: 59,
        };
        let d = diff(&a, &b);
        assert_eq!(
            d.changes,
            vec![
                Change::Timer {
                    from: ClockTime::ZERO,
                    to: ClockTime {
                        minutes: 1,
                        seconds: 59
                    }
                },
                Change::Points {
                    side: Side::Red,
                    judge: JudgeId::new(3).unwrap(),
                    from: 0,
                    to: 3
                }
            ]
        );
        assert_eq!(d.point_delta(Side::Red, JudgeId::new(3).unwrap()), 3);
        assert!(d.touches_scoring());
    }

    #[test]
    fn timer_went_up_is_detected() {
        let mut a = BoutState::blank(Mode::Sparring);
        a.timer = ClockTime {
            minutes: 0,
            seconds: 10,
        };
        a.flags.main_timer_running = true;
        let mut b = a.clone();
        b.timer = ClockTime {
            minutes: 2,
            seconds: 0,
        };
        let d = diff(&a, &b);
        assert!(d.timer_went_up());
        assert!(!diff(&b, &a).timer_went_up());
    }

    #[test]
    fn first_technical_round_blink_is_not_scoring() {
        let mut a = BoutState::blank(Mode::Sparring);
        a.round = 9;
        let mut b = a.clone();
        b.round = 0;
        assert!(!diff(&a, &b).touches_scoring());
        b.round = 2;
        assert!(diff(&a, &b).touches_scoring());
    }
}
