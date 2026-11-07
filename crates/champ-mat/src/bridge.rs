//! The journal's results as the bracket's attempts: what a finished bout writes into the bracket.

use champ_bout::{Journal, Outcome, TulCards, Votes, WinBy};
use champ_core::{
    Attempt, AttemptOutcome, AttemptScores, EntryId, JudgeTotal, JudgeTulScore, SideStats,
    SparringScores, TeamBout, TeamBoutResult, Tenths, TulName, TulPass, TulPassKind, TulScore,
    TulSelection, VoteTally, WinMethod,
};

pub fn core_side(s: champ_bout::Side) -> champ_core::Side {
    match s {
        champ_bout::Side::Red => champ_core::Side::Red,
        champ_bout::Side::Blue => champ_core::Side::Blue,
    }
}

/// A team win in the extra bout is recorded by `record_team_extra`, which sets `TeamExtraBout`
/// itself; `MatchScore` is the match's win by its tally.
pub fn win_method(by: WinBy) -> WinMethod {
    match by {
        WinBy::Votes => WinMethod::JudgesVotes,
        WinBy::ExtraRound => WinMethod::ExtraRound,
        WinBy::FirstTechnical => WinMethod::FirstTechnique,
        WinBy::Warnings | WinBy::PenaltySum => WinMethod::OpponentAccumulatedPenalties,
        WinBy::Disqualification => WinMethod::OpponentDisqualified,
        WinBy::NoShow => WinMethod::OpponentNoShow,
        WinBy::EquipmentNotReplaced => WinMethod::OpponentEquipmentNotReplaced,
        WinBy::CoachNotReplaced => WinMethod::OpponentCoachNotReplaced,
        WinBy::MedicalTimeExceeded => WinMethod::OpponentMedicalTimeExceeded,
        WinBy::CannotContinueOpponentAtFault => WinMethod::InjuredByOpponentFault,
        WinBy::CannotContinueOwnFault => WinMethod::OpponentUnableToContinue,
        WinBy::BothInjuredOnPoints => WinMethod::BothInjuredPointsAtStop,
        // T39 d: the side that refuses the doctor or the brigade is disqualified, the other wins.
        WinBy::RefusedOfficials => WinMethod::OpponentRefusedMedicalOrders,
        WinBy::ProtestDecision => WinMethod::ProtestDecision,
        WinBy::MatchScore => WinMethod::TeamVotes,
        WinBy::Operator => WinMethod::ManualEntry,
    }
}

fn tally_of(v: Votes) -> VoteTally {
    VoteTally {
        red: v.red,
        blue: v.blue,
        tie: v.draw,
    }
}

/// The cell a judge's total is shown in: a true score below zero shows as 0, while the tally keeps
/// the vote the true score gave.
fn shown(points: i16) -> u16 {
    u16::try_from(points.max(0)).unwrap_or(0)
}

/// A finished sparring bout. The judges' totals are the true points of the rules layer, penalties
/// already taken off, so the stats are for display only. `winner` of `None` is a tie of the period.
pub fn sparring_attempt(
    seq: u8,
    j: &Journal,
    winner: Option<Outcome>,
    duration_seconds: Option<u16>,
) -> Attempt {
    let scores = match j.derived() {
        Some(d) => {
            let [red, blue] = d.true_points;
            AttemptScores::Sparring(SparringScores {
                judges: red
                    .iter()
                    .zip(&blue)
                    .map(|(&r, &b)| JudgeTotal {
                        red: shown(r),
                        blue: shown(b),
                    })
                    .collect(),
                red: SideStats {
                    warnings: d.warnings[0],
                    remarks: d.remarks[0],
                },
                blue: SideStats {
                    warnings: d.warnings[1],
                    remarks: d.remarks[1],
                },
                tally: tally_of(d.votes),
            })
        }
        None => AttemptScores::None,
    };
    let outcome = match winner {
        Some(o) => AttemptOutcome::Winner {
            side: core_side(o.winner),
            method: win_method(o.by),
        },
        None => AttemptOutcome::Tie,
    };
    Attempt {
        seq,
        scores,
        outcome,
        duration_seconds,
    }
}

