//! Tul meetings: regular passes voted together on each judge's sum, tie-break passes on their own.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::result::tul_tally;
use super::{Attempt, AttemptOutcome, AttemptScores, BoutKey, Bracket, BracketError, WinMethod};
use crate::votes::vote_from_points;
use crate::{Side, TulName, TulScore, TulSelection, TulsPerMeeting, Vote, VoteDecision, VoteTally};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TulPassKind {
    Regular,
    TieBreak,
}

/// A judge's score per tul.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgeTulScore {
    /// 0..=4.
    pub seat: u8,
    pub red: TulScore,
    pub blue: TulScore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulPass {
    pub kind: TulPassKind,
    /// Equal in personal tul; may differ in team tul; `None` in traditional sparring.
    pub red_tul: Option<TulName>,
    pub blue_tul: Option<TulName>,
    pub selection: TulSelection,
    /// Exactly 5.
    pub scores: Vec<JudgeTulScore>,
    /// Traditional sparring: actual performance time.
    pub red_seconds: Option<u16>,
    pub blue_seconds: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TulMeetingStatus {
    InProgress {
        performed: u8,
        required: u8,
    },
    /// `performed` feeds `draw_tie_tul`.
    Tied {
        tally: VoteTally,
        performed: Vec<TulName>,
    },
    Decided {
        side: Side,
        tally: VoteTally,
    },
}

pub const TRADITIONAL_MIN_SECONDS: u16 = 60;
pub const TRADITIONAL_MAX_SECONDS: u16 = 75;

/// Outside the range the score is 0 (T50); the caller enters it.
pub fn traditional_time_ok(seconds: u16) -> bool {
    (TRADITIONAL_MIN_SECONDS..=TRADITIONAL_MAX_SECONDS).contains(&seconds)
}

/// Each seat sums its totals over the passes and votes on the sums.
pub fn tul_votes(passes: &[&TulPass]) -> VoteTally {
    let mut sums: BTreeMap<u8, (i32, i32)> = BTreeMap::new();
    for score in passes.iter().flat_map(|pass| &pass.scores) {
        let sum = sums.entry(score.seat).or_default();
        sum.0 += i32::from(score.red.total().get());
        sum.1 += i32::from(score.blue.total().get());
    }
    let votes: Vec<Vote> = sums
        .values()
        .map(|&(red, blue)| vote_from_points(red, blue))
        .collect();
    VoteTally::from_votes(&votes)
}

/// The tul passes among the attempts, in order.
pub(super) fn tul_passes(attempts: &[Attempt]) -> impl Iterator<Item = &TulPass> {
    attempts.iter().filter_map(|attempt| match &attempt.scores {
        AttemptScores::Tul(pass) => Some(pass),
        _ => None,
    })
}

fn regular_passes(attempts: &[Attempt]) -> impl Iterator<Item = &TulPass> {
    tul_passes(attempts).filter(|pass| pass.kind == TulPassKind::Regular)
}

fn passes_required(count: TulsPerMeeting) -> u8 {
    match count {
        TulsPerMeeting::One => 1,
        TulsPerMeeting::Two => 2,
    }
}

impl Bracket {
    /// Stores the pass as an attempt with its outcome computed from the votes; advancement and
    /// idempotence are those of `record_attempt`. The same pass with a stored seq changes nothing
    /// and reports the current status. On any error the bracket is unchanged.
    pub fn record_tul_pass(
        &mut self,
        key: BoutKey,
        seq: u8,
        pass: TulPass,
        per_meeting: TulsPerMeeting,
    ) -> Result<TulMeetingStatus, BracketError> {
        let bout = self.bout_to_play(key)?;
        let replay = bout.attempts.iter().any(|attempt| {
            attempt.seq == seq && matches!(&attempt.scores, AttemptScores::Tul(p) if *p == pass)
        });
        if replay {
            return self.tul_status(key, per_meeting);
        }
        let stale = bout.attempts.last().is_some_and(|last| seq <= last.seq);
        if bout.winner.is_some() || stale {
            return Err(BracketError::AlreadyDecided(key));
        }
        let required = passes_required(per_meeting);
        let performed = regular_passes(&bout.attempts).count();
        let regulars_due = performed < usize::from(required);
        match pass.kind {
            TulPassKind::Regular if !regulars_due => {
                return Err(BracketError::TieBreakRequired(key))
            }
            TulPassKind::TieBreak if regulars_due => return Err(BracketError::TieBreakNotDue(key)),
            _ => {}
        }
        let last_regular = performed + 1 == usize::from(required);
        let outcome = if pass.kind == TulPassKind::Regular && !last_regular {
            AttemptOutcome::Continues
        } else {
            match tul_tally(&pass, &bout.attempts).decision() {
                VoteDecision::Winner(side) => AttemptOutcome::Winner {
                    side,
                    method: WinMethod::JudgesVotes,
                },
                VoteDecision::Tie => AttemptOutcome::Tie,
            }
        };
        self.record_attempt(
            key,
            Attempt {
                seq,
                scores: AttemptScores::Tul(pass),
                outcome,
                duration_seconds: None,
            },
        )?;
        self.tul_status(key, per_meeting)
    }

    /// `Decided` for any winner: a bout decided without a pass has an empty tally.
    pub fn tul_status(
        &self,
        key: BoutKey,
        per_meeting: TulsPerMeeting,
    ) -> Result<TulMeetingStatus, BracketError> {
        let bout = self.bout_to_play(key)?;
        let regular: Vec<&TulPass> = regular_passes(&bout.attempts).collect();
        let tally = match tul_passes(&bout.attempts).last() {
            Some(last) if last.kind == TulPassKind::TieBreak => tul_votes(&[last]),
            _ => tul_votes(&regular),
        };
        let required = passes_required(per_meeting);
        Ok(match bout.winner {
            Some(side) => TulMeetingStatus::Decided { side, tally },
            None if regular.len() < usize::from(required) => TulMeetingStatus::InProgress {
                performed: u8::try_from(regular.len()).unwrap_or(u8::MAX),
                required,
            },
            None => TulMeetingStatus::Tied {
                tally,
                performed: tul_passes(&bout.attempts)
                    .flat_map(names_performed)
                    .collect(),
            },
        })
    }
}

/// Both sides' tuls, a shared one once; none in traditional sparring.
fn names_performed(pass: &TulPass) -> Vec<TulName> {
    let blue = pass
        .blue_tul
        .as_ref()
        .filter(|_| pass.blue_tul != pass.red_tul);
    pass.red_tul.iter().chain(blue).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::super::{places, Attempt, AttemptOutcome, AttemptScores, Place, SlotRef, WinMethod};
    use super::TulPassKind::{Regular, TieBreak};
    use super::*;
    use crate::{BoutKey, Bracket, BracketError, DivisionEntryId, Tenths};

    const K: BoutKey = BoutKey::Main { round: 1, pair: 0 };

    fn e(i: i64) -> DivisionEntryId {
        DivisionEntryId(i)
    }

    fn filled(depth: u8, n: i64) -> Bracket {
        let mut b = Bracket::empty(depth);
        for i in 1..=n {
            let position = (i - 1) as u32;
            let r = SlotRef {
                round: depth,
                position,
            };
            b.place_entrant(r, e(i)).unwrap();
        }
        b
    }

    fn two_entrants() -> Bracket {
        filled(1, 2)
    }

    fn name(s: &str) -> TulName {
        TulName(s.to_string())
    }

    fn pass_of(kind: TulPassKind, tul: Option<&str>, scores: Vec<JudgeTulScore>) -> TulPass {
        TulPass {
            kind,
            red_tul: tul.map(name),
            blue_tul: tul.map(name),
            selection: TulSelection::Manual,
            scores,
            red_seconds: None,
            blue_seconds: None,
        }
    }

    /// Five cards from `[(red, blue); 5]` in tenths.
    fn pass(kind: TulPassKind, tul: &str, cards: [(u16, u16); 5]) -> TulPass {
        let scores = (0u8..)
            .zip(cards)
            .map(|(seat, (red, blue))| JudgeTulScore {
                seat,
                red: TulScore::single(red).unwrap(),
                blue: TulScore::single(blue).unwrap(),
            })
            .collect();
        pass_of(kind, Some(tul), scores)
    }

    /// Five `TwoPart` cards from `[((technique, presentation), (technique, presentation)); 5]`.
    fn two_part_cards(cards: [((u16, u16), (u16, u16)); 5]) -> Vec<JudgeTulScore> {
        (0u8..)
            .zip(cards)
            .map(|(seat, (red, blue))| JudgeTulScore {
                seat,
                red: TulScore::two_part(red.0, red.1).unwrap(),
                blue: TulScore::two_part(blue.0, blue.1).unwrap(),
            })
            .collect()
    }

    fn tally(red: u8, tie: u8, blue: u8) -> VoteTally {
        VoteTally { red, blue, tie }
    }

    fn tul_of(attempt: &Attempt) -> &str {
        &stored_pass(attempt).red_tul.as_ref().unwrap().0
    }

    fn stored_pass(attempt: &Attempt) -> &TulPass {
        match &attempt.scores {
            AttemptScores::Tul(p) => p,
            other => panic!("not a tul attempt: {other:?}"),
        }
    }

    const RED_3_BLUE_2: [(u16, u16); 5] = [(80, 70), (80, 70), (80, 70), (70, 80), (70, 80)];
    const BLUE_3_RED_2: [(u16, u16); 5] = [(70, 80), (70, 80), (70, 80), (80, 70), (80, 70)];
    const ALL_TIE: [(u16, u16); 5] = [(80, 80); 5];

    #[test]
    fn one_tul_votes_on_that_tul() {
        let mut b = two_entrants();
        let st = b
            .record_tul_pass(
                K,
                1,
                pass(Regular, "Чон-Джи", RED_3_BLUE_2),
                TulsPerMeeting::One,
            )
            .unwrap();
        assert_eq!(
            st,
            TulMeetingStatus::Decided {
                side: Side::Red,
                tally: tally(3, 0, 2)
            }
        );
        let bout = b.bout(K).unwrap();
        assert_eq!(
            bout.attempts[0].outcome,
            AttemptOutcome::Winner {
                side: Side::Red,
                method: WinMethod::JudgesVotes
            }
        );
        assert_eq!(bout.winner, Some(Side::Red));
        assert_eq!(
            stored_pass(&bout.attempts[0]).red_tul,
            Some(name("Чон-Джи"))
        );
    }

    #[test]
    fn two_tuls_vote_by_each_judges_sum_not_by_the_grand_total() {
        let mut b = two_entrants();
        let k = BoutKey::Main { round: 1, pair: 0 };
        let first = pass(
            Regular,
            "Чон-Джи",
            [(80, 78), (80, 78), (80, 78), (60, 80), (60, 80)],
        );
        assert_eq!(
            b.record_tul_pass(k, 1, first, TulsPerMeeting::Two),
            Ok(TulMeetingStatus::InProgress {
                performed: 1,
                required: 2
            })
        );
        assert_eq!(
            b.bout(k).unwrap().attempts[0].outcome,
            AttemptOutcome::Continues
        );
        let second = pass(
            Regular,
            "Дан-Гун",
            [(80, 80), (80, 80), (80, 80), (60, 80), (60, 80)],
        );
        // Red wins 3 cards by 2 tenths, blue wins 2 cards by 40: blue's grand total is far higher,
        // red still wins.
        assert_eq!(
            b.record_tul_pass(k, 2, second, TulsPerMeeting::Two),
            Ok(TulMeetingStatus::Decided {
                side: Side::Red,
                tally: VoteTally {
                    red: 3,
                    blue: 2,
                    tie: 0
                }
            })
        );
        assert_eq!(b.bout(k).unwrap().winner, Some(Side::Red));
    }

    #[test]
    fn running_example_from_the_rules() {
        let first = pass(
            Regular,
            "Чон-Джи",
            [(80, 76), (80, 78), (80, 80), (80, 80), (70, 80)],
        );
        let second = pass(
            Regular,
            "Дан-Гун",
            [(80, 80), (80, 80), (82, 80), (70, 80), (80, 80)],
        );
        assert_eq!(tul_votes(&[&first]), tally(2, 2, 1));
        assert_eq!(tul_votes(&[&first, &second]), tally(3, 0, 2));

        let mut b = two_entrants();
        b.record_tul_pass(K, 1, first, TulsPerMeeting::Two).unwrap();
        assert_eq!(
            b.record_tul_pass(K, 2, second, TulsPerMeeting::Two),
            Ok(TulMeetingStatus::Decided {
                side: Side::Red,
                tally: tally(3, 0, 2)
            })
        );
    }

    #[test]
    fn tie_needs_another_tul_and_lists_what_was_performed() {
        let mut b = two_entrants();
        let k = BoutKey::Main { round: 1, pair: 0 };
        let st = b
            .record_tul_pass(
                k,
                1,
                pass(Regular, "Чон-Джи", [(80, 80); 5]),
                TulsPerMeeting::One,
            )
            .unwrap();
        assert_eq!(
            st,
            TulMeetingStatus::Tied {
                tally: VoteTally {
                    red: 0,
                    blue: 0,
                    tie: 5
                },
                performed: vec![TulName("Чон-Джи".into())]
            }
        );
        assert_eq!(
            b.record_tul_pass(
                k,
                2,
                pass(Regular, "Дан-Гун", [(80, 70); 5]),
                TulsPerMeeting::One
            ),
            Err(BracketError::TieBreakRequired(k))
        );
        let st = b
            .record_tul_pass(
                k,
                2,
                pass(TieBreak, "Дан-Гун", [(80, 70); 5]),
                TulsPerMeeting::One,
            )
            .unwrap();
        assert!(matches!(
            st,
            TulMeetingStatus::Decided {
                side: Side::Red,
                ..
            }
        ));
        let names: Vec<_> = b.bout(k).unwrap().attempts.iter().map(tul_of).collect();
        assert_eq!(names, ["Чон-Джи", "Дан-Гун"]);
    }

    #[test]
    fn tie_break_is_voted_on_its_own() {
        let mut b = two_entrants();
        // A tie on votes with a big lead for blue on two cards.
        let lead = pass(
            Regular,
            "Чон-Джи",
            [(10, 100), (10, 100), (82, 80), (82, 80), (80, 80)],
        );
        let st = b.record_tul_pass(K, 1, lead, TulsPerMeeting::One).unwrap();
        assert!(matches!(st, TulMeetingStatus::Tied { .. }));
        // Summed with the first tul, four of these cards would go to blue.
        let tie_break = pass(
            TieBreak,
            "Дан-Гун",
            [(80, 78), (80, 78), (80, 78), (76, 80), (76, 80)],
        );
        assert_eq!(
            b.record_tul_pass(K, 2, tie_break, TulsPerMeeting::One),
            Ok(TulMeetingStatus::Decided {
                side: Side::Red,
                tally: tally(3, 0, 2)
            })
        );
    }

    #[test]
    fn repeated_ties_keep_order() {
        let mut b = two_entrants();
        let one = TulsPerMeeting::One;
        let st = b.record_tul_pass(K, 1, pass(Regular, "Чон-Джи", ALL_TIE), one);
        assert!(matches!(st, Ok(TulMeetingStatus::Tied { .. })));
        let st = b.record_tul_pass(K, 2, pass(TieBreak, "Дан-Гун", ALL_TIE), one);
        assert_eq!(
            st,
            Ok(TulMeetingStatus::Tied {
                tally: tally(0, 5, 0),
                performed: vec![name("Чон-Джи"), name("Дан-Гун")]
            })
        );
        let st = b.record_tul_pass(K, 3, pass(TieBreak, "До-Сан", BLUE_3_RED_2), one);
        assert_eq!(
            st,
            Ok(TulMeetingStatus::Decided {
                side: Side::Blue,
                tally: tally(2, 0, 3)
            })
        );
        let bout = b.bout(K).unwrap();
        let seqs: Vec<u8> = bout.attempts.iter().map(|a| a.seq).collect();
        assert_eq!(seqs, [1, 2, 3]);
        assert_eq!(bout.attempts[0].outcome, AttemptOutcome::Tie);
        assert_eq!(bout.attempts[1].outcome, AttemptOutcome::Tie);
        assert_eq!(bout.winner, Some(Side::Blue));
        let placed = places(&b);
        assert_eq!(placed[&e(2)], Place::Exact(1));
        assert_eq!(placed[&e(1)], Place::Exact(2));
    }

    #[test]
    fn tie_break_before_a_tie_is_refused() {
        let mut b = two_entrants();
        let before = b.clone();
        assert_eq!(
            b.record_tul_pass(
                K,
                1,
                pass(TieBreak, "Чон-Джи", ALL_TIE),
                TulsPerMeeting::One
            ),
            Err(BracketError::TieBreakNotDue(K))
        );
        assert_eq!(b, before);

        b.record_tul_pass(K, 1, pass(Regular, "Чон-Джи", ALL_TIE), TulsPerMeeting::Two)
            .unwrap();
        assert_eq!(
            b.record_tul_pass(
                K,
                2,
                pass(TieBreak, "Дан-Гун", ALL_TIE),
                TulsPerMeeting::Two
            ),
            Err(BracketError::TieBreakNotDue(K)),
            "a regular pass is still due"
        );
    }

    #[test]
    fn five_cards_are_required() {
        let mut b = two_entrants();
        let before = b.clone();
        let mut four = pass(Regular, "Чон-Джи", RED_3_BLUE_2);
        four.scores.pop();
        assert_eq!(
            b.record_tul_pass(K, 1, four, TulsPerMeeting::One),
            Err(BracketError::WrongJudgeCount {
                expected: 5,
                got: 4
            })
        );
        assert_eq!(b, before);
    }

    #[test]
    fn five_cards_must_come_from_five_seats() {
        let mut b = two_entrants();
        let mut repeated = pass(Regular, "Чон-Джи", RED_3_BLUE_2);
        repeated.scores[4].seat = 0;
        assert_eq!(
            b.record_tul_pass(K, 1, repeated, TulsPerMeeting::One),
            Err(BracketError::WrongJudgeCount {
                expected: 5,
                got: 4
            })
        );
        let mut outside = pass(Regular, "Чон-Джи", RED_3_BLUE_2);
        outside.scores[4].seat = 5;
        assert_eq!(
            b.record_tul_pass(K, 1, outside, TulsPerMeeting::One),
            Err(BracketError::WrongJudgeCount {
                expected: 5,
                got: 4
            })
        );
    }

    #[test]
    fn team_tul_keeps_both_parts_and_both_names() {
        let mut b = two_entrants();
        let two = TulsPerMeeting::Two;
        let team = |red_tul: &str, blue_tul: &str, cards| TulPass {
            red_tul: Some(name(red_tul)),
            blue_tul: Some(name(blue_tul)),
            ..pass_of(Regular, None, two_part_cards(cards))
        };
        let good = (60, 40);
        let weak = (40, 20);
        let first = team(
            "Чон-Джи",
            "Дан-Гун",
            [
                (good, weak),
                (good, weak),
                (good, weak),
                (weak, good),
                (weak, good),
            ],
        );
        let second = team("До-Сан", "Вон-Хё", [(good, good); 5]);
        assert_eq!(
            b.record_tul_pass(K, 1, first.clone(), two),
            Ok(TulMeetingStatus::InProgress {
                performed: 1,
                required: 2
            })
        );
        assert_eq!(
            b.record_tul_pass(K, 2, second, two),
            Ok(TulMeetingStatus::Decided {
                side: Side::Red,
                tally: tally(3, 0, 2)
            })
        );
        let stored = stored_pass(&b.bout(K).unwrap().attempts[0]);
        assert_eq!(stored.red_tul, Some(name("Чон-Джи")));
        assert_eq!(stored.blue_tul, Some(name("Дан-Гун")));
        assert_eq!(
            stored.scores[0].red,
            TulScore::TwoPart {
                technique: Tenths::new(60),
                presentation: Tenths::new(40)
            }
        );
        assert_eq!(stored, &first);
    }

    #[test]
    fn a_tied_team_tul_lists_both_names() {
        let mut b = two_entrants();
        let cards = two_part_cards([((60, 40), (60, 40)); 5]);
        let tied = TulPass {
            red_tul: Some(name("Чон-Джи")),
            blue_tul: Some(name("Дан-Гун")),
            ..pass_of(Regular, None, cards)
        };
        assert_eq!(
            b.record_tul_pass(K, 1, tied, TulsPerMeeting::One),
            Ok(TulMeetingStatus::Tied {
                tally: tally(0, 5, 0),
                performed: vec![name("Чон-Джи"), name("Дан-Гун")]
            })
        );
    }

    #[test]
    fn traditional_has_no_tul_name_and_repeats_on_a_tie() {
        let mut b = two_entrants();
        let one = TulsPerMeeting::One;
        let timed = |kind, cards| TulPass {
            red_seconds: Some(70),
            blue_seconds: Some(61),
            ..pass_of(kind, None, two_part_cards(cards))
        };
        let st = b.record_tul_pass(K, 1, timed(Regular, [((60, 40), (60, 40)); 5]), one);
        assert_eq!(
            st,
            Ok(TulMeetingStatus::Tied {
                tally: tally(0, 5, 0),
                performed: vec![]
            })
        );
        let st = b.record_tul_pass(K, 2, timed(TieBreak, [((60, 40), (50, 40)); 5]), one);
        assert_eq!(
            st,
            Ok(TulMeetingStatus::Decided {
                side: Side::Red,
                tally: tally(5, 0, 0)
            })
        );
        let attempts = &b.bout(K).unwrap().attempts;
        assert_eq!(stored_pass(&attempts[1]).red_tul, None);
        assert_eq!(stored_pass(&attempts[1]).red_seconds, Some(70));
    }

    #[test]
    fn traditional_time_range() {
        assert!(traditional_time_ok(60));
        assert!(traditional_time_ok(75));
        assert!(!traditional_time_ok(59));
        assert!(!traditional_time_ok(76));
    }

    #[test]
    fn a_won_meeting_advances_like_any_result() {
        let mut b = filled(2, 4);
        let k = BoutKey::Main { round: 2, pair: 1 };
        b.record_tul_pass(
            k,
            1,
            pass(Regular, "Чон-Джи", BLUE_3_RED_2),
            TulsPerMeeting::One,
        )
        .unwrap();
        assert_eq!(b.bout_entrants(K), Ok((None, Some(e(4)))));
    }

    #[test]
    fn a_replayed_pass_changes_nothing_and_reports_the_current_status() {
        let mut b = two_entrants();
        let two = TulsPerMeeting::Two;
        let first = pass(Regular, "Чон-Джи", RED_3_BLUE_2);
        let second = pass(Regular, "Дан-Гун", RED_3_BLUE_2);
        let in_progress = b.record_tul_pass(K, 1, first.clone(), two);
        let once = b.clone();
        assert_eq!(b.record_tul_pass(K, 1, first.clone(), two), in_progress);
        assert_eq!(b, once);

        let decided = b.record_tul_pass(K, 2, second.clone(), two);
        let once = b.clone();
        assert_eq!(b.record_tul_pass(K, 2, second, two), decided);
        assert_eq!(b.record_tul_pass(K, 1, first, two), decided);
        assert_eq!(b, once);
    }

    #[test]
    fn a_different_pass_on_a_stored_seq_or_a_decided_bout_is_refused() {
        let mut b = two_entrants();
        let two = TulsPerMeeting::Two;
        b.record_tul_pass(K, 1, pass(Regular, "Чон-Джи", RED_3_BLUE_2), two)
            .unwrap();
        assert_eq!(
            b.record_tul_pass(K, 1, pass(Regular, "Чон-Джи", BLUE_3_RED_2), two),
            Err(BracketError::AlreadyDecided(K))
        );
        b.record_tul_pass(K, 2, pass(Regular, "Дан-Гун", RED_3_BLUE_2), two)
            .unwrap();
        let decided = b.clone();
        assert_eq!(
            b.record_tul_pass(K, 3, pass(TieBreak, "До-Сан", BLUE_3_RED_2), two),
            Err(BracketError::AlreadyDecided(K))
        );
        assert_eq!(
            b.record_tul_pass(K, 3, pass(Regular, "До-Сан", BLUE_3_RED_2), two),
            Err(BracketError::AlreadyDecided(K))
        );
        assert_eq!(b, decided);
    }

    #[test]
    fn an_unready_or_unknown_bout_is_refused() {
        let mut b = filled(2, 4);
        let one = TulsPerMeeting::One;
        let cards = || pass(Regular, "Чон-Джи", RED_3_BLUE_2);
        assert_eq!(
            b.record_tul_pass(K, 1, cards(), one),
            Err(BracketError::BoutNotReady(K))
        );
        assert_eq!(b.tul_status(K, one), Err(BracketError::BoutNotReady(K)));
        let unknown = BoutKey::Main { round: 3, pair: 0 };
        assert_eq!(
            b.record_tul_pass(unknown, 1, cards(), one),
            Err(BracketError::NoSuchBout(unknown))
        );
        assert_eq!(
            b.tul_status(unknown, one),
            Err(BracketError::NoSuchBout(unknown))
        );
    }

    #[test]
    fn status_follows_the_meeting_and_undo() {
        let mut b = two_entrants();
        let two = TulsPerMeeting::Two;
        assert_eq!(
            b.tul_status(K, two),
            Ok(TulMeetingStatus::InProgress {
                performed: 0,
                required: 2
            })
        );
        b.record_tul_pass(K, 1, pass(Regular, "Чон-Джи", ALL_TIE), two)
            .unwrap();
        b.record_tul_pass(K, 2, pass(Regular, "Дан-Гун", ALL_TIE), two)
            .unwrap();
        let tied = Ok(TulMeetingStatus::Tied {
            tally: tally(0, 5, 0),
            performed: vec![name("Чон-Джи"), name("Дан-Гун")],
        });
        assert_eq!(b.tul_status(K, two), tied);
        b.record_tul_pass(K, 3, pass(TieBreak, "До-Сан", RED_3_BLUE_2), two)
            .unwrap();
        assert_eq!(
            b.tul_status(K, two),
            Ok(TulMeetingStatus::Decided {
                side: Side::Red,
                tally: tally(3, 0, 2)
            })
        );
        b.undo_last_attempt(K).unwrap();
        assert_eq!(b.tul_status(K, two), tied);
        b.undo_last_attempt(K).unwrap();
        assert_eq!(
            b.tul_status(K, two),
            Ok(TulMeetingStatus::InProgress {
                performed: 1,
                required: 2
            })
        );
    }

    #[test]
    fn a_bout_decided_without_a_pass_reports_its_winner() {
        let mut b = two_entrants();
        b.decide(K, Side::Blue, WinMethod::OpponentNoShow).unwrap();
        assert_eq!(
            b.tul_status(K, TulsPerMeeting::One),
            Ok(TulMeetingStatus::Decided {
                side: Side::Blue,
                tally: VoteTally::default()
            })
        );
    }
}
