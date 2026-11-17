//! The journal's results as the bracket's attempts: what a finished bout writes into the bracket.

use champ_bout::{decide, Journal, Outcome, RoundKind, Votes, WinBy, TEAM_EXTRA_BOUT_ROUND};
use champ_core::{
    Attempt, AttemptOutcome, AttemptScores, EntryId, JudgeTotal, JudgeTulScore, SideStats,
    SparringScores, TeamBout, TeamBoutResult, TeamExtraBout, TeamExtraResult, Tenths, TulName,
    TulPass, TulPassKind, TulScore, TulSelection, VoteTally, WinMethod,
};

/// The number the first technique after a tied extra bout takes among a team match's extra
/// records: the one after the extra bout's.
pub const TEAM_FIRST_TECHNIQUE_SEQ: u8 = TEAM_EXTRA_BOUT_ROUND + 1;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BridgeError {
    #[error("fight {0} of the team match is not closed in the journal")]
    FightNotClosed(u8),
}

/// A finished sparring bout, stored as core documents it: the judges' totals are the raw points of
/// the period with the penalties beside them in the stats, and the tally is the rules layer's votes
/// on the true points. For a disqualification the tally is the four votes of the loss and does not
/// follow the cards. A first-technical period compares raw cells, so its stats are left empty.
/// `winner` of `None` is a tie of the period.
pub fn sparring_attempt(
    seq: u8,
    j: &Journal,
    winner: Option<Outcome>,
    duration_seconds: Option<u16>,
) -> Attempt {
    let scores = match j.derived() {
        Some(d) => {
            let [red, blue] = d.raw_points;
            let first_technical = j
                .last_state()
                .is_some_and(|s| s.round_kind == RoundKind::FirstTechnical);
            let stats = |side: usize| {
                if first_technical {
                    SideStats::default()
                } else {
                    SideStats {
                        warnings: d.warnings[side],
                        remarks: d.remarks[side],
                    }
                }
            };
            AttemptScores::Sparring(SparringScores {
                judges: red
                    .iter()
                    .zip(&blue)
                    .map(|(&red, &blue)| JudgeTotal { red, blue })
                    .collect(),
                red: stats(0),
                blue: stats(1),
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
/// attempt after the first is a tie-break tul, which counts alone. The performance is named by its
/// place in `derived_tul`; one that is not there gives a pass with no scores, which the bracket
/// refuses.
pub fn tul_pass(
    j: &Journal,
    attempt_index: usize,
    performance_index: usize,
    red_tul: Option<TulName>,
    blue_tul: Option<TulName>,
    selection: TulSelection,
) -> TulPass {
    let performance = j.derived_tul().and_then(|m| {
        m.attempts
            .get(attempt_index)?
            .performances
            .get(performance_index)
            .cloned()
    });
    let card = |tenths: u8| TulScore::Single(Tenths::new(u16::from(tenths)));
    let scores = performance
        .iter()
        .flat_map(|p| (0u8..).zip(p.red.iter().zip(&p.blue)))
        .map(|(seat, (&red, &blue))| JudgeTulScore {
            seat,
            red: card(red),
            blue: card(blue),
        })
        .collect();
    TulPass {
        kind: if attempt_index > 0 {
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

/// Fight number `seq` of a team match with the votes of the rules layer, counted from the cards,
/// never from the judge-5 cell. The fight is found by its number, which the board may skip or
/// repeat; one not closed in the journal is an error. The cards of a closed fight are not kept
/// apart, so the judges' totals are empty, as in a hand entry.
pub fn team_bout(
    seq: u8,
    red_fighter: Option<EntryId>,
    blue_fighter: Option<EntryId>,
    j: &Journal,
) -> Result<TeamBout, BridgeError> {
    let votes = j
        .derived_team_match()
        .and_then(|m| {
            let at = m.fight_numbers.iter().rposition(|&n| n == seq)?;
            m.fight_votes.get(at).copied()
        })
        .map(tally_of)
        .ok_or(BridgeError::FightNotClosed(seq))?;
    Ok(TeamBout {
        seq,
        red_fighter,
        blue_fighter,
        result: TeamBoutResult::Voted {
            judges: Vec::new(),
            red: SideStats::default(),
            blue: SideStats::default(),
            tally: votes,
        },
    })
}

/// The extra bout of a team match as `record_team_extra` takes it, with the fighters the coaches
/// chose: fight `TEAM_EXTRA_BOUT_ROUND` by its votes, counted from the cards. When those votes tie
/// and the match has a winner, the first technique decided it: a second record,
/// `TEAM_FIRST_TECHNIQUE_SEQ`, won by the match's winner. An extra bout not closed in the journal
/// is an error.
pub fn team_extra_bouts(
    red_fighter: EntryId,
    blue_fighter: EntryId,
    j: &Journal,
) -> Result<Vec<TeamExtraBout>, BridgeError> {
    let not_closed = BridgeError::FightNotClosed(TEAM_EXTRA_BOUT_ROUND);
    let m = j.derived_team_match().ok_or(not_closed)?;
    let at = m
        .fight_numbers
        .iter()
        .rposition(|&n| n == TEAM_EXTRA_BOUT_ROUND)
        .ok_or(not_closed)?;
    let votes = *m.fight_votes.get(at).ok_or(not_closed)?;
    let record = |seq, result| TeamExtraBout {
        seq,
        red_fighter,
        blue_fighter,
        result,
    };
    let mut out = vec![record(
        TEAM_EXTRA_BOUT_ROUND,
        TeamExtraResult::Votes {
            judges: Vec::new(),
            red: SideStats::default(),
            blue: SideStats::default(),
            tally: tally_of(votes),
        },
    )];
    if let (None, Some(winner)) = (decide(votes), m.winner) {
        out.push(record(
            TEAM_FIRST_TECHNIQUE_SEQ,
            TeamExtraResult::FirstTechnique {
                winner: core_side(winner),
            },
        ));
    }
    Ok(out)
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

    /// Core recomputes the votes from the stored attempt: they must be the stored tally.
    fn assert_recomputes(scores: &SparringScores) {
        assert_eq!(
            champ_core::sparring_tally(
                &scores.judges,
                scores.red,
                scores.blue,
                champ_core::SparringVariant::Standard,
                champ_core::DEFAULT_FL_REMARK_DEDUCTION,
            ),
            scores.tally
        );
    }

    fn scores_of(j: &Journal) -> SparringScores {
        let AttemptScores::Sparring(scores) = sparring_attempt(1, j, None, None).scores else {
            panic!("sparring scores expected");
        };
        scores
    }

    #[test]
    fn penalties_are_beside_the_raw_scores() {
        // Three each on every card, red has a warning: true points 2 : 3, all four for blue.
        let scores = scores_of(&sparring([3; 4], [3; 4], (0, 1)));
        assert!(scores
            .judges
            .iter()
            .all(|t| *t == JudgeTotal { red: 3, blue: 3 }));
        assert_eq!(scores.red.warnings, 1);
        assert_eq!(
            scores.tally,
            VoteTally {
                red: 0,
                blue: 4,
                tie: 0
            }
        );
        assert_recomputes(&scores);
    }

    #[test]
    fn a_warning_that_changes_a_vote_is_not_taken_off_twice() {
        // Raw 4 : 3, a warning on red: true 3 : 3, a tied vote at every judge.
        let scores = scores_of(&sparring([4; 4], [3; 4], (0, 1)));
        assert_eq!(scores.judges[0], JudgeTotal { red: 4, blue: 3 });
        assert_eq!(
            scores.tally,
            VoteTally {
                red: 0,
                blue: 0,
                tie: 4
            }
        );
        assert_recomputes(&scores);
    }

    #[test]
    fn a_true_score_below_zero_keeps_its_vote() {
        // Raw 0 : 0, a warning on red: true -1 : 0.
        let scores = scores_of(&sparring([0; 4], [0; 4], (0, 1)));
        assert_eq!(scores.judges[0], JudgeTotal { red: 0, blue: 0 });
        assert_eq!(scores.tally.blue, 4);
        assert_recomputes(&scores);
    }

    #[test]
    fn full_light_with_once_stores_what_core_counts_with_once() {
        // Red 2 on judge 1, six remarks: under `Once` judge 1 stays Red's.
        let mut s = BoutState::blank(Mode::Sparring);
        s.red.points[0] = 2;
        s.red.remarks = 6;
        s.timer = ClockTime::from_seconds(30);
        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_rules(champ_bout::RuleSet::FullLight)
            .with_remark_deduction(champ_bout::RemarkDeduction::Once);
        let scores = scores_of(&journal(setup, vec![s]));
        assert_eq!(
            scores.tally,
            VoteTally {
                red: 1,
                blue: 3,
                tie: 0
            }
        );
        assert_eq!(
            champ_core::sparring_tally(
                &scores.judges,
                scores.red,
                scores.blue,
                champ_core::SparringVariant::FullLight,
                champ_core::FlRemarkDeduction::Once,
            ),
            scores.tally
        );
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

    fn pass_of(j: &Journal, attempt: usize) -> TulPass {
        tul_pass(j, attempt, 0, None, None, TulSelection::Manual)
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
        let bout = team_bout(1, Some(EntryId(7)), None, &j).unwrap();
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

    fn team_journal(fights: Vec<BoutState>) -> Journal {
        let setup = BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring);
        journal(setup, fights)
    }

    fn tally_of_bout(bout: &TeamBout) -> VoteTally {
        let TeamBoutResult::Voted { tally, .. } = &bout.result else {
            panic!("a voted fight expected");
        };
        *tally
    }

    #[test]
    fn a_skipped_fight_number_is_not_the_next_fight() {
        // Frames of fights 1 and 3 only: fight 2 was never closed, and fight 3 is not second.
        let j = team_journal(vec![
            fight(1, [1, 1, 1, 0], [0, 0, 0, 1], (0, 0)),
            fight(3, [0, 0, 0, 1], [1, 1, 1, 0], (0, 0)),
        ]);
        assert_eq!(
            team_bout(2, None, None, &j),
            Err(BridgeError::FightNotClosed(2))
        );
        let third = team_bout(3, None, None, &j).unwrap();
        assert_eq!(
            tally_of_bout(&third),
            VoteTally {
                red: 1,
                blue: 3,
                tie: 0
            }
        );
        let first = team_bout(1, None, None, &j).unwrap();
        assert_eq!(tally_of_bout(&first).red, 3);
    }

    #[test]
    fn a_number_taken_back_does_not_leave_an_older_fight_behind() {
        // 1, 2, 3, 2, 3: the board went back, so only the redone fights 2 and 3 are the match.
        let j = team_journal(vec![
            fight(1, [1, 1, 1, 0], [0, 0, 0, 1], (0, 0)),
            fight(2, [1, 1, 1, 0], [0, 0, 0, 1], (0, 0)),
            fight(3, [1, 1, 1, 0], [0, 0, 0, 1], (0, 0)),
            fight(2, [0, 0, 0, 1], [1, 1, 1, 0], (0, 0)),
            fight(3, [0, 0, 0, 1], [1, 1, 1, 0], (0, 0)),
        ]);
        assert_eq!(
            team_bout(1, None, None, &j),
            Err(BridgeError::FightNotClosed(1))
        );
        let second = team_bout(2, None, None, &j).unwrap();
        assert_eq!(tally_of_bout(&second).blue, 3);
    }

    /// Five fights at two votes apiece: the match is level and goes to the extra bout.
    fn level_match() -> Vec<BoutState> {
        (1..=5)
            .map(|round| fight(round, [1, 1, 0, 0], [0, 0, 1, 1], (0, 0)))
            .collect()
    }

    fn started_team_final(j: &Journal) -> Bracket {
        let mut b = two_entrants();
        b.start_team_match(FINAL, None, None, 0, 0, 0).unwrap();
        for seq in 1..=5 {
            b.record_team_bout(FINAL, team_bout(seq, None, None, j).unwrap())
                .unwrap();
        }
        assert!(matches!(
            b.team_match_status(FINAL).unwrap(),
            champ_core::TeamMatchStatus::NeedsExtraBout { .. }
        ));
        b
    }

    #[test]
    fn the_extra_bout_of_a_team_match_decides_it_through_record_team_extra() {
        let mut frames = level_match();
        frames.push(fight(6, [1, 1, 1, 0], [0, 0, 0, 1], (0, 0)));
        let j = team_journal(frames);
        let extra = team_extra_bouts(EntryId(3), EntryId(8), &j).unwrap();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].seq, TEAM_EXTRA_BOUT_ROUND);
        assert_eq!(
            (extra[0].red_fighter, extra[0].blue_fighter),
            (EntryId(3), EntryId(8))
        );
        let mut b = started_team_final(&j);
        let status = b.record_team_extra(FINAL, extra[0].clone()).unwrap();
        assert!(matches!(
            status,
            champ_core::TeamMatchStatus::Decided {
                side: champ_core::Side::Red,
                method: WinMethod::TeamExtraBout,
                ..
            }
        ));
        assert_eq!(b.bout(FINAL).unwrap().winner, Some(champ_core::Side::Red));
    }

    #[test]
    fn a_tied_extra_bout_is_followed_by_the_first_technique() {
        let mut frames = level_match();
        frames.push(fight(6, [1, 1, 0, 0], [0, 0, 1, 1], (0, 0)));
        let mut action = fight(6, [0; 4], [0; 4], (0, 0));
        action.round_kind = RoundKind::FirstTechnical;
        action.round = 0;
        frames.push(action.clone());
        let mut scored = action;
        scored.blue.points[..2].copy_from_slice(&[1, 1]);
        frames.push(scored);
        let j = team_journal(frames);
        assert_eq!(
            j.derived_team_match().unwrap().winner,
            Some(champ_bout::Side::Blue)
        );
        let extra = team_extra_bouts(EntryId(3), EntryId(8), &j).unwrap();
        assert_eq!(
            extra.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![TEAM_EXTRA_BOUT_ROUND, TEAM_FIRST_TECHNIQUE_SEQ]
        );
        let mut b = started_team_final(&j);
        for record in extra {
            b.record_team_extra(FINAL, record).unwrap();
        }
        assert_eq!(b.bout(FINAL).unwrap().winner, Some(champ_core::Side::Blue));
    }

    #[test]
    fn an_extra_bout_not_closed_is_an_error() {
        let j = team_journal(level_match());
        assert_eq!(
            team_extra_bouts(EntryId(3), EntryId(8), &j),
            Err(BridgeError::FightNotClosed(TEAM_EXTRA_BOUT_ROUND))
        );
    }

    /// An engine driven by inputs, its boards written to a journal as the app does.
    struct Run {
        engine: champ_bout::Engine,
        journal: Journal,
        at: i64,
    }

    impl Run {
        fn new(mode: Mode, tuls: u8) -> Run {
            let setup = BoutSetup::sparring(ROUND_PRESETS[0])
                .with_mode(mode)
                .with_tuls(tuls);
            let engine = champ_bout::Engine::new(setup.clone()).unwrap();
            let mut journal = Journal::new();
            journal.record_setup(UnixMillis(0), setup);
            journal.record_snapshot(UnixMillis(1), engine.state().clone());
            Run {
                engine,
                journal,
                at: 1,
            }
        }

        fn apply(&mut self, input: champ_bout::Input) {
            self.engine.apply(input);
            self.at += 1;
            self.journal
                .record_snapshot(UnixMillis(self.at), self.engine.state().clone());
        }

        fn tk(&mut self, button: champ_bout::TkButton) {
            self.apply(champ_bout::Input::Timekeeper(button));
        }

        /// Judge `judge` presses the first deduction button for blue.
        fn blue_error(&mut self, judge: u8) {
            self.apply(champ_bout::Input::Judge {
                judge: champ_bout::JudgeId::new(judge).unwrap(),
                button: champ_bout::JudgeButton::Tul {
                    performer: champ_bout::Side::Blue,
                    button: champ_bout::TulButton::B1,
                },
            });
        }
    }

    #[test]
    fn two_tuls_of_an_engine_meeting_decide_the_bout() {
        use champ_bout::TkButton::{Start, Stop};
        let mut run = Run::new(Mode::Tul, 2);
        run.tk(Start);
        run.tk(Start); // the second tul
        run.blue_error(1);
        run.blue_error(2);
        run.tk(Stop);
        let meeting = run.journal.derived_tul().unwrap();
        assert_eq!(meeting.attempts.len(), 1);
        assert_eq!(meeting.attempts[0].performances.len(), 2);

        let mut b = two_entrants();
        let first = tul_pass(&run.journal, 0, 0, None, None, TulSelection::Manual);
        let second = tul_pass(&run.journal, 0, 1, None, None, TulSelection::Manual);
        assert_eq!(
            (first.kind, second.kind),
            (TulPassKind::Regular, TulPassKind::Regular)
        );
        assert_eq!(second.scores[0].blue, TulScore::Single(Tenths::new(98)));
        let status = b
            .record_tul_pass(FINAL, 1, first, TulsPerMeeting::Two)
            .unwrap();
        assert!(matches!(
            status,
            champ_core::TulMeetingStatus::InProgress { .. }
        ));
        let status = b
            .record_tul_pass(FINAL, 2, second, TulsPerMeeting::Two)
            .unwrap();
        assert!(matches!(
            status,
            champ_core::TulMeetingStatus::Decided {
                side: champ_core::Side::Red,
                ..
            }
        ));
    }

    #[test]
    fn a_tie_break_with_the_same_cards_is_still_a_tie_break() {
        use champ_bout::TkButton::{Start, Stop};
        // Two untouched boards: both tuls are all 100, and the second is the tie-break.
        let mut run = Run::new(Mode::Tul, 1);
        run.tk(Start);
        run.tk(Stop);
        run.tk(Start);
        run.tk(Stop);
        let meeting = run.journal.derived_tul().unwrap();
        assert_eq!(meeting.attempts.len(), 2);
        assert_eq!(
            meeting.attempts[0].performances,
            meeting.attempts[1].performances
        );

        let mut b = two_entrants();
        let first = tul_pass(&run.journal, 0, 0, None, None, TulSelection::Manual);
        let second = tul_pass(&run.journal, 1, 0, None, None, TulSelection::Manual);
        assert_eq!(second.kind, TulPassKind::TieBreak);
        b.record_tul_pass(FINAL, 1, first, TulsPerMeeting::One)
            .unwrap();
        let status = b
            .record_tul_pass(FINAL, 2, second, TulsPerMeeting::One)
            .unwrap();
        assert!(matches!(status, champ_core::TulMeetingStatus::Tied { .. }));
    }

    #[test]
    fn a_performance_that_is_not_there_is_refused_by_the_bracket() {
        let j = team_tul(vec![tul_board(1, 1, [100; 5], [100; 5])]);
        let pass = tul_pass(&j, 0, 5, None, None, TulSelection::Manual);
        assert!(pass.scores.is_empty());
        assert!(two_entrants()
            .record_tul_pass(FINAL, 1, pass, TulsPerMeeting::One)
            .is_err());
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