/// One performance as a pass of the bracket: five cards in tenths, read from the cards and never
/// from the device's result frame. A gross error is already 0 on the card. A performance of an
/// attempt after the first is a tie-break tul, which counts alone; the performance is found in the
/// journal by its cards, so identical cards of the first attempt and a later one read as the first.
pub fn tul_pass(
    j: &Journal,
    performance: &TulCards,
    red_tul: Option<TulName>,
    blue_tul: Option<TulName>,
    selection: TulSelection,
) -> TulPass {
    let tie_break = j.derived_tul().is_some_and(|m| {
        m.attempts
            .iter()
            .position(|a| a.performances.contains(performance))
            .is_some_and(|attempt| attempt > 0)
    });
    let card = |tenths: u8| TulScore::Single(Tenths::new(u16::from(tenths)));
    let scores = (0u8..)
        .zip(performance.red.iter().zip(&performance.blue))
        .map(|(seat, (&red, &blue))| JudgeTulScore {
            seat,
            red: card(red),
            blue: card(blue),
        })
        .collect();
    TulPass {
        kind: if tie_break {
            TulPassKind::TieBreak
        } else {
            TulPassKind::Regular
        },
        red_tul,
        blue_tul,
        selection,
        scores,
        red_seconds: None,
        blue_seconds: None,
    }
}

