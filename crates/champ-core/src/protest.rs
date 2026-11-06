//! The protests journal (form ПРТ23) and the decisions on it (T52), which revert and recompute
//! bracket results. Places are computed, so they are right immediately after any decision.

use serde::{Deserialize, Serialize};

use crate::{
    Attempt, BoutKey, Bracket, BracketError, DivisionEntryId, DivisionId, ProtestId, RevertCause,
    Timestamp, WinMethod,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtestAthlete {
    pub full_name: String,
    pub region_or_club: String,
}

/// T52 i.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProtestDecision {
    /// The result stays.
    Rejected,
    RepeatBout,
    AwardWinToLoser,
    /// Changed points, remarks, warnings or time. On a bracket the attempt replaces the result; a
    /// tul pass goes through the tul meeting after `RepeatBout`, so here it is refused.
    AmendResult {
        attempt: Attempt,
    },
    DisqualifyBoth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtestRuling {
    pub decision: ProtestDecision,
    pub decided_by: String,
    pub decider_signed: bool,
    pub decided_at: Timestamp,
    pub reverted: Vec<BoutKey>,
}

/// Every field of the ПРТ23 form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Protest {
    pub id: ProtestId,
    pub division_id: DivisionId,
    /// `None` for a scored event.
    pub bout: Option<BoutKey>,
    pub match_ended_at: Option<Timestamp>,
    pub filed_at: Timestamp,
    pub region_or_club: String,
    pub coach_name: String,
    pub athletes: Vec<ProtestAthlete>,
    pub category_number: String,
    pub discipline_text: String,
    pub dojang: String,
    pub chair_name: String,
    pub content: String,
    pub coach_signed: bool,
    pub fee_paid: bool,
    pub ruling: Option<ProtestRuling>,
}

impl Protest {
    /// Decided and not `Rejected` (T52).
    pub fn fee_refundable(&self) -> bool {
        self.ruling
            .as_ref()
            .is_some_and(|ruling| ruling.decision != ProtestDecision::Rejected)
    }