/// Fight `seq` of a team match with the votes of the rules layer, counted from the cards, never
/// from the judge-5 cell. The cards of a closed fight are not kept apart, so the judges' totals are
/// empty, as in a hand entry. A fight not closed yet gives an empty tally, which the bracket
/// refuses.
pub fn team_bout(
    seq: u8,
    red_fighter: Option<EntryId>,
    blue_fighter: Option<EntryId>,
    j: &Journal,
) -> TeamBout {
    let votes = j
        .derived_team_match()
        .and_then(|m| {
            usize::from(seq)
                .checked_sub(1)
                .and_then(|i| m.fight_votes.get(i).copied())
        })
        .map_or_else(VoteTally::default, tally_of);
    TeamBout {
        seq,
        red_fighter,
        blue_fighter,
        result: TeamBoutResult::Voted {
            judges: Vec::new(),
            red: SideStats::default(),
            blue: SideStats::default(),
            tally: votes,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use champ_bout::{
        BoutSetup, BoutState, ClockTime, Mode, UnixMillis, ROUND_PRESETS, TEAM_ROUND_PRESETS,
    };
    use champ_core::{BoutKey, Bracket, DivisionEntryId, SlotRef, TulsPerMeeting};

    const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };

    fn two_entrants() -> Bracket {
        let mut b = Bracket::empty(1);
        for i in 0..2u32 {
            b.place_entrant(
                SlotRef {
                    round: 1,
                    position: i,
                },
                DivisionEntryId(i64::from(i) + 1),
            )
            .unwrap();
        }
        b
    }

    fn journal(setup: BoutSetup, states: Vec<BoutState>) -> Journal {
        let mut j = Journal::new();
        j.record_setup(UnixMillis(0), setup);
        for (i, s) in states.into_iter().enumerate() {
            j.record_snapshot(UnixMillis(i as i64 + 1), s);
        }
        j
    }

    fn sparring(red: [u8; 4], blue: [u8; 4], red_penalty: (u8, u8)) -> Journal {
        let mut s = BoutState::blank(Mode::Sparring);
        s.red.points[..4].copy_from_slice(&red);
        s.blue.points[..4].copy_from_slice(&blue);
        s.red.remarks = red_penalty.0;
        s.red.warnings = red_penalty.1;
        s.timer = ClockTime::from_seconds(30);
        journal(BoutSetup::sparring(ROUND_PRESETS[0]), vec![s])
    }

    fn red_wins_by(by: WinBy) -> Option<Outcome> {
        Some(Outcome {
            winner: champ_bout::Side::Red,
            by,
        })
    }

    #[test]
    fn sparring_attempt_passes_the_core_vote_check() {
        let j = sparring([2, 2, 2, 0], [0, 0, 0, 1], (0, 0));
        let attempt = sparring_attempt(1, &j, red_wins_by(WinBy::Votes), Some(120));
        let mut b = two_entrants();
        assert_eq!(
            b.record_attempt(FINAL, attempt.clone()),
            Ok(Some(champ_core::Side::Red))
        );
        let AttemptScores::Sparring(scores) = attempt.scores else {
            panic!("sparring scores expected");
        };
        assert_eq!(
            scores.tally,
            VoteTally {
                red: 3,
                blue: 1,
                tie: 0
            }
        );
        assert_eq!(attempt.duration_seconds, Some(120));
    }

    #[test]
    fn penalties_are_in_the_scores() {
        // Three each on every card, red has a warning: true points 2 : 3, all four for blue.
        let j = sparring([3; 4], [3; 4], (0, 1));
        let attempt = sparring_attempt(1, &j, None, None);
        let AttemptScores::Sparring(scores) = &attempt.scores else {
            panic!("sparring scores expected");
        };
        assert!(scores
            .judges
            .iter()
            .all(|t| *t == JudgeTotal { red: 2, blue: 3 }));
        assert_eq!(scores.red.warnings, 1);
        assert_eq!(
            scores.tally,
            VoteTally {
                red: 0,
                blue: 4,
                tie: 0
            }
        );
    }

    #[test]
    fn a_true_score_below_zero_keeps_its_vote() {
        let j = sparring([0; 4], [0; 4], (0, 1));
        let AttemptScores::Sparring(scores) = sparring_attempt(1, &j, None, None).scores else {
            panic!("sparring scores expected");
        };
        assert_eq!(scores.judges[0], JudgeTotal { red: 0, blue: 0 });
        assert_eq!(scores.tally.blue, 4);
    }

    #[test]
    fn tied_period_is_a_tie_attempt() {
        let j = sparring([2, 2, 0, 0], [0, 0, 2, 2], (0, 0));
        let attempt = sparring_attempt(2, &j, None, None);
        assert_eq!(attempt.outcome, AttemptOutcome::Tie);
        let mut b = two_entrants();
        assert_eq!(b.record_attempt(FINAL, attempt), Ok(None));
    }

    fn tul_board(seconds: u8, attempt: u8, red: [u8; 5], blue: [u8; 5]) -> BoutState {
        let mut s = BoutState::blank(Mode::TeamTul);
        s.timer = ClockTime {
            minutes: 0,
            seconds,
        };
        s.round = attempt;
        s.red.points = red;
        s.blue.points = blue;
        s
    }

    fn team_tul(states: Vec<BoutState>) -> Journal {
        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(Mode::TeamTul)
            .with_tuls(1);
        journal(setup, states)
    }

    fn performance(j: &Journal, attempt: usize) -> TulCards {
        j.derived_tul().unwrap().attempts[attempt].performances[0].clone()
    }

    fn pass_of(j: &Journal, attempt: usize) -> TulPass {
        tul_pass(
            j,
            &performance(j, attempt),
            None,
            None,
            TulSelection::Manual,
        )
    }

    #[test]
    fn tul_pass_has_five_scores() {
        let j = team_tul(vec![
            tul_board(1, 1, [90, 100, 100, 100, 80], [100; 5]),
            tul_board(3, 1, [90, 100, 100, 100, 0], [100, 100, 100, 100, 0]),
        ]);
        let pass = pass_of(&j, 0);
        assert_eq!(pass.kind, TulPassKind::Regular);
        assert_eq!(pass.scores.len(), 5);
        assert_eq!(
            pass.scores.iter().map(|s| s.seat).collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4]
        );
        assert_eq!(pass.scores[0].red, TulScore::Single(Tenths::new(90)));
        // Judge 5 comes from the stage, not from the result frame's 00.
        assert_eq!(pass.scores[4].red, TulScore::Single(Tenths::new(80)));
        assert_eq!(pass.scores[4].blue, TulScore::Single(Tenths::new(100)));
    }

    #[test]
    fn gross_error_zeroes_the_whole_team_tul_score() {
        use champ_bout::tul::JudgeTulScore as Card;
        // A gross error and a level-two deduction on one card: the card is 0, not 100 - 5.
        let gross = Card {
            presses: [[0, 0, 1], [1, 0, 0]],
            restored_deduction: 0,
        };
        assert!(gross.is_gross());
        let zero = gross.value(Mode::TeamTul);
        assert_eq!(zero, 0);
        let j = team_tul(vec![tul_board(1, 1, [zero, 100, 100, 100, 100], [100; 5])]);
        let pass = pass_of(&j, 0);
        assert_eq!(pass.scores[0].red, TulScore::Single(Tenths::new(0)));
        assert_eq!(pass.scores[1].red, TulScore::Single(Tenths::new(100)));
        let mut b = two_entrants();
        assert!(b
            .record_tul_pass(FINAL, 1, pass, TulsPerMeeting::One)
            .is_ok());
    }

    #[test]
    fn a_tie_break_tul_counts_alone() {
        // Attempt 1 ties two judges apiece; judge 3 has blue ahead by 5 over it.
        let j = team_tul(vec![
            tul_board(1, 1, [100, 100, 90, 90, 100], [90, 90, 95, 100, 100]),
            tul_board(3, 1, [100, 100, 90, 90, 0], [90, 90, 95, 100, 0]),
            tul_board(1, 2, [100, 100, 100, 100, 100], [95, 95, 95, 100, 100]),
            tul_board(3, 2, [100, 100, 100, 100, 0], [95, 95, 95, 100, 0]),
        ]);
        let (first, second) = (pass_of(&j, 0), pass_of(&j, 1));
        assert_eq!(first.kind, TulPassKind::Regular);
        assert_eq!(second.kind, TulPassKind::TieBreak);
        let mut b = two_entrants();
        let status = b
            .record_tul_pass(FINAL, 1, first, TulsPerMeeting::One)
            .unwrap();
        assert!(matches!(status, champ_core::TulMeetingStatus::Tied { .. }));
        b.record_tul_pass(FINAL, 2, second, TulsPerMeeting::One)
            .unwrap();
        // The tie-break alone gives red three judges; added to attempt 1, judge 3 would be blue's.
        assert_eq!(b.bout(FINAL).unwrap().winner, Some(champ_core::Side::Red));
    }

    fn fight(round: u8, red: [u8; 4], blue: [u8; 4], tally_cell: (u8, u8)) -> BoutState {
        let mut s = BoutState::blank(Mode::TeamSparring);
        s.red.points[..4].copy_from_slice(&red);
        s.blue.points[..4].copy_from_slice(&blue);
        s.round = round;
        s.timer = ClockTime::ZERO;
        // The judge-5 cells show the device's own tally.
        s.red.points[4] = tally_cell.0;
        s.blue.points[4] = tally_cell.1;
        s
    }

    #[test]
    fn team_bout_uses_computed_tally_not_the_cell() {
        let setup = BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring);
        // Fight 1: red 3, blue 1 by the cards; the device's cell claims 15 : 0.
        let j = journal(setup, vec![fight(1, [1, 1, 1, 0], [0, 0, 0, 1], (15, 0))]);
        let bout = team_bout(1, Some(EntryId(7)), None, &j);
        assert_eq!(bout.red_fighter, Some(EntryId(7)));
        let TeamBoutResult::Voted { tally, judges, .. } = &bout.result else {
            panic!("a voted fight expected");
        };
        assert_eq!(
            *tally,
            VoteTally {
                red: 3,
                blue: 1,
                tie: 0
            }
        );
        assert!(judges.is_empty());
        let mut b = two_entrants();
        b.start_team_match(FINAL, None, None, 0, 0, 0).unwrap();
        b.record_team_bout(FINAL, bout).unwrap();
    }

    #[test]
    fn every_win_by_has_a_method() {
        let all = [
            (WinBy::Votes, WinMethod::JudgesVotes),
            (WinBy::ExtraRound, WinMethod::ExtraRound),
            (WinBy::FirstTechnical, WinMethod::FirstTechnique),
            (WinBy::Warnings, WinMethod::OpponentAccumulatedPenalties),
            (WinBy::PenaltySum, WinMethod::OpponentAccumulatedPenalties),
            (WinBy::Disqualification, WinMethod::OpponentDisqualified),
            (WinBy::NoShow, WinMethod::OpponentNoShow),
            (
                WinBy::EquipmentNotReplaced,
                WinMethod::OpponentEquipmentNotReplaced,
            ),
            (WinBy::CoachNotReplaced, WinMethod::OpponentCoachNotReplaced),
            (
                WinBy::MedicalTimeExceeded,
                WinMethod::OpponentMedicalTimeExceeded,
            ),
            (
                WinBy::CannotContinueOpponentAtFault,
                WinMethod::InjuredByOpponentFault,
            ),
            (
                WinBy::CannotContinueOwnFault,
                WinMethod::OpponentUnableToContinue,
            ),
            (
                WinBy::BothInjuredOnPoints,
                WinMethod::BothInjuredPointsAtStop,
            ),
            (
                WinBy::RefusedOfficials,
                WinMethod::OpponentRefusedMedicalOrders,
            ),
            (WinBy::ProtestDecision, WinMethod::ProtestDecision),
            (WinBy::MatchScore, WinMethod::TeamVotes),
            (WinBy::Operator, WinMethod::ManualEntry),
        ];
        for (by, method) in all {
            assert_eq!(win_method(by), method, "{by:?}");
        }
        assert_eq!(core_side(champ_bout::Side::Blue), champ_core::Side::Blue);
    }
}