    /// Stores the ruling; the checks and the bracket come first.
    fn rule(
        &mut self,
        decision: ProtestDecision,
        decided_by: String,
        decider_signed: bool,
        decided_at: Timestamp,
        reverted: Vec<BoutKey>,
    ) -> ProtestEffect {
        self.ruling = Some(ProtestRuling {
            decision,
            decided_by,
            decider_signed,
            decided_at,
            reverted: reverted.clone(),
        });
        ProtestEffect {
            reverted,
            fee_refund: self.fee_refundable(),
            still_disqualified: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtestEffect {
    pub reverted: Vec<BoutKey>,
    pub fee_refund: bool,
    /// Entrants a journaled disqualification keeps out after this decision (ruling P50). The core
    /// has no journal and leaves it empty; `Store::decide_protest` fills it.
    pub still_disqualified: Vec<DivisionEntryId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum ProtestError {
    #[error("protest already decided")]
    AlreadyDecided(ProtestId),
    #[error("this decision needs a bout")]
    NotABout(ProtestId),
    #[error(transparent)]
    Bracket(#[from] BracketError),
}

/// A second decision gives `AlreadyDecided`. `Rejected` needs no bout and changes nothing; the
/// others on a protest with no bout give `NotABout`. On any error the protest and the bracket are
/// unchanged.
pub fn apply_protest_decision(
    p: &mut Protest,
    b: &mut Bracket,
    decision: ProtestDecision,
    decided_by: String,
    decider_signed: bool,
    at: Timestamp,
) -> Result<ProtestEffect, ProtestError> {
    if p.ruling.is_some() {
        return Err(ProtestError::AlreadyDecided(p.id));
    }
    let reverted = match p.bout {
        Some(key) => {
            let mut next = b.clone();
            let reverted = decide_bout(&mut next, key, &decision, RevertCause::Protest(p.id))?;
            *b = next;
            reverted
        }
        None if decision == ProtestDecision::Rejected => Vec::new(),
        None => return Err(ProtestError::NotABout(p.id)),
    };
    Ok(p.rule(decision, decided_by, decider_signed, at, reverted))
}

/// For a protest on a scored event, `bout` being `None`: `Rejected` or `AmendResult` only, the
/// correction itself being `ScoredList::set_strike`; other decisions give `NotABout`.
pub fn record_protest_on_scored(
    p: &mut Protest,
    decision: ProtestDecision,
    decided_by: String,
    decider_signed: bool,
    at: Timestamp,
) -> Result<ProtestEffect, ProtestError> {
    if p.ruling.is_some() {
        return Err(ProtestError::AlreadyDecided(p.id));
    }
    match decision {
        ProtestDecision::Rejected | ProtestDecision::AmendResult { .. } => {
            Ok(p.rule(decision, decided_by, decider_signed, at, Vec::new()))
        }
        _ => Err(ProtestError::NotABout(p.id)),
    }
}

fn decide_bout(
    b: &mut Bracket,
    key: BoutKey,
    decision: &ProtestDecision,
    cause: RevertCause,
) -> Result<Vec<BoutKey>, BracketError> {
    match decision {
        ProtestDecision::Rejected => Ok(Vec::new()),
        ProtestDecision::RepeatBout => b.reopen_bout(key, cause),
        ProtestDecision::AwardWinToLoser => {
            let winner = b.bout(key)?.winner;
            let reverted = b.reopen_bout(key, cause)?;
            if let Some(winner) = winner {
                b.decide(key, winner.other(), WinMethod::ProtestDecision)?;
            }
            Ok(reverted)
        }
        ProtestDecision::AmendResult { attempt } => {
            let reverted = b.reopen_bout(key, cause)?;
            b.record_attempt(key, attempt.clone())?;
            Ok(reverted)
        }
        ProtestDecision::DisqualifyBoth => b.disqualify_both(key, cause),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bracket::{draw_festival, places, DrawEntrant, Outcome, Place, SlotRef};
    use crate::{
        AttemptOutcome, AttemptScores, Date, DivisionState, JudgeTotal, PlannedTul, Side,
        SideStats, SparringScores, TeamBout, TeamBoutResult, TimeOfDay, TulName, TulSelection,
        TulsPerMeeting, VoteTally,
    };

    const FINAL: BoutKey = BoutKey::Main { round: 1, pair: 0 };

    fn e(i: i64) -> DivisionEntryId {
        DivisionEntryId(i)
    }

    fn s(round: u8, position: u32) -> SlotRef {
        SlotRef { round, position }
    }

    fn pair(round: u8, pair: u32) -> BoutKey {
        BoutKey::Main { round, pair }
    }

    fn ts() -> Timestamp {
        Timestamp {
            date: Date::new(2026, 11, 6).unwrap(),
            time: TimeOfDay::new(14, 30).unwrap(),
        }
    }

    /// Entrants 1..=n at the first n entry-round positions.
    fn filled(depth: u8, n: i64) -> Bracket {
        let mut b = Bracket::empty(depth);
        for i in 1..=n {
            b.place_entrant(s(depth, (i - 1) as u32), e(i)).unwrap();
        }
        b
    }

    fn red_wins(b: &mut Bracket, key: BoutKey) {
        b.decide(key, Side::Red, WinMethod::ManualEntry).unwrap();
    }

    fn red_wins_all(b: &mut Bracket) {
        while let Some(&key) = b.pending_bouts().first() {
            red_wins(b, key);
        }
    }

    /// 8 entrants fully played, red always winning: e1 beats e5 in the final, e3 and e7 lost the
    /// semifinals.
    fn played_eight() -> Bracket {
        let mut b = filled(3, 8);
        red_wins_all(&mut b);
        b
    }

    /// 4 entrants fully played with a third-place bout, red always winning: e1 beats e3, e2 beats
    /// e4.
    fn with_third_place_played() -> Bracket {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        red_wins_all(&mut b);
        b
    }

    fn form(bout: Option<BoutKey>) -> Protest {
        Protest {
            id: ProtestId(1),
            division_id: DivisionId(5),
            bout,
            match_ended_at: Some(ts()),
            filed_at: ts(),
            region_or_club: "Клуб Тестовый".into(),
            coach_name: "Тренер Пётр Тестов".into(),
            athletes: vec![ProtestAthlete {
                full_name: "Семён Придуманный".into(),
                region_or_club: "Клуб Тестовый".into(),
            }],
            category_number: "12".into(),
            discipline_text: "Спарринг".into(),
            dojang: "2".into(),
            chair_name: "Судья Тестов".into(),
            content: "Неверно подсчитаны замечания".into(),
            coach_signed: true,
            fee_paid: true,
            ruling: None,
        }
    }

    fn protest_on(key: BoutKey) -> Protest {
        form(Some(key))
    }

    fn apply(
        p: &mut Protest,
        b: &mut Bracket,
        decision: ProtestDecision,
    ) -> Result<ProtestEffect, ProtestError> {
        apply_protest_decision(p, b, decision, "Судья Тестов".into(), true, ts())
    }

    fn decide_on(b: &mut Bracket, key: BoutKey, decision: ProtestDecision) -> Vec<BoutKey> {
        apply(&mut protest_on(key), b, decision).unwrap().reverted
    }

    fn place_of(b: &Bracket, i: i64) -> Option<Place> {
        places(b).get(&e(i)).copied()
    }

    fn holder(b: &Bracket, r: SlotRef) -> Option<DivisionEntryId> {
        b.slot(r).unwrap().entrant
    }

    fn outcome(b: &Bracket, r: SlotRef) -> Outcome {
        b.slot(r).unwrap().outcome
    }

    fn numbers(b: &Bracket) -> Vec<(BoutKey, u32)> {
        b.bouts.values().map(|x| (x.key, x.number)).collect()
    }

    fn amended(side: Side) -> Attempt {
        Attempt {
            seq: 1,
            scores: AttemptScores::None,
            outcome: AttemptOutcome::Winner {
                side,
                method: WinMethod::ManualEntry,
            },
            duration_seconds: Some(95),
        }
    }

    fn voted(seq: u8, red: u8, tie: u8, blue: u8) -> TeamBout {
        TeamBout {
            seq,
            red_fighter: None,
            blue_fighter: None,
            result: TeamBoutResult::Voted {
                judges: vec![JudgeTotal::default(); 4],
                red: SideStats::default(),
                blue: SideStats::default(),
                tally: VoteTally { red, blue, tie },
            },
        }
    }

    // --- Brief tests ---

    #[test]
    fn rejected_changes_nothing_and_keeps_the_fee() {
        let mut b = played_eight();
        let before = b.clone();
        let mut p = protest_on(pair(3, 0));
        assert!(!p.fee_refundable(), "undecided");
        let effect = apply(&mut p, &mut b, ProtestDecision::Rejected).unwrap();
        assert_eq!(b, before);
        assert_eq!(
            effect,
            ProtestEffect {
                reverted: Vec::new(),
                fee_refund: false,
                still_disqualified: Vec::new(),
            }
        );
        assert_eq!(
            p.ruling,
            Some(ProtestRuling {
                decision: ProtestDecision::Rejected,
                decided_by: "Судья Тестов".into(),
                decider_signed: true,
                decided_at: ts(),
                reverted: Vec::new(),
            })
        );
        assert!(!p.fee_refundable());
    }

    #[test]
    fn repeat_bout_cascades_and_keeps_history() {
        let mut b = played_eight();
        let qf = BoutKey::Main { round: 3, pair: 0 };
        let sf = BoutKey::Main { round: 2, pair: 0 };
        let f = BoutKey::Main { round: 1, pair: 0 };
        let mut p = protest_on(qf);
        let effect = apply_protest_decision(
            &mut p,
            &mut b,
            ProtestDecision::RepeatBout,
            "Судья Тестов".into(),
            true,
            ts(),
        )
        .unwrap();
        assert_eq!(effect.reverted, vec![qf, sf, f]);
        assert!(effect.fee_refund);
        assert!(b.pending_bouts().contains(&qf));
        assert_eq!(b.bout(sf).unwrap().winner, None);
        assert_eq!(b.bout(qf).unwrap().reverted.len(), 1);
        assert_eq!(
            b.bout(sf).unwrap().reverted[0].cause,
            RevertCause::Cascade { from: qf }
        );
        assert!(places(&b).values().all(|pl| *pl != Place::Exact(1))); // champion unknown again

        assert_eq!(
            b.bout(qf).unwrap().reverted[0].cause,
            RevertCause::Protest(ProtestId(1))
        );
        assert_eq!(
            b.bout(f).unwrap().reverted[0].cause,
            RevertCause::Cascade { from: sf }
        );
        assert_eq!(p.ruling.as_ref().unwrap().reverted, vec![qf, sf, f]);
        assert!(p.fee_refundable());
        let history = &b.bout(qf).unwrap().reverted[0];
        assert_eq!(history.winner, Some(Side::Red));
        assert_eq!(history.attempts.len(), 1);
        assert!(b.bout(qf).unwrap().attempts.is_empty());
        assert_eq!(outcome(&b, s(3, 0)), Outcome::None);
        assert_eq!(outcome(&b, s(3, 1)), Outcome::None);
        assert_eq!(holder(&b, s(2, 0)), None);
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(b.state(), DivisionState::Running);
    }

    #[test]
    fn award_win_to_the_loser_recomputes_places() {
        let mut b = played_eight();
        let reverted = decide_on(&mut b, FINAL, ProtestDecision::AwardWinToLoser);
        assert_eq!(reverted, vec![FINAL], "no cascade from the final");
        assert_eq!(place_of(&b, 5), Some(Place::Exact(1)));
        assert_eq!(place_of(&b, 1), Some(Place::Exact(2)));
        assert_eq!(
            b.bout(FINAL).unwrap().attempts.last().unwrap().outcome,
            AttemptOutcome::Winner {
                side: Side::Blue,
                method: WinMethod::ProtestDecision
            }
        );
        assert_eq!(b.state(), DivisionState::Finished);

        let mut b = played_eight();
        let qf = pair(3, 0);
        let reverted = decide_on(&mut b, qf, ProtestDecision::AwardWinToLoser);
        assert_eq!(reverted, vec![qf, pair(2, 0), FINAL]);
        assert_eq!(holder(&b, s(2, 0)), Some(e(2)));
        assert_eq!(outcome(&b, s(3, 1)), Outcome::Win);
        assert_eq!(outcome(&b, s(3, 0)), Outcome::Loss);
        assert_eq!(b.pending_bouts(), vec![pair(2, 0)]);
        assert_eq!(place_of(&b, 1), Some(Place::Range { from: 5, to: 8 }));
        assert_eq!(place_of(&b, 2), None);
    }

    #[test]
    fn amend_can_keep_or_change_the_winner() {
        let mut b = played_eight();
        let old = b.bout(FINAL).unwrap().attempts.clone();
        let amend = ProtestDecision::AmendResult {
            attempt: amended(Side::Red),
        };
        let effect = apply(&mut protest_on(FINAL), &mut b, amend).unwrap();
        assert_eq!(effect.reverted, vec![FINAL]);
        assert!(effect.fee_refund);
        assert_eq!(place_of(&b, 1), Some(Place::Exact(1)));
        let bout = b.bout(FINAL).unwrap();
        assert_eq!(bout.attempts, vec![amended(Side::Red)]);
        assert_eq!(bout.reverted[0].attempts, old);

        let mut b = played_eight();
        let amend = ProtestDecision::AmendResult {
            attempt: amended(Side::Blue),
        };
        decide_on(&mut b, FINAL, amend);
        assert_eq!(place_of(&b, 5), Some(Place::Exact(1)));
        assert_eq!(place_of(&b, 1), Some(Place::Exact(2)));
    }

    #[test]
    fn disqualify_both_opens_a_walkover() {
        let mut b = played_eight();
        let qf = pair(3, 0);
        let reverted = decide_on(&mut b, qf, ProtestDecision::DisqualifyBoth);
        assert_eq!(reverted, vec![qf, pair(2, 0), FINAL]);
        assert_eq!(place_of(&b, 1), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 2), Some(Place::Withdrawn));
        assert_eq!(outcome(&b, s(2, 0)), Outcome::Vacant);
        assert_eq!(holder(&b, s(2, 0)), None);
        assert_eq!(holder(&b, s(1, 0)), Some(e(3)), "the winner of QF pair 1");
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        assert_eq!(b.pending_bouts(), vec![FINAL]);

        red_wins(&mut b, FINAL);
        assert_eq!(place_of(&b, 3), Some(Place::Exact(1)));
        assert_eq!(place_of(&b, 5), Some(Place::Exact(2)));
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn disqualify_both_in_the_final_leaves_no_champion() {
        let mut b = played_eight();
        decide_on(&mut b, FINAL, ProtestDecision::DisqualifyBoth);
        assert_eq!(place_of(&b, 1), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 5), Some(Place::Withdrawn));
        assert_eq!(outcome(&b, s(0, 0)), Outcome::Vacant);
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(b.state(), DivisionState::Finished);
        assert_eq!(place_of(&b, 3), Some(Place::SharedThird));
        assert_eq!(place_of(&b, 7), Some(Place::SharedThird));
        assert!(places(&b).values().all(|pl| *pl != Place::Exact(1)));
    }

    #[test]
    fn semifinal_revert_clears_the_third_place_bout() {
        let mut b = with_third_place_played();
        let third = b.bout(BoutKey::ThirdPlace).unwrap().clone();
        let sf = pair(2, 0);
        let reverted = decide_on(&mut b, sf, ProtestDecision::RepeatBout);
        assert_eq!(reverted, vec![sf, FINAL, BoutKey::ThirdPlace]);

        let bout = b.bout(BoutKey::ThirdPlace).unwrap();
        assert_eq!(bout.winner, None);
        assert!(bout.attempts.is_empty());
        assert_eq!(bout.reverted[0].attempts, third.attempts);
        assert_eq!(bout.reverted[0].cause, RevertCause::Cascade { from: sf });
        assert_eq!(bout.number, third.number);
        // The loser of the reopened semifinal is gone; the other semifinal still stands.
        let slots = b.third_place.as_ref().unwrap();
        assert_eq!(slots[0].entrant, None);
        assert_eq!(slots[0].outcome, Outcome::None);
        assert_eq!(slots[1].entrant, Some(e(4)));
        assert_eq!(slots[1].outcome, Outcome::None);
        assert_eq!(b.pending_bouts(), vec![sf]);

        b.decide(sf, Side::Blue, WinMethod::ManualEntry).unwrap();
        assert_eq!(b.third_place.as_ref().unwrap()[0].entrant, Some(e(1)));
        assert!(b.pending_bouts().contains(&BoutKey::ThirdPlace));
    }

    #[test]
    fn team_match_is_reverted_whole() {
        let mut b = filled(1, 2);
        b.start_team_match(FINAL, None, None, 0, 0, 5).unwrap();
        let cards = [(1, 1, 2), (3, 1, 0), (1, 2, 1), (1, 0, 3), (1, 3, 0)];
        for (seq, (red, tie, blue)) in (1..).zip(cards) {
            b.record_team_bout(FINAL, voted(seq, red, tie, blue))
                .unwrap();
        }
        let team = b.bout(FINAL).unwrap().team.clone().unwrap();
        let attempts = b.bout(FINAL).unwrap().attempts.clone();
        assert_eq!(attempts.len(), 1, "the winner attempt of a team match");

        decide_on(&mut b, FINAL, ProtestDecision::RepeatBout);
        let bout = b.bout(FINAL).unwrap();
        assert_eq!(bout.team, None);
        assert!(bout.attempts.is_empty());
        assert_eq!(bout.reverted[0].team, Some(team));
        assert_eq!(bout.reverted[0].attempts, attempts);
        assert_eq!(bout.reverted[0].winner, Some(Side::Red));
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(b.start_team_match(FINAL, None, None, 0, 0, 5), Ok(()));
    }

    #[test]
    fn second_decision_is_refused() {
        let mut b = played_eight();
        let mut p = protest_on(FINAL);
        apply(&mut p, &mut b, ProtestDecision::Rejected).unwrap();
        let (decided, before) = (p.clone(), b.clone());
        assert_eq!(
            apply(&mut p, &mut b, ProtestDecision::RepeatBout),
            Err(ProtestError::AlreadyDecided(ProtestId(1)))
        );
        assert_eq!(
            apply(&mut p, &mut b, ProtestDecision::Rejected),
            Err(ProtestError::AlreadyDecided(ProtestId(1)))
        );
        assert_eq!(
            record_protest_on_scored(
                &mut p,
                ProtestDecision::Rejected,
                "Судья Тестов".into(),
                true,
                ts()
            ),
            Err(ProtestError::AlreadyDecided(ProtestId(1)))
        );
        assert_eq!((p, b), (decided, before));
    }

    #[test]
    fn scored_event_protest_is_journal_only() {
        let record = |p: &mut Protest, decision| {
            record_protest_on_scored(p, decision, "Судья Тестов".into(), true, ts())
        };
        let mut p = form(None);
        let effect = record(&mut p, ProtestDecision::Rejected).unwrap();
        assert!(!effect.fee_refund);
        assert!(effect.reverted.is_empty());
        assert!(p.ruling.is_some());
        assert!(!p.fee_refundable());

        let mut p = form(None);
        let amend = ProtestDecision::AmendResult {
            attempt: amended(Side::Red),
        };
        let effect = record(&mut p, amend).unwrap();
        assert!(effect.fee_refund);
        assert!(p.fee_refundable());

        for decision in [
            ProtestDecision::RepeatBout,
            ProtestDecision::AwardWinToLoser,
            ProtestDecision::DisqualifyBoth,
        ] {
            let mut p = form(None);
            assert_eq!(
                record(&mut p, decision),
                Err(ProtestError::NotABout(ProtestId(1)))
            );
            assert_eq!(p.ruling, None);
        }
    }

    #[test]
    fn every_form_field_is_kept() {
        let mut p = form(Some(pair(3, 2)));
        p.ruling = Some(ProtestRuling {
            decision: ProtestDecision::AmendResult {
                attempt: amended(Side::Blue),
            },
            decided_by: "Главный Судья Ёлкин".into(),
            decider_signed: true,
            decided_at: ts(),
            reverted: vec![pair(3, 2), pair(2, 1), FINAL],
        });
        let text = serde_json::to_string(&p).unwrap();
        let back: Protest = serde_json::from_str(&text).unwrap();
        assert_eq!(back, p);
        assert_eq!(back.coach_name, "Тренер Пётр Тестов");
        assert_eq!(back.athletes[0].full_name, "Семён Придуманный");
        assert_eq!(back.ruling.unwrap().decided_by, "Главный Судья Ёлкин");
    }

    // --- Refusals ---

    #[test]
    fn a_decision_on_a_scored_protest_needs_a_bout() {
        let mut b = played_eight();
        let before = b.clone();
        let mut p = form(None);
        assert_eq!(
            apply(&mut p, &mut b, ProtestDecision::RepeatBout),
            Err(ProtestError::NotABout(ProtestId(1)))
        );
        assert_eq!(p.ruling, None);
        apply(&mut p, &mut b, ProtestDecision::Rejected).unwrap();
        assert_eq!(b, before);
    }

    #[test]
    fn a_refused_amendment_changes_nothing() {
        let mut b = played_eight();
        let before = b.clone();
        let qf = pair(3, 0);
        let mut p = protest_on(qf);
        let contradicting = Attempt {
            seq: 1,
            scores: AttemptScores::Sparring(SparringScores {
                judges: vec![JudgeTotal::default(); 4],
                red: SideStats::default(),
                blue: SideStats::default(),
                tally: VoteTally {
                    red: 0,
                    blue: 4,
                    tie: 0,
                },
            }),
            outcome: AttemptOutcome::Winner {
                side: Side::Red,
                method: WinMethod::JudgesVotes,
            },
            duration_seconds: None,
        };
        let amend = ProtestDecision::AmendResult {
            attempt: contradicting,
        };
        assert_eq!(
            apply(&mut p, &mut b, amend),
            Err(ProtestError::Bracket(
                BracketError::OutcomeContradictsVotes(qf)
            ))
        );
        assert_eq!(b, before);
        assert_eq!(p.ruling, None);
    }

    #[test]
    fn only_a_decided_bout_reopens() {
        let mut b = filled(3, 8);
        let before = b.clone();
        let qf = pair(3, 0);
        let cause = RevertCause::Protest(ProtestId(1));
        assert_eq!(
            b.reopen_bout(qf, cause.clone()),
            Err(BracketError::BoutNotDecided(qf))
        );
        assert_eq!(
            b.disqualify_both(qf, cause.clone()),
            Err(BracketError::BoutNotDecided(qf))
        );
        assert_eq!(
            b.reopen_bout(pair(5, 0), cause),
            Err(BracketError::NoSuchBout(pair(5, 0)))
        );
        for decision in [
            ProtestDecision::RepeatBout,
            ProtestDecision::AwardWinToLoser,
            ProtestDecision::DisqualifyBoth,
        ] {
            let mut p = protest_on(qf);
            assert_eq!(
                apply(&mut p, &mut b, decision),
                Err(ProtestError::Bracket(BracketError::BoutNotDecided(qf)))
            );
            assert_eq!(p.ruling, None);
        }
        assert_eq!(b, before);
    }

    // --- Cascade ---

    #[test]
    fn the_cascade_follows_a_walkover_chain() {
        let mut b = Bracket::empty(3);
        for (position, i) in [(0, 1), (1, 2), (4, 3), (5, 4)] {
            b.place_entrant(s(3, position), e(i)).unwrap();
        }
        red_wins(&mut b, pair(3, 0));
        red_wins(&mut b, pair(3, 2));
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        red_wins(&mut b, FINAL);

        let reverted = decide_on(&mut b, pair(3, 0), ProtestDecision::RepeatBout);
        assert_eq!(reverted, vec![pair(3, 0), FINAL]);
        assert_eq!(holder(&b, s(2, 0)), None);
        assert_eq!(holder(&b, s(1, 0)), None, "the walkover is retracted");
        assert_eq!(outcome(&b, s(1, 0)), Outcome::None);
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(holder(&b, s(1, 1)), Some(e(3)), "the other half stands");
        assert_eq!(b.pending_bouts(), vec![pair(3, 0)]);
    }

    #[test]
    fn a_tied_next_bout_is_reverted_too() {
        let mut b = filled(2, 4);
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        let tie = Attempt {
            seq: 1,
            scores: AttemptScores::None,
            outcome: AttemptOutcome::Tie,
            duration_seconds: None,
        };
        b.record_attempt(FINAL, tie.clone()).unwrap();

        let reverted = decide_on(&mut b, pair(2, 0), ProtestDecision::RepeatBout);
        assert_eq!(reverted, vec![pair(2, 0), FINAL]);
        let bout = b.bout(FINAL).unwrap();
        assert!(bout.attempts.is_empty());
        assert_eq!(bout.reverted[0].attempts, vec![tie]);
        assert_eq!(bout.reverted[0].winner, None);
    }

    #[test]
    fn an_untouched_next_bout_is_not_reverted() {
        let mut b = filled(3, 8);
        red_wins(&mut b, pair(3, 0));
        red_wins(&mut b, pair(3, 1));
        let reverted = decide_on(&mut b, pair(3, 0), ProtestDecision::RepeatBout);
        assert_eq!(reverted, vec![pair(3, 0)]);
        assert!(b.bout(pair(2, 0)).is_err(), "its pair came apart, unplayed");
    }

    #[test]
    fn numbers_stay_and_a_replay_restores_the_table() {
        let mut b = played_eight();
        let before = numbers(&b);
        let table = places(&b);
        let reverted = decide_on(&mut b, pair(3, 0), ProtestDecision::RepeatBout);
        assert_eq!(numbers(&b), before);
        for key in reverted {
            red_wins(&mut b, key);
        }
        assert_eq!(numbers(&b), before);
        assert_eq!(places(&b), table);
    }

    #[test]
    fn a_replayed_bout_can_be_undone_while_the_next_has_only_history() {
        let mut b = played_eight();
        let qf = pair(3, 0);
        decide_on(&mut b, qf, ProtestDecision::RepeatBout);
        red_wins(&mut b, qf);
        assert_eq!(b.undo_last_attempt(qf), Ok(()));
        assert_eq!(holder(&b, s(2, 0)), None);

        b.decide(qf, Side::Blue, WinMethod::ManualEntry).unwrap();
        red_wins(&mut b, pair(2, 0));
        assert_eq!(b.undo_last_attempt(qf), Err(BracketError::LaterBoutPlayed));
    }

    #[test]
    fn reopening_clears_the_tul_count_freeze_and_keeps_the_plan() {
        let mut b = filled(1, 2);
        let planned = PlannedTul {
            pass_no: 1,
            tul: TulName("Чон-Чи".into()),
            selection: TulSelection::Manual,
        };
        b.plan_tul(FINAL, planned.clone()).unwrap();
        red_wins(&mut b, FINAL);
        b.bouts.get_mut(&FINAL).unwrap().tuls_required = Some(TulsPerMeeting::Two);

        decide_on(&mut b, FINAL, ProtestDecision::RepeatBout);
        let bout = b.bout(FINAL).unwrap();
        assert_eq!(bout.tuls_required, None);
        assert_eq!(bout.planned_tuls, vec![planned]);
    }

    // --- Withdrawals (ruling P35) ---

    #[test]
    fn reopening_an_automatic_decision_revives_the_entrant() {
        let mut b = filled(3, 8);
        b.withdraw_entrant(e(2), WinMethod::OpponentDisqualified)
            .unwrap();
        assert_eq!(holder(&b, s(2, 0)), Some(e(1)));
        assert_eq!(place_of(&b, 2), Some(Place::Withdrawn));

        decide_on(&mut b, pair(3, 0), ProtestDecision::RepeatBout);
        assert_eq!(outcome(&b, s(3, 1)), Outcome::None);
        assert_eq!(place_of(&b, 2), None);
        assert!(b.pending_bouts().contains(&pair(3, 0)));
        assert!(b.withdraw_methods.is_empty());
    }

    #[test]
    fn a_later_withdrawal_of_the_removed_winner_goes_with_it() {
        let mut b = filled(3, 8);
        red_wins(&mut b, pair(3, 0));
        b.withdraw_entrant(e(1), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(outcome(&b, s(2, 0)), Outcome::Withdrawn);
        assert_eq!(b.withdraw_methods.len(), 1);

        decide_on(&mut b, pair(3, 0), ProtestDecision::AwardWinToLoser);
        assert_eq!(holder(&b, s(2, 0)), Some(e(2)));
        assert_eq!(outcome(&b, s(2, 0)), Outcome::None);
        assert!(b.withdraw_methods.is_empty());
        assert_eq!(place_of(&b, 1), Some(Place::Range { from: 5, to: 8 }));
    }

    #[test]
    fn a_withdrawn_walkover_copy_goes_with_the_removed_winner() {
        let mut b = Bracket::empty(3);
        for (position, i) in [(0, 1), (1, 2), (4, 3), (5, 4)] {
            b.place_entrant(s(3, position), e(i)).unwrap();
        }
        red_wins(&mut b, pair(3, 0));
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Walkover);
        b.withdraw_entrant(e(1), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Withdrawn);

        let reverted = decide_on(&mut b, pair(3, 0), ProtestDecision::RepeatBout);
        assert_eq!(reverted, vec![pair(3, 0)]);
        assert_eq!(holder(&b, s(2, 0)), None);
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(outcome(&b, s(1, 0)), Outcome::None);
        assert!(b.withdraw_methods.is_empty());
    }

    // --- Disqualifying both ---

    #[test]
    fn both_disqualified_wait_with_the_disqualified_method() {
        let mut b = played_eight();
        let qf = pair(3, 0);
        decide_on(&mut b, qf, ProtestDecision::DisqualifyBoth);
        for i in [1, 2] {
            assert_eq!(
                b.withdraw_methods.get(&e(i)),
                Some(&WinMethod::OpponentDisqualified)
            );
        }
        assert_eq!(
            b.decide(qf, Side::Red, WinMethod::ManualEntry),
            Err(BracketError::BoutNotReady(qf))
        );
        assert_eq!(
            b.withdraw_entrant(e(1), WinMethod::OpponentWithdrew),
            Ok(Vec::new()),
            "already withdrawn"
        );
    }

    #[test]
    fn disqualifying_the_only_pair_passes_the_vacancy_up() {
        let mut b = filled(3, 2);
        let qf = pair(3, 0);
        red_wins(&mut b, qf);
        assert_eq!(holder(&b, s(0, 0)), Some(e(1)));
        decide_on(&mut b, qf, ProtestDecision::DisqualifyBoth);
        assert_eq!(outcome(&b, s(2, 0)), Outcome::Vacant);
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Vacant);
        assert_eq!(outcome(&b, s(0, 0)), Outcome::Vacant);
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn a_semifinal_disqualification_leaves_one_bronze_and_a_walkover_to_gold() {
        let mut b = with_third_place_played();
        let reverted = decide_on(&mut b, pair(2, 0), ProtestDecision::DisqualifyBoth);
        assert_eq!(reverted, vec![pair(2, 0), FINAL, BoutKey::ThirdPlace]);
        assert_eq!(place_of(&b, 1), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 2), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 3), Some(Place::Exact(1)), "walks over");
        assert_eq!(place_of(&b, 4), Some(Place::Exact(3)), "the lone loser");
        assert!(b.pending_bouts().is_empty());
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn disqualifying_both_of_the_third_place_bout() {
        let mut b = with_third_place_played();
        let reverted = decide_on(&mut b, BoutKey::ThirdPlace, ProtestDecision::DisqualifyBoth);
        assert_eq!(reverted, vec![BoutKey::ThirdPlace]);
        assert_eq!(place_of(&b, 2), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 4), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 1), Some(Place::Exact(1)));
        assert_eq!(place_of(&b, 3), Some(Place::Exact(2)));
        assert_eq!(b.state(), DivisionState::Finished);

        // Reopening a semifinal takes its loser's withdrawal away and leaves the other standing.
        decide_on(&mut b, pair(2, 0), ProtestDecision::RepeatBout);
        assert!(!b.withdraw_methods.contains_key(&e(2)));
        assert!(b.withdraw_methods.contains_key(&e(4)));
        b.decide(pair(2, 0), Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        let third = b.bout(BoutKey::ThirdPlace).unwrap();
        assert_eq!(third.winner, Some(Side::Red), "e1 over the withdrawn e4");
        assert!(b.withdraw_methods.is_empty());
    }

    #[test]
    fn reopening_a_feeder_of_a_disqualified_pair_opens_the_vacancy() {
        let mut b = played_eight();
        let sf = pair(2, 0);
        decide_on(&mut b, sf, ProtestDecision::DisqualifyBoth);
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Vacant);
        assert_eq!(holder(&b, s(0, 0)), Some(e(5)));
        assert_eq!(place_of(&b, 5), Some(Place::Exact(1)));

        // The protest on the quarterfinal hands e1's place to e2, who meets the withdrawn e3.
        let qf = pair(3, 0);
        let reverted = decide_on(&mut b, qf, ProtestDecision::AwardWinToLoser);
        assert_eq!(reverted, vec![qf]);
        assert_eq!(holder(&b, s(2, 0)), Some(e(2)));
        assert_eq!(outcome(&b, s(2, 0)), Outcome::Win);
        assert_eq!(outcome(&b, s(2, 1)), Outcome::Withdrawn);
        assert_eq!(
            b.bout(sf).unwrap().attempts.last().unwrap().outcome,
            AttemptOutcome::Winner {
                side: Side::Red,
                method: WinMethod::OpponentDisqualified
            }
        );
        assert_eq!(holder(&b, s(1, 0)), Some(e(2)));
        assert_eq!(outcome(&b, s(1, 0)), Outcome::None);
        assert_eq!(holder(&b, s(0, 0)), None, "e5's walkover is retracted");
        assert_eq!(b.pending_bouts(), vec![FINAL]);
        assert!(b.withdraw_methods.is_empty());
    }

    #[test]
    fn the_cascade_reaches_a_final_played_over_a_vacancy() {
        let mut b = filled(4, 16);
        red_wins(&mut b, pair(4, 0));
        red_wins(&mut b, pair(4, 1));
        red_wins(&mut b, pair(3, 0));
        decide_on(&mut b, pair(3, 0), ProtestDecision::DisqualifyBoth);
        assert_eq!(outcome(&b, s(2, 0)), Outcome::Vacant);
        red_wins_all(&mut b);
        assert_eq!(b.bout(FINAL).unwrap().winner, Some(Side::Red));
        assert_eq!(holder(&b, s(1, 0)), holder(&b, s(2, 1)));

        let reverted = decide_on(&mut b, pair(4, 0), ProtestDecision::RepeatBout);
        assert_eq!(reverted, vec![pair(4, 0), FINAL]);
        assert_eq!(outcome(&b, s(2, 0)), Outcome::None);
        assert_eq!(holder(&b, s(1, 0)), None);
        assert_eq!(holder(&b, s(0, 0)), None);
        assert_eq!(b.pending_bouts(), vec![pair(4, 0)]);
    }

    #[test]
    fn an_entry_slot_under_a_vacant_ancestor_is_not_free() {
        let mut b = Bracket::empty(3);
        b.place_entrant_at(s(3, 0), e(1)).unwrap();
        b.place_entrant_at(s(3, 4), e(3)).unwrap();
        b.withdraw_entrant(e(1), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(outcome(&b, s(2, 0)), Outcome::Vacant);
        assert_eq!(outcome(&b, s(1, 0)), Outcome::Vacant);
        assert_eq!(holder(&b, s(0, 0)), Some(e(3)));

        assert_eq!(
            b.place_entrant(s(3, 1), e(9)),
            Err(BracketError::Occupied(s(2, 0)))
        );
        assert_eq!(
            b.place_entrant_at(s(3, 2), e(9)),
            Err(BracketError::BoutsPlayed),
            "a withdrawn slot closes direct placement (ruling P51)"
        );
        assert_eq!(b.add_entrant(e(9)), Ok(s(3, 5)), "the live half takes it");
        assert_eq!(b.pending_bouts(), vec![pair(3, 2)]);
        assert_eq!(holder(&b, s(0, 0)), None);

        assert_eq!(b.add_entrant(e(10)), Ok(s(3, 6)));
        assert_eq!(b.add_entrant(e(11)), Ok(s(3, 7)));
        assert_eq!(
            b.add_entrant(e(12)),
            Ok(s(4, 9)),
            "and grows when it is full"
        );
    }

    #[test]
    fn a_disqualified_final_closes_every_entry_slot() {
        let mut b = Bracket::empty(2);
        for (position, i) in [(0, 1), (2, 3), (3, 4)] {
            b.place_entrant(s(2, position), e(i)).unwrap();
        }
        red_wins_all(&mut b);
        decide_on(&mut b, FINAL, ProtestDecision::DisqualifyBoth);
        assert_eq!(b.add_entrant(e(9)), Err(BracketError::NoLateEntryPoint));
    }

    // --- Festival ---

    #[test]
    fn reopening_a_part_final_takes_the_medals_of_that_part_until_replay() {
        let entrants: Vec<DrawEntrant> = (1..=8)
            .map(|i| DrawEntrant {
                id: e(i),
                key: None,
                seed: None,
            })
            .collect();
        let (mut b, _, _) = draw_festival(&entrants, 7).unwrap();
        assert_eq!(b.festival.as_ref().unwrap().main_round, 1);
        red_wins_all(&mut b);
        assert_eq!(b.state(), DivisionState::Finished);
        let (medals, table) = (b.festival_medals(), places(&b));
        assert_eq!(medals.len(), 8);

        let part_final = pair(2, 0);
        let part = b.bout_part(part_final).unwrap();
        let reverted = decide_on(&mut b, part_final, ProtestDecision::RepeatBout);
        assert_eq!(reverted, vec![part_final, FINAL]);

        let kept: Vec<_> = medals.iter().filter(|m| m.part != part).cloned().collect();
        assert_eq!(kept.len(), 4);
        assert_eq!(b.festival_medals(), kept);
        assert!(places(&b).values().all(|pl| *pl != Place::Exact(1)));

        for key in reverted {
            red_wins(&mut b, key);
        }
        assert_eq!(b.festival_medals(), medals);
        assert_eq!(places(&b), table);
    }

    #[test]
    fn disqualifying_both_part_finalists_leaves_the_part_its_other_medals() {
        let entrants: Vec<DrawEntrant> = (1..=8)
            .map(|i| DrawEntrant {
                id: e(i),
                key: None,
                seed: None,
            })
            .collect();
        let (mut b, _, _) = draw_festival(&entrants, 7).unwrap();
        red_wins_all(&mut b);
        let part_final = pair(2, 0);
        let (red, blue) = b.bout_entrants(part_final).unwrap();
        decide_on(&mut b, part_final, ProtestDecision::DisqualifyBoth);

        let medals = b.festival_medals();
        assert_eq!(medals.len(), 6);
        for finalist in [red.unwrap(), blue.unwrap()] {
            assert!(medals.iter().all(|m| m.entrant != finalist));
            assert_eq!(places(&b)[&finalist], Place::Withdrawn);
        }
    }
}
