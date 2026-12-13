//! Disqualification scope: one bout, one discipline or the whole tournament.
//!
//! Withdrawing touches only what is still to be fought; finished divisions and places already
//! earned stay and are reported. A team or pair holding the person goes on and is reported too.

use serde::{Deserialize, Serialize};

use crate::{
    places, BoutKey, Bracket, BracketError, Discipline, DisqualificationId, Division,
    DivisionEntryId, DivisionId, EntryId, Participant, Place, ScoredList, Side, Team, TeamId,
    Timestamp, WinMethod,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DqScope {
    Bout,
    Discipline,
    Tournament,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DqReason {
    AccumulatedPenalties,
    OtherT38,
    NoShow,
    EquipmentNotReplaced,
    CoachNotReplaced,
    RefusedMedicalOrders,
    InsultedOfficials,
    ConcussionOrUnconscious,
    WithdrewInProtest,
    ProtestDecision,
}

impl DqReason {
    /// 09 section 2.5; the secretary may widen it.
    pub fn default_scope(self) -> DqScope {
        match self {
            DqReason::InsultedOfficials
            | DqReason::ConcussionOrUnconscious
            | DqReason::WithdrewInProtest
            | DqReason::RefusedMedicalOrders => DqScope::Tournament,
            DqReason::AccumulatedPenalties
            | DqReason::OtherT38
            | DqReason::NoShow
            | DqReason::EquipmentNotReplaced
            | DqReason::CoachNotReplaced
            | DqReason::ProtestDecision => DqScope::Bout,
        }
    }

    /// How the opponent wins: a reason of its own keeps its way of winning, every other reason is
    /// `OpponentDisqualified`.
    pub fn win_method(self) -> WinMethod {
        match self {
            DqReason::AccumulatedPenalties => WinMethod::OpponentAccumulatedPenalties,
            DqReason::NoShow => WinMethod::OpponentNoShow,
            DqReason::EquipmentNotReplaced => WinMethod::OpponentEquipmentNotReplaced,
            DqReason::CoachNotReplaced => WinMethod::OpponentCoachNotReplaced,
            DqReason::RefusedMedicalOrders => WinMethod::OpponentRefusedMedicalOrders,
            DqReason::OtherT38
            | DqReason::InsultedOfficials
            | DqReason::ConcussionOrUnconscious
            | DqReason::WithdrewInProtest
            | DqReason::ProtestDecision => WinMethod::OpponentDisqualified,
        }
    }
}

/// `origin` is required by `Bout` and `Discipline`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disqualification {
    pub id: DisqualificationId,
    pub participant: EntryId,
    pub reason: DqReason,
    pub scope: DqScope,
    pub origin: Option<(DivisionId, BoutKey)>,
    pub at: Option<Timestamp>,
    pub note: String,
}

/// `decided` holds the bouts this decided. Under `Bout` scope it is the origin bout, and the
/// entrant has lost it rather than left the division; it is empty when the bout already stood
/// decided against the entrant with this method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawalEffect {
    pub division: DivisionId,
    pub entrant: DivisionEntryId,
    pub decided: Vec<BoutKey>,
}

/// `team_memberships` are for a person to decide; the team goes on (+4 per bout, Task 14).
/// `not_drawn`: divisions that hold the person but whose bracket does not yet (ruling P33); nothing
/// was withdrawn there, so a later draw has to leave the person out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DqEffect {
    pub withdrawn: Vec<WithdrawalEffect>,
    pub kept: Vec<(DivisionId, Place)>,
    pub team_memberships: Vec<TeamId>,
    pub not_drawn: Vec<(DivisionId, DivisionEntryId)>,
}

pub struct DqWorld<'a> {
    pub brackets: &'a mut [(Division, Bracket)],
    pub scored: &'a mut [(Division, ScoredList)],
    pub teams: &'a [Team],
}

/// On any error the world is unchanged. Applying the same disqualification again changes nothing
/// and reports nothing as newly withdrawn; `Bout` scope lists the entrant with nothing decided. A
/// division not drawn yet is listed in `not_drawn`.
pub fn apply_disqualification(
    world: &mut DqWorld,
    dq: &Disqualification,
) -> Result<DqEffect, BracketError> {
    let origin = match dq.scope {
        DqScope::Tournament => None,
        DqScope::Bout | DqScope::Discipline => {
            let (id, key) = dq.origin.ok_or(BracketError::MissingOrigin)?;
            let division = world
                .brackets
                .iter()
                .map(|(division, _)| division)
                .chain(world.scored.iter().map(|(division, _)| division))
                .find(|division| division.id == id)
                .ok_or(BracketError::MissingOrigin)?;
            Some((division.clone(), key))
        }
    };
    match origin {
        Some((division, key)) if dq.scope == DqScope::Bout => {
            apply_to_bout(world, dq, &division, key)
        }
        origin => {
            let discipline = origin.map(|(division, _)| division.discipline);
            Ok(withdraw_in_scope(world, dq, discipline))
        }
    }
}

fn holds_person(team: &Team, person: EntryId) -> bool {
    team.members.iter().any(|member| member.entry_id == person)
}

fn entry_of(division: &Division, person: EntryId) -> Option<DivisionEntryId> {
    division
        .entrants
        .iter()
        .find(|entry| entry.participant == Participant::Athlete(person))
        .map(|entry| entry.id)
}

/// The opponent wins the origin bout; the loser keeps the normal place of that round. A team in the
/// division goes on without its member. A person the division does not hold at all, neither alone
/// nor in a team, gives `MissingOrigin`.
fn apply_to_bout(
    world: &mut DqWorld,
    dq: &Disqualification,
    division: &Division,
    key: BoutKey,
) -> Result<DqEffect, BracketError> {
    let team_memberships: Vec<TeamId> = world
        .teams
        .iter()
        .filter(|team| holds_person(team, dq.participant))
        .filter(|team| {
            let entered = Participant::Team(team.id);
            division.entrants.iter().any(|e| e.participant == entered)
        })
        .map(|team| team.id)
        .collect();
    let entrant = entry_of(division, dq.participant);
    if entrant.is_none() && team_memberships.is_empty() {
        return Err(BracketError::MissingOrigin);
    }
    let mut withdrawn = Vec::new();
    if let Some(entrant) = entrant {
        let bracket = world
            .brackets
            .iter_mut()
            .find(|(candidate, _)| candidate.id == division.id)
            .map(|(_, bracket)| bracket)
            .ok_or(BracketError::NoSuchBout(key))?;
        let decided = decide_against(bracket, key, entrant, dq.reason.win_method())?;
        withdrawn.push(WithdrawalEffect {
            division: division.id,
            entrant,
            decided,
        });
    }
    Ok(DqEffect {
        withdrawn,
        kept: Vec::new(),
        team_memberships,
        not_drawn: Vec::new(),
    })
}

/// The bouts this decided: `key`, or none when the same result was already there.
fn decide_against(
    bracket: &mut Bracket,
    key: BoutKey,
    entrant: DivisionEntryId,
    method: WinMethod,
) -> Result<Vec<BoutKey>, BracketError> {
    let winner = match bracket.bout_entrants(key)? {
        (Some(red), _) if red == entrant => Side::Blue,
        (_, Some(blue)) if blue == entrant => Side::Red,
        _ => return Err(BracketError::UnknownEntrant(entrant)),
    };
    let was_decided = bracket.bout(key).is_ok_and(|bout| bout.winner.is_some());
    bracket.decide(key, winner, method)?;
    Ok(if was_decided { Vec::new() } else { vec![key] })
}

/// `discipline`: the only one in scope; `None` for all of them.
fn withdraw_in_scope(
    world: &mut DqWorld,
    dq: &Disqualification,
    discipline: Option<Discipline>,
) -> DqEffect {
    let person = dq.participant;
    let in_scope = |division: &Division| discipline.is_none_or(|d| division.discipline == d);
    let mut effect = DqEffect {
        withdrawn: Vec::new(),
        kept: Vec::new(),
        team_memberships: world
            .teams
            .iter()
            .filter(|team| holds_person(team, person))
            .filter(|team| discipline.is_none_or(|d| team.disciplines.contains(&d)))
            .map(|team| team.id)
            .collect(),
        not_drawn: Vec::new(),
    };
    for (division, bracket) in world.brackets.iter_mut().filter(|(d, _)| in_scope(d)) {
        if let Some(entrant) = entry_of(division, person) {
            withdraw_from_bracket(bracket, division.id, entrant, dq.reason, &mut effect);
        }
    }
    for (division, list) in world.scored.iter_mut().filter(|(d, _)| in_scope(d)) {
        if let Some(entrant) = entry_of(division, person) {
            withdraw_from_list(list, division.id, entrant, &mut effect);
        }
    }
    effect
}

/// `withdraw_entrant` refuses only an entrant the bracket does not hold: not drawn yet.
fn withdraw_from_bracket(
    bracket: &mut Bracket,
    division: DivisionId,
    entrant: DivisionEntryId,
    reason: DqReason,
    effect: &mut DqEffect,
) {
    let place_before = places(bracket).get(&entrant).copied();
    let Ok(decided) = bracket.withdraw_entrant(entrant, reason.win_method()) else {
        effect.not_drawn.push((division, entrant));
        return;
    };
    match places(bracket).get(&entrant).copied() {
        Some(Place::Withdrawn) if place_before == Some(Place::Withdrawn) => {}
        Some(Place::Withdrawn) => effect.withdrawn.push(WithdrawalEffect {
            division,
            entrant,
            decided,
        }),
        Some(place) => effect.kept.push((division, place)),
        None => {}
    }
}

/// An entrant holding a place is left alone: `ScoredList::withdraw` is for those whose result is
/// still open. One the list does not hold goes to `not_drawn`, as with a bracket.
fn withdraw_from_list(
    list: &mut ScoredList,
    division: DivisionId,
    entrant: DivisionEntryId,
    effect: &mut DqEffect,
) {
    if !list.entrants.iter().any(|e| e.id == entrant) {
        effect.not_drawn.push((division, entrant));
        return;
    }
    let placed = |list: &ScoredList| {
        list.placings()
            .into_iter()
            .find(|placing| placing.id == entrant)
            .and_then(|placing| placing.place)
    };
    let already = list.entrants.iter().any(|e| e.id == entrant && e.withdrawn);
    if !already && placed(list).is_none() && list.withdraw(entrant).is_ok() {
        effect.withdrawn.push(WithdrawalEffect {
            division,
            entrant,
            decided: Vec::new(),
        });
    }
    match placed(list) {
        Some(Place::Withdrawn) | None => {}
        Some(place) => effect.kept.push((division, place)),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::bracket::{
        Attempt, AttemptOutcome, AttemptScores, SlotRef, TeamBout, TeamBoutResult, TeamMatchStatus,
    };
    use crate::{
        draw_festival, standings, Affiliation, AthleteEntry, Date, DelegationId, DivisionEntry,
        DivisionFormat, DivisionState, DrawEntrant, JudgeTotal, Medals, Mode, Outcome, Reporting,
        ScoredFormat, SeparationLevel, Sex, Side, SideStats, SparringVariant, StandingsInput,
        StandingsOrder, StandingsSettings, StrikeResult, TeamMember, TiedThird, TulFormat,
        TulsPerMeeting, VoteTally,
    };

    const STANDARD: Discipline = Discipline::Sparring(SparringVariant::Standard);
    const FULL_LIGHT: Discipline = Discipline::Sparring(SparringVariant::FullLight);
    const PERSON: EntryId = EntryId(1);

    fn e(i: i64) -> DivisionEntryId {
        DivisionEntryId(i)
    }

    fn s(round: u8, position: u32) -> SlotRef {
        SlotRef { round, position }
    }

    fn pair(round: u8, pair: u32) -> BoutKey {
        BoutKey::Main { round, pair }
    }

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

    fn play_out(b: &mut Bracket) {
        while let Some(&key) = b.pending_bouts().first() {
            red_wins(b, key);
        }
    }

    fn place_of(b: &Bracket, i: i64) -> Option<Place> {
        places(b).get(&e(i)).copied()
    }

    fn winning_method(b: &Bracket, key: BoutKey) -> AttemptOutcome {
        b.bout(key)
            .unwrap()
            .attempts
            .last()
            .unwrap()
            .outcome
            .clone()
    }

    fn won(side: Side, method: WinMethod) -> AttemptOutcome {
        AttemptOutcome::Winner { side, method }
    }

    fn athletes(ids: &[i64]) -> Vec<Participant> {
        ids.iter()
            .map(|i| Participant::Athlete(EntryId(*i)))
            .collect()
    }

    fn division(id: i64, discipline: Discipline, people: Vec<Participant>) -> Division {
        Division {
            id: DivisionId(id),
            code: None,
            name: None,
            source_category: None,
            mode: Mode::Individual,
            discipline,
            sex: Some(Sex::Male),
            age: None,
            qual: None,
            weight: None,
            round_rules: None,
            format: Division::format_for(discipline),
            reporting: Reporting::NonReporting,
            stage_format: None,
            tuls_per_meeting: TulsPerMeeting::One,
            tul_format: TulFormat::Standard,
            scored_format: None,
            third_place_match: false,
            entrants: (1i64..)
                .zip(people)
                .map(|(n, participant)| DivisionEntry {
                    id: e(id * 100 + n),
                    participant,
                    draw_number: None,
                })
                .collect(),
            seq: 0,
        }
    }

    /// Entrants in entry order, so that the first of the division is red in the first pair.
    fn drawn(id: i64, discipline: Discipline, people: Vec<Participant>) -> (Division, Bracket) {
        let d = division(id, discipline, people);
        let depth = Bracket::size_for(d.entrants.len());
        let mut b = Bracket::empty(depth);
        for (position, entry) in (0u32..).zip(&d.entrants) {
            b.place_entrant(s(depth, position), entry.id).unwrap();
        }
        (d, b)
    }

    fn listed(id: i64, discipline: Discipline, people: Vec<Participant>) -> (Division, ScoredList) {
        let d = division(id, discipline, people);
        assert_eq!(d.format, DivisionFormat::ScoredList);
        let ids: Vec<DivisionEntryId> = d.entrants.iter().map(|x| x.id).collect();
        let list = ScoredList::from_order(
            ScoredFormat::five_strikes(),
            TiedThird::ShareTwoBronzes,
            &ids,
        );
        (d, list)
    }

    fn strike_all(list: &mut ScoredList, id: DivisionEntryId, total: u32) {
        for strike_no in 1..=5u8 {
            let points = if strike_no == 1 { total } else { 0 };
            list.set_strike(id, 1, strike_no, StrikeResult::Points(points))
                .unwrap();
        }
    }

    fn dq(scope: DqScope, origin: Option<(DivisionId, BoutKey)>) -> Disqualification {
        Disqualification {
            id: DisqualificationId(1),
            participant: PERSON,
            reason: DqReason::OtherT38,
            scope,
            origin,
            at: None,
            note: String::new(),
        }
    }

    fn team(id: i64, members: &[i64], disciplines: &[Discipline]) -> Team {
        Team {
            id: TeamId(id),
            delegation_id: DelegationId(1),
            mode: Mode::Team,
            name: "Команда".into(),
            sex: None,
            age: None,
            qual: None,
            disciplines: disciplines.iter().copied().collect(),
            members: members
                .iter()
                .map(|i| TeamMember {
                    entry_id: EntryId(*i),
                    is_captain: false,
                    is_reserve: false,
                })
                .collect(),
            affiliation: Affiliation::default(),
        }
    }

    fn apply(
        brackets: &mut [(Division, Bracket)],
        scored: &mut [(Division, ScoredList)],
        teams: &[Team],
        disqualification: &Disqualification,
    ) -> Result<DqEffect, BracketError> {
        let mut world = DqWorld {
            brackets,
            scored,
            teams,
        };
        apply_disqualification(&mut world, disqualification)
    }

    fn athlete(id: i64, club: &str) -> AthleteEntry {
        AthleteEntry {
            id: EntryId(id),
            delegation_id: DelegationId(1),
            full_name: "Тестов Тест".into(),
            sex: Sex::Male,
            birth_date: Date::new(2014, 5, 5),
            sport_rank: None,
            tech_qual: None,
            tul_qual: None,
            weight: None,
            weight_text: String::new(),
            affiliation: Affiliation {
                federation: String::new(),
                club: club.into(),
                ..Affiliation::default()
            },
            is_judge: false,
            document: None,
            source_file: None,
            disciplines: BTreeSet::new(),
        }
    }

    // --- Brief tests ---

    #[test]
    fn default_scopes_follow_the_rules() {
        assert_eq!(
            DqReason::InsultedOfficials.default_scope(),
            DqScope::Tournament
        );
        assert_eq!(
            DqReason::WithdrewInProtest.default_scope(),
            DqScope::Tournament
        );
        assert_eq!(
            DqReason::ConcussionOrUnconscious.default_scope(),
            DqScope::Tournament
        );
        assert_eq!(
            DqReason::AccumulatedPenalties.default_scope(),
            DqScope::Bout
        );
        assert_eq!(
            DqReason::RefusedMedicalOrders.default_scope(),
            DqScope::Tournament
        );
        for reason in [
            DqReason::OtherT38,
            DqReason::NoShow,
            DqReason::EquipmentNotReplaced,
            DqReason::CoachNotReplaced,
            DqReason::ProtestDecision,
        ] {
            assert_eq!(reason.default_scope(), DqScope::Bout, "{reason:?}");
        }
    }

    #[test]
    fn bout_scope_touches_one_bout() {
        let key = pair(2, 0);
        let mut brackets = [
            drawn(1, STANDARD, athletes(&[1, 2, 3, 4])),
            drawn(2, Discipline::Tul, athletes(&[1, 5, 6, 7])),
        ];
        let tul_before = brackets[1].clone();
        let effect = apply(
            &mut brackets,
            &mut [],
            &[],
            &dq(DqScope::Bout, Some((DivisionId(1), key))),
        )
        .unwrap();

        let sparring = &brackets[0].1;
        assert_eq!(sparring.bout(key).unwrap().winner, Some(Side::Blue));
        assert_eq!(
            winning_method(sparring, key),
            won(Side::Blue, WinMethod::OpponentDisqualified)
        );
        assert_eq!(sparring.slot(s(2, 0)).unwrap().outcome, Outcome::Loss);
        assert_eq!(sparring.slot(s(1, 0)).unwrap().entrant, Some(e(102)));
        assert_eq!(place_of(sparring, 101), Some(Place::SharedThird));
        assert_eq!(brackets[1], tul_before);
        assert_eq!(
            effect.withdrawn,
            vec![WithdrawalEffect {
                division: DivisionId(1),
                entrant: e(101),
                decided: vec![key],
            }]
        );
    }

    #[test]
    fn discipline_scope_withdraws_same_discipline_only() {
        let mut brackets = [
            drawn(1, STANDARD, athletes(&[1, 2, 3, 4])),
            drawn(2, STANDARD, athletes(&[1, 5, 6, 7])),
            drawn(3, Discipline::Tul, athletes(&[1, 8, 9, 10])),
            drawn(4, FULL_LIGHT, athletes(&[1, 11, 12, 13])),
        ];
        let tul_before = brackets[2].clone();
        let full_light_before = brackets[3].clone();
        let effect = apply(
            &mut brackets,
            &mut [],
            &[],
            &dq(DqScope::Discipline, Some((DivisionId(1), pair(2, 0)))),
        )
        .unwrap();

        assert_eq!(place_of(&brackets[0].1, 101), Some(Place::Withdrawn));
        assert_eq!(place_of(&brackets[1].1, 201), Some(Place::Withdrawn));
        assert_eq!(brackets[2], tul_before);
        assert_eq!(brackets[3], full_light_before);
        assert_eq!(effect.withdrawn.len(), 2);
        assert_eq!(effect.withdrawn[1].division, DivisionId(2));
        assert_eq!(effect.withdrawn[1].decided, vec![pair(2, 0)]);
    }

    #[test]
    fn discipline_scope_from_a_scored_origin_withdraws_that_discipline() {
        let mut lists = [
            listed(1, Discipline::Breaking, athletes(&[1, 2])),
            listed(2, Discipline::Breaking, athletes(&[1, 3])),
            listed(3, Discipline::PowerMeter, athletes(&[1, 4])),
        ];
        let power_before = lists[2].clone();
        apply(
            &mut [],
            &mut lists,
            &[],
            &dq(DqScope::Discipline, Some((DivisionId(1), pair(1, 0)))),
        )
        .unwrap();
        assert!(lists[0].1.entrants.iter().any(|x| x.withdrawn));
        assert!(lists[1].1.entrants.iter().any(|x| x.withdrawn));
        assert_eq!(lists[2], power_before);
    }

    #[test]
    fn tournament_scope_withdraws_everywhere_and_keeps_medals() {
        let (tul_division, mut tul) = drawn(1, Discipline::Tul, athletes(&[1, 2, 3, 4]));
        play_out(&mut tul);
        assert_eq!(place_of(&tul, 101), Some(Place::Exact(1)));
        let (sparring_division, sparring) = drawn(2, STANDARD, athletes(&[1, 5, 6, 7]));
        let (breaking_division, mut breaking) = listed(3, Discipline::Breaking, athletes(&[1, 8]));
        strike_all(&mut breaking, e(302), 7);

        let tul_before = tul.clone();
        let mut brackets = [(tul_division, tul), (sparring_division, sparring)];
        let mut lists = [(breaking_division, breaking)];
        let effect = apply(
            &mut brackets,
            &mut lists,
            &[],
            &dq(DqScope::Tournament, None),
        )
        .unwrap();

        let sparring = &brackets[1].1;
        assert_eq!(place_of(sparring, 201), Some(Place::Withdrawn));
        assert_eq!(sparring.slot(s(1, 0)).unwrap().entrant, Some(e(202)));
        assert_eq!(
            winning_method(sparring, pair(2, 0)),
            won(Side::Blue, WinMethod::OpponentDisqualified)
        );
        assert!(lists[0].1.entrants[0].withdrawn);
        assert_eq!(lists[0].1.placings()[0].place, Some(Place::Withdrawn));
        assert_eq!(brackets[0].1, tul_before);
        assert_eq!(place_of(&brackets[0].1, 101), Some(Place::Exact(1)));
        assert!(effect.kept.contains(&(DivisionId(1), Place::Exact(1))));
        assert_eq!(effect.kept.len(), 1);
        assert_eq!(
            effect.withdrawn,
            vec![
                WithdrawalEffect {
                    division: DivisionId(2),
                    entrant: e(201),
                    decided: vec![pair(2, 0)],
                },
                WithdrawalEffect {
                    division: DivisionId(3),
                    entrant: e(301),
                    decided: Vec::new(),
                },
            ]
        );

        let entries: Vec<AthleteEntry> = (1..=8)
            .map(|i| athlete(i, if i == 1 { "наш" } else { "другой" }))
            .collect();
        let rows = standings(
            &StandingsInput {
                divisions: &brackets,
                scored: &lists,
                entries: &entries,
                teams: &[],
            },
            &StandingsSettings {
                order: StandingsOrder::Medals,
                points: Vec::new(),
                medal_min_entrants: 2,
                level: SeparationLevel::Club,
                count_festival_medals: false,
            },
        );
        let ours = rows.iter().find(|row| row.label == "наш").unwrap();
        assert_eq!(
            ours.medals,
            Medals {
                gold: 1,
                silver: 0,
                bronze: 0,
                festival: 0
            }
        );
    }

    #[test]
    fn waiting_slot_is_decided_when_the_opponent_arrives() {
        let mut b = filled(3, 8);
        red_wins(&mut b, pair(3, 0));
        assert_eq!(b.slot(s(2, 0)).unwrap().entrant, Some(e(1)));

        let decided = b
            .withdraw_entrant(e(1), WinMethod::OpponentDisqualified)
            .unwrap();
        assert!(decided.is_empty());
        assert_eq!(b.slot(s(2, 0)).unwrap().outcome, Outcome::Withdrawn);
        assert_eq!(
            b.withdraw_methods.get(&e(1)),
            Some(&WinMethod::OpponentDisqualified)
        );
        assert!(!b.bouts.contains_key(&pair(2, 0)));

        b.decide(pair(3, 1), Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        assert_eq!(b.bout(pair(2, 0)).unwrap().winner, Some(Side::Blue));
        assert_eq!(
            winning_method(&b, pair(2, 0)),
            won(Side::Blue, WinMethod::OpponentDisqualified)
        );
        assert_eq!(b.slot(s(1, 0)).unwrap().entrant, Some(e(4)));
        assert_eq!(b.slot(s(2, 0)).unwrap().outcome, Outcome::Withdrawn);
        assert_eq!(b.slot(s(2, 1)).unwrap().outcome, Outcome::Win);
        assert!(b.withdraw_methods.is_empty());
        assert_eq!(place_of(&b, 1), Some(Place::Withdrawn));
    }

    #[test]
    fn withdrawal_at_the_final_gives_the_opponent_gold_and_the_silver_is_empty() {
        let mut b = filled(2, 4);
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        let decided = b
            .withdraw_entrant(e(1), WinMethod::OpponentDisqualified)
            .unwrap();
        assert_eq!(decided, vec![pair(1, 0)]);
        assert_eq!(place_of(&b, 1), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 3), Some(Place::Exact(1)));
        assert!(places(&b).values().all(|p| *p != Place::Exact(2)));
        assert_eq!(place_of(&b, 2), Some(Place::SharedThird));
        assert_eq!(place_of(&b, 4), Some(Place::SharedThird));
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn missing_origin_is_refused() {
        let mut brackets = [drawn(1, STANDARD, athletes(&[1, 2]))];
        let before = brackets.clone();
        for scope in [DqScope::Bout, DqScope::Discipline] {
            assert_eq!(
                apply(&mut brackets, &mut [], &[], &dq(scope, None)),
                Err(BracketError::MissingOrigin)
            );
        }
        assert_eq!(brackets, before);
        assert!(apply(&mut brackets, &mut [], &[], &dq(DqScope::Tournament, None)).is_ok());
    }

    #[test]
    fn team_membership_is_reported_not_withdrawn() {
        let teams = [
            team(9, &[1, 2, 3], &[STANDARD]),
            team(8, &[4, 5, 6], &[STANDARD]),
        ];
        let people = vec![Participant::Team(TeamId(9)), Participant::Team(TeamId(8))];
        let mut brackets = [
            drawn(1, STANDARD, people),
            drawn(2, Discipline::Tul, athletes(&[1, 7])),
        ];
        let team_before = brackets[0].clone();
        let effect = apply(
            &mut brackets,
            &mut [],
            &teams,
            &dq(DqScope::Tournament, None),
        )
        .unwrap();
        assert_eq!(effect.team_memberships, vec![TeamId(9)]);
        assert_eq!(brackets[0], team_before);
        assert_eq!(place_of(&brackets[1].1, 201), Some(Place::Withdrawn));
        assert_eq!(effect.withdrawn.len(), 1);
    }

    #[test]
    fn applying_twice_changes_nothing() {
        let (tul_division, mut tul) = drawn(1, Discipline::Tul, athletes(&[1, 2]));
        play_out(&mut tul);
        let mut brackets = [
            (tul_division, tul),
            drawn(2, STANDARD, athletes(&[1, 3, 4, 5])),
        ];
        let mut lists = [listed(3, Discipline::Breaking, athletes(&[1, 6]))];
        let teams = [team(9, &[1], &[STANDARD])];
        let tournament = dq(DqScope::Tournament, None);

        let first = apply(&mut brackets, &mut lists, &teams, &tournament).unwrap();
        assert_eq!(first.withdrawn.len(), 2);
        let (brackets_once, lists_once) = (brackets.clone(), lists.clone());
        let second = apply(&mut brackets, &mut lists, &teams, &tournament).unwrap();
        assert_eq!(brackets, brackets_once);
        assert_eq!(lists, lists_once);
        assert!(second.withdrawn.is_empty());
        assert_eq!(second.kept, first.kept);
        assert_eq!(second.team_memberships, first.team_memberships);

        let mut brackets = [drawn(1, STANDARD, athletes(&[1, 2, 3, 4]))];
        let bout = dq(DqScope::Bout, Some((DivisionId(1), pair(2, 0))));
        apply(&mut brackets, &mut [], &[], &bout).unwrap();
        let once = brackets.clone();
        let second = apply(&mut brackets, &mut [], &[], &bout).unwrap();
        assert_eq!(brackets, once);
        assert_eq!(
            second.withdrawn,
            vec![WithdrawalEffect {
                division: DivisionId(1),
                entrant: e(101),
                decided: Vec::new(),
            }]
        );
    }

    // --- The reason keeps its way of winning (ruling P53) ---

    fn for_reason(
        reason: DqReason,
        scope: DqScope,
        origin: Option<(DivisionId, BoutKey)>,
    ) -> Disqualification {
        Disqualification {
            reason,
            ..dq(scope, origin)
        }
    }

    #[test]
    fn each_reason_has_its_win_method() {
        for (reason, method) in [
            (
                DqReason::AccumulatedPenalties,
                WinMethod::OpponentAccumulatedPenalties,
            ),
            (DqReason::NoShow, WinMethod::OpponentNoShow),
            (
                DqReason::EquipmentNotReplaced,
                WinMethod::OpponentEquipmentNotReplaced,
            ),
            (
                DqReason::CoachNotReplaced,
                WinMethod::OpponentCoachNotReplaced,
            ),
            (
                DqReason::RefusedMedicalOrders,
                WinMethod::OpponentRefusedMedicalOrders,
            ),
            (DqReason::OtherT38, WinMethod::OpponentDisqualified),
            (DqReason::InsultedOfficials, WinMethod::OpponentDisqualified),
            (
                DqReason::ConcussionOrUnconscious,
                WinMethod::OpponentDisqualified,
            ),
            (DqReason::WithdrewInProtest, WinMethod::OpponentDisqualified),
            (DqReason::ProtestDecision, WinMethod::OpponentDisqualified),
        ] {
            assert_eq!(reason.win_method(), method, "{reason:?}");
        }
    }

    #[test]
    fn the_reason_reaches_the_bout_under_every_scope() {
        let key = pair(2, 0);
        let origin = Some((DivisionId(1), key));
        for scope in [DqScope::Bout, DqScope::Discipline, DqScope::Tournament] {
            let mut brackets = [drawn(1, STANDARD, athletes(&[1, 2, 3, 4]))];
            let origin = if scope == DqScope::Tournament {
                None
            } else {
                origin
            };
            apply(
                &mut brackets,
                &mut [],
                &[],
                &for_reason(DqReason::NoShow, scope, origin),
            )
            .unwrap();
            assert_eq!(
                winning_method(&brackets[0].1, key),
                won(Side::Blue, WinMethod::OpponentNoShow),
                "{scope:?}"
            );
        }
    }

    #[test]
    fn a_waiting_withdrawal_keeps_the_method_of_its_reason() {
        let mut brackets = [drawn(1, STANDARD, athletes(&[1, 2, 3, 4, 5, 6, 7, 8]))];
        red_wins(&mut brackets[0].1, pair(3, 0));
        apply(
            &mut brackets,
            &mut [],
            &[],
            &for_reason(DqReason::CoachNotReplaced, DqScope::Tournament, None),
        )
        .unwrap();
        assert_eq!(
            brackets[0].1.withdraw_methods.get(&e(101)),
            Some(&WinMethod::OpponentCoachNotReplaced)
        );
    }

    #[test]
    fn a_no_show_recorded_on_the_bout_first_still_goes_in_the_journal() {
        let key = pair(2, 0);
        let mut brackets = [drawn(1, STANDARD, athletes(&[1, 2, 3, 4]))];
        brackets[0]
            .1
            .decide(key, Side::Blue, WinMethod::OpponentNoShow)
            .unwrap();
        let once = brackets.clone();
        let origin = Some((DivisionId(1), key));
        let effect = apply(
            &mut brackets,
            &mut [],
            &[],
            &for_reason(DqReason::NoShow, DqScope::Bout, origin),
        )
        .unwrap();
        assert_eq!(brackets, once);
        assert_eq!(
            effect.withdrawn,
            vec![WithdrawalEffect {
                division: DivisionId(1),
                entrant: e(101),
                decided: Vec::new(),
            }]
        );
        // Another way of winning does not fit what the bout records.
        assert_eq!(
            apply(
                &mut brackets,
                &mut [],
                &[],
                &for_reason(DqReason::OtherT38, DqScope::Bout, origin),
            ),
            Err(BracketError::AlreadyDecided(key))
        );
    }

    // --- A person the list does not hold ---

    #[test]
    fn a_person_missing_from_the_list_is_reported_as_not_drawn() {
        let d = division(1, Discipline::Breaking, athletes(&[1, 2]));
        let only_second = [d.entrants[1].id];
        let list = ScoredList::from_order(
            ScoredFormat::five_strikes(),
            TiedThird::ShareTwoBronzes,
            &only_second,
        );
        let mut lists = [(d, list)];
        let before = lists.clone();
        let effect = apply(&mut [], &mut lists, &[], &dq(DqScope::Tournament, None)).unwrap();
        assert_eq!(effect.not_drawn, vec![(DivisionId(1), e(101))]);
        assert_eq!(effect.withdrawn, vec![]);
        assert_eq!(lists, before);
    }

    // --- Scope details ---

    #[test]
    fn a_bad_origin_is_refused_and_changes_nothing() {
        let mut brackets = [drawn(1, STANDARD, athletes(&[1, 2, 3, 4]))];
        let mut lists = [listed(2, Discipline::Breaking, athletes(&[1, 5]))];
        let (brackets_before, lists_before) = (brackets.clone(), lists.clone());
        let elsewhere = (DivisionId(7), pair(2, 0));
        for scope in [DqScope::Bout, DqScope::Discipline] {
            assert_eq!(
                apply(&mut brackets, &mut lists, &[], &dq(scope, Some(elsewhere))),
                Err(BracketError::MissingOrigin)
            );
        }
        let other_pair = dq(DqScope::Bout, Some((DivisionId(1), pair(2, 1))));
        assert_eq!(
            apply(&mut brackets, &mut lists, &[], &other_pair),
            Err(BracketError::UnknownEntrant(e(101)))
        );
        let scored_origin = dq(DqScope::Bout, Some((DivisionId(2), pair(1, 0))));
        assert_eq!(
            apply(&mut brackets, &mut lists, &[], &scored_origin),
            Err(BracketError::NoSuchBout(pair(1, 0)))
        );
        let mut stranger = dq(DqScope::Bout, Some((DivisionId(1), pair(2, 0))));
        stranger.participant = EntryId(99);
        assert_eq!(
            apply(&mut brackets, &mut lists, &[], &stranger),
            Err(BracketError::MissingOrigin)
        );
        assert_eq!(brackets, brackets_before);
        assert_eq!(lists, lists_before);
    }

    #[test]
    fn bout_scope_on_a_decided_bout_with_another_result_is_refused() {
        let key = pair(2, 0);
        let mut brackets = [drawn(1, STANDARD, athletes(&[1, 2, 3, 4]))];
        red_wins(&mut brackets[0].1, key);
        assert_eq!(
            apply(
                &mut brackets,
                &mut [],
                &[],
                &dq(DqScope::Bout, Some((DivisionId(1), key)))
            ),
            Err(BracketError::AlreadyDecided(key))
        );
    }

    #[test]
    fn a_team_member_disqualified_for_a_bout_leaves_the_team_match_alone() {
        let teams = [
            team(9, &[1, 2, 3], &[STANDARD]),
            team(7, &[1], &[Discipline::Tul]),
        ];
        let people = vec![Participant::Team(TeamId(9)), Participant::Team(TeamId(8))];
        let mut brackets = [drawn(1, STANDARD, people)];
        let before = brackets.clone();
        let effect = apply(
            &mut brackets,
            &mut [],
            &teams,
            &dq(DqScope::Bout, Some((DivisionId(1), pair(1, 0)))),
        )
        .unwrap();
        assert_eq!(brackets, before);
        assert_eq!(effect.team_memberships, vec![TeamId(9)]);
        assert!(effect.withdrawn.is_empty());
    }

    #[test]
    fn discipline_scope_reports_teams_of_that_discipline_only() {
        let teams = [
            team(9, &[1], &[STANDARD]),
            team(7, &[1], &[Discipline::Tul]),
            team(6, &[2], &[STANDARD]),
        ];
        let mut brackets = [drawn(1, STANDARD, athletes(&[1, 3]))];
        let effect = apply(
            &mut brackets,
            &mut [],
            &teams,
            &dq(DqScope::Discipline, Some((DivisionId(1), pair(1, 0)))),
        )
        .unwrap();
        assert_eq!(effect.team_memberships, vec![TeamId(9)]);

        let mut brackets = [drawn(1, STANDARD, athletes(&[1, 3]))];
        let effect = apply(
            &mut brackets,
            &mut [],
            &teams,
            &dq(DqScope::Tournament, None),
        )
        .unwrap();
        assert_eq!(effect.team_memberships, vec![TeamId(9), TeamId(7)]);
    }

    #[test]
    fn places_earned_in_an_unfinished_division_are_kept() {
        let (d, mut b) = drawn(1, STANDARD, athletes(&[1, 2, 3, 4]));
        b.decide(pair(2, 0), Side::Blue, WinMethod::ManualEntry)
            .unwrap();
        let before = b.clone();
        let mut brackets = [(d, b)];
        let effect = apply(&mut brackets, &mut [], &[], &dq(DqScope::Tournament, None)).unwrap();
        assert_eq!(brackets[0].1, before);
        assert_eq!(effect.kept, vec![(DivisionId(1), Place::SharedThird)]);
        assert!(effect.withdrawn.is_empty());
    }

    #[test]
    fn a_draft_division_is_left_alone() {
        let d = division(1, STANDARD, athletes(&[1, 2]));
        let mut brackets = [(d, Bracket::empty(1))];
        let before = brackets.clone();
        let effect = apply(&mut brackets, &mut [], &[], &dq(DqScope::Tournament, None)).unwrap();
        assert_eq!(brackets, before);
        assert!(effect.withdrawn.is_empty() && effect.kept.is_empty());
        assert_eq!(effect.not_drawn, vec![(DivisionId(1), e(101))]);

        // Reported each time, and only for a division in scope that holds the person.
        let again = apply(&mut brackets, &mut [], &[], &dq(DqScope::Tournament, None)).unwrap();
        assert_eq!(again.not_drawn, effect.not_drawn);

        let (drawn_division, drawn_bracket) = drawn(2, STANDARD, athletes(&[1, 3]));
        let mut brackets = [
            (drawn_division, drawn_bracket),
            (division(3, STANDARD, athletes(&[1, 4])), Bracket::empty(1)),
            (
                division(4, Discipline::Tul, athletes(&[1, 5])),
                Bracket::empty(1),
            ),
            (division(5, STANDARD, athletes(&[6, 7])), Bracket::empty(1)),
        ];
        let effect = apply(
            &mut brackets,
            &mut [],
            &[],
            &dq(DqScope::Discipline, Some((DivisionId(2), pair(1, 0)))),
        )
        .unwrap();
        assert_eq!(effect.not_drawn, vec![(DivisionId(3), e(301))]);
        assert_eq!(effect.withdrawn.len(), 1);
    }

    #[test]
    fn a_finished_scored_list_is_not_changed() {
        let (d, mut list) = listed(1, Discipline::Breaking, athletes(&[1, 2]));
        strike_all(&mut list, e(101), 9);
        strike_all(&mut list, e(102), 7);
        let before = list.clone();
        let mut lists = [(d, list)];
        let effect = apply(&mut [], &mut lists, &[], &dq(DqScope::Tournament, None)).unwrap();
        assert_eq!(lists[0].1, before);
        assert_eq!(effect.kept, vec![(DivisionId(1), Place::Exact(1))]);
        assert!(effect.withdrawn.is_empty());
    }

    #[test]
    fn a_member_of_an_open_tie_withdraws_from_the_list() {
        let (d, mut list) = listed(1, Discipline::Breaking, athletes(&[1, 2, 3]));
        strike_all(&mut list, e(101), 9);
        strike_all(&mut list, e(102), 9);
        strike_all(&mut list, e(103), 5);
        assert_eq!(list.required_rerounds().len(), 1);
        let mut lists = [(d, list)];
        let effect = apply(&mut [], &mut lists, &[], &dq(DqScope::Tournament, None)).unwrap();
        assert!(lists[0].1.entrants[0].withdrawn);
        assert_eq!(effect.withdrawn.len(), 1);
        assert!(lists[0].1.required_rerounds().is_empty());
    }

    // --- withdraw_entrant ---

    #[test]
    fn only_entrants_still_alive_are_touched() {
        let mut b = filled(2, 4);
        assert_eq!(
            b.withdraw_entrant(e(99), WinMethod::OpponentWithdrew),
            Err(BracketError::UnknownEntrant(e(99)))
        );
        play_out(&mut b);
        let finished = b.clone();
        for i in 1..=4 {
            assert_eq!(
                b.withdraw_entrant(e(i), WinMethod::OpponentWithdrew),
                Ok(Vec::new())
            );
        }
        assert_eq!(b, finished);

        let mut lone = filled(0, 1);
        let before = lone.clone();
        assert_eq!(
            lone.withdraw_entrant(e(1), WinMethod::OpponentWithdrew),
            Ok(Vec::new())
        );
        assert_eq!(lone, before);
    }

    #[test]
    fn a_chain_of_automatic_decisions_uses_each_withdrawers_method() {
        let mut b = Bracket::empty(2);
        for (position, i) in [(0, 1), (2, 3), (3, 4)] {
            b.place_entrant(s(2, position), e(i)).unwrap();
        }
        assert_eq!(b.slot(s(1, 0)).unwrap().outcome, Outcome::Walkover);
        assert_eq!(
            b.withdraw_entrant(e(1), WinMethod::OpponentDisqualified),
            Ok(Vec::new())
        );
        assert_eq!(b.slot(s(1, 0)).unwrap().outcome, Outcome::Withdrawn);
        assert_eq!(
            b.withdraw_entrant(e(3), WinMethod::OpponentWithdrew),
            Ok(vec![pair(2, 1), pair(1, 0)])
        );
        assert_eq!(
            winning_method(&b, pair(2, 1)),
            won(Side::Blue, WinMethod::OpponentWithdrew)
        );
        assert_eq!(
            winning_method(&b, pair(1, 0)),
            won(Side::Blue, WinMethod::OpponentDisqualified)
        );
        assert_eq!(place_of(&b, 4), Some(Place::Exact(1)));
        assert_eq!(place_of(&b, 1), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 3), Some(Place::Withdrawn));
        assert!(b.withdraw_methods.is_empty());
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn the_automatic_decision_follows_the_attempts_already_recorded() {
        let mut b = filled(1, 2);
        let tie = Attempt {
            seq: 3,
            scores: AttemptScores::None,
            outcome: AttemptOutcome::Tie,
            duration_seconds: None,
        };
        b.record_attempt(pair(1, 0), tie).unwrap();
        b.withdraw_entrant(e(1), WinMethod::OpponentDisqualified)
            .unwrap();
        let bout = b.bout(pair(1, 0)).unwrap();
        assert_eq!(bout.attempts.len(), 2);
        assert_eq!(bout.attempts[1].seq, 4);
        assert_eq!(bout.attempts[1].scores, AttemptScores::None);
        assert_eq!(bout.winner, Some(Side::Blue));
    }

    #[test]
    fn a_bout_with_a_withdrawn_side_is_played_only_by_the_automatic_decision() {
        let key = pair(2, 0);
        let manual = Attempt {
            seq: 1,
            scores: AttemptScores::None,
            outcome: won(Side::Red, WinMethod::ManualEntry),
            duration_seconds: None,
        };
        for sides in [&[0][..], &[1], &[0, 1]] {
            let mut b = filled(2, 4);
            for &side in sides {
                b.slots[2][side].outcome = Outcome::Withdrawn;
            }
            let before = b.clone();
            let not_ready = Err(BracketError::BoutNotReady(key));
            assert_eq!(b.decide(key, Side::Blue, WinMethod::ManualEntry), not_ready);
            assert_eq!(b.record_attempt(key, manual.clone()).map(|_| ()), not_ready);
            assert_eq!(b.start_team_match(key, None, None, 0, 0, 5), not_ready);
            assert_eq!(b, before);
        }

        let mut b = filled(2, 4);
        b.withdraw_entrant(e(1), WinMethod::OpponentDisqualified)
            .unwrap();
        let decided = b.clone();
        assert_eq!(
            b.decide(key, Side::Blue, WinMethod::OpponentDisqualified),
            Ok(()),
            "a replay of the automatic decision changes nothing"
        );
        assert_eq!(
            b.decide(key, Side::Red, WinMethod::ManualEntry),
            Err(BracketError::AlreadyDecided(key))
        );
        assert_eq!(b, decided);
    }

    #[test]
    fn undoing_the_automatic_decision_brings_the_entrant_back() {
        let mut b = filled(2, 4);
        b.withdraw_entrant(e(1), WinMethod::OpponentDisqualified)
            .unwrap();
        assert_eq!(place_of(&b, 1), Some(Place::Withdrawn));
        b.undo_last_attempt(pair(2, 0)).unwrap();
        assert_eq!(b, filled(2, 4));
    }

    #[test]
    fn a_win_under_a_waiting_withdrawal_cannot_be_undone() {
        let mut b = filled(3, 8);
        red_wins(&mut b, pair(3, 0));
        b.withdraw_entrant(e(1), WinMethod::OpponentWithdrew)
            .unwrap();
        let waiting = b.clone();
        assert_eq!(
            b.undo_last_attempt(pair(3, 0)),
            Err(BracketError::LaterBoutPlayed)
        );
        assert_eq!(b, waiting);
    }

    #[test]
    fn an_opponent_arriving_by_an_edit_is_decided_too() {
        let mut b = Bracket::empty(2);
        for (position, i) in [(0, 1), (2, 3), (3, 4)] {
            b.place_entrant(s(2, position), e(i)).unwrap();
        }
        b.withdraw_entrant(e(1), WinMethod::OpponentDisqualified)
            .unwrap();
        b.remove_entrant(e(4), false).unwrap();
        assert_eq!(b.slot(s(1, 1)).unwrap().entrant, Some(e(3)));
        assert_eq!(
            winning_method(&b, pair(1, 0)),
            won(Side::Blue, WinMethod::OpponentDisqualified)
        );
        assert_eq!(place_of(&b, 3), Some(Place::Exact(1)));
    }

    #[test]
    fn removing_a_waiting_entrant_forgets_its_method() {
        let mut b = Bracket::empty(2);
        for (position, i) in [(0, 1), (2, 3), (3, 4)] {
            b.place_entrant(s(2, position), e(i)).unwrap();
        }
        b.withdraw_entrant(e(1), WinMethod::OpponentDisqualified)
            .unwrap();
        b.remove_entrant(e(1), false).unwrap();
        assert!(b.withdraw_methods.is_empty());
        assert!(b.pending_bouts().contains(&pair(2, 1)));
    }

    #[test]
    fn a_waiting_withdrawal_survives_a_json_round_trip() {
        let mut b = filled(3, 8);
        red_wins(&mut b, pair(3, 0));
        b.withdraw_entrant(e(1), WinMethod::OpponentNoShow).unwrap();
        let text = serde_json::to_string(&b).unwrap();
        assert_eq!(serde_json::from_str::<Bracket>(&text).unwrap(), b);
    }

    // --- Vacant ---

    #[test]
    fn nobody_left_to_come_passes_a_vacant_upward() {
        let mut b = Bracket::empty(3);
        b.place_entrant_at(s(3, 0), e(1)).unwrap();
        b.place_entrant_at(s(2, 2), e(2)).unwrap();
        b.place_entrant_at(s(2, 3), e(3)).unwrap();
        let number = b.bout(pair(2, 1)).unwrap().number;

        assert_eq!(
            b.withdraw_entrant(e(1), WinMethod::OpponentWithdrew),
            Ok(Vec::new())
        );
        assert_eq!(b.slot(s(3, 0)).unwrap().outcome, Outcome::Withdrawn);
        assert_eq!(b.slot(s(2, 0)).unwrap().outcome, Outcome::Vacant);
        assert_eq!(b.slot(s(1, 0)).unwrap().outcome, Outcome::Vacant);
        assert_eq!(b.slot(s(0, 0)).unwrap().entrant, None);
        assert_eq!(b.pending_bouts(), vec![pair(2, 1)]);

        red_wins(&mut b, pair(2, 1));
        assert_eq!(b.bout(pair(2, 1)).unwrap().number, number);
        assert_eq!(b.slot(s(0, 0)).unwrap().entrant, Some(e(2)));
        assert_eq!(b.slot(s(0, 0)).unwrap().outcome, Outcome::Walkover);
        assert_eq!(place_of(&b, 2), Some(Place::Exact(1)));
        assert_eq!(
            place_of(&b, 3),
            Some(Place::SharedThird),
            "the table goes by round"
        );
        assert_eq!(place_of(&b, 1), Some(Place::Withdrawn));
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn a_vacant_champion_slot_finishes_the_division() {
        let mut b = Bracket::empty(1);
        b.place_entrant_at(s(1, 0), e(1)).unwrap();
        b.withdraw_entrant(e(1), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(b.slot(s(0, 0)).unwrap().outcome, Outcome::Vacant);
        assert_eq!(b.state(), DivisionState::Finished);
    }

    #[test]
    fn numbers_stay_when_a_withdrawal_decides_bouts() {
        let mut b = filled(3, 8);
        let numbers = |b: &Bracket| -> Vec<(BoutKey, u32)> {
            b.bouts.values().map(|x| (x.key, x.number)).collect()
        };
        let before = numbers(&b);
        b.withdraw_entrant(e(3), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(numbers(&b)[..4], before[..4]);
    }

    // --- Third place ---

    fn semifinals_with_third_place() -> Bracket {
        let mut b = filled(2, 4);
        b.set_third_place_match(true).unwrap();
        b
    }

    #[test]
    fn a_withdrawn_semifinalist_leaves_no_third_place_bout() {
        let mut b = semifinals_with_third_place();
        b.withdraw_entrant(e(1), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(
            b.bout_position(BoutKey::ThirdPlace),
            Err(BracketError::NoSuchBout(BoutKey::ThirdPlace))
        );
        red_wins(&mut b, pair(2, 1));
        assert!(!b.bouts.contains_key(&BoutKey::ThirdPlace));
        assert_eq!(place_of(&b, 4), Some(Place::Exact(3)), "ruling P15");
        play_out(&mut b);
        assert_eq!(place_of(&b, 1), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 4), Some(Place::Exact(3)));
        assert_eq!(b.state(), DivisionState::Finished);

        // The other order: that semifinal's loser is known first.
        let mut b = semifinals_with_third_place();
        red_wins(&mut b, pair(2, 0));
        assert_eq!(place_of(&b, 2), Some(Place::SharedThird));
        b.withdraw_entrant(e(3), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(place_of(&b, 2), Some(Place::Exact(3)));
        assert!(b.pending_bouts().contains(&pair(1, 0)));
        assert!(!b.pending_bouts().contains(&BoutKey::ThirdPlace));
    }

    #[test]
    fn a_withdrawn_finalist_leaves_the_third_place_bout_alone() {
        let mut b = semifinals_with_third_place();
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        b.withdraw_entrant(e(1), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(b.pending_bouts(), vec![BoutKey::ThirdPlace]);
        red_wins(&mut b, BoutKey::ThirdPlace);
        assert_eq!(place_of(&b, 2), Some(Place::Exact(3)));
        assert_eq!(place_of(&b, 4), Some(Place::Exact(4)));
        assert_eq!(place_of(&b, 3), Some(Place::Exact(1)));
    }

    #[test]
    fn a_semifinal_loser_can_withdraw_from_the_third_place_bout() {
        let mut b = semifinals_with_third_place();
        red_wins(&mut b, pair(2, 0));
        red_wins(&mut b, pair(2, 1));
        assert_eq!(
            b.withdraw_entrant(e(2), WinMethod::OpponentDisqualified),
            Ok(vec![BoutKey::ThirdPlace])
        );
        assert_eq!(
            winning_method(&b, BoutKey::ThirdPlace),
            won(Side::Blue, WinMethod::OpponentDisqualified)
        );
        assert_eq!(place_of(&b, 2), Some(Place::Withdrawn));
        assert_eq!(place_of(&b, 4), Some(Place::Exact(3)));
        assert_eq!(b.pending_bouts(), vec![pair(1, 0)]);
    }

    #[test]
    fn a_semifinal_loser_waits_for_the_other_loser_like_anyone_else() {
        let mut b = semifinals_with_third_place();
        red_wins(&mut b, pair(2, 0));
        let once = {
            b.withdraw_entrant(e(2), WinMethod::OpponentDisqualified)
                .unwrap();
            b.clone()
        };
        assert_eq!(
            b.withdraw_entrant(e(2), WinMethod::OpponentDisqualified),
            Ok(Vec::new())
        );
        assert_eq!(b, once);
        assert_eq!(place_of(&b, 2), Some(Place::Withdrawn));
        assert_eq!(
            b.undo_last_attempt(pair(2, 0)),
            Err(BracketError::LaterBoutPlayed)
        );
        assert_eq!(
            b.set_third_place_match(false),
            Err(BracketError::AlreadyDecided(BoutKey::ThirdPlace))
        );
        assert_eq!(b, once);

        red_wins(&mut b, pair(2, 1));
        assert_eq!(
            b.bout(BoutKey::ThirdPlace).unwrap().winner,
            Some(Side::Blue)
        );
        assert_eq!(place_of(&b, 4), Some(Place::Exact(3)));
        assert_eq!(place_of(&b, 2), Some(Place::Withdrawn));
    }

    #[test]
    fn a_semifinal_loser_withdrawing_with_no_opponent_left_loses_the_bronze() {
        let mut b = semifinals_with_third_place();
        red_wins(&mut b, pair(2, 0));
        b.withdraw_entrant(e(2), WinMethod::OpponentWithdrew)
            .unwrap();
        b.withdraw_entrant(e(3), WinMethod::OpponentWithdrew)
            .unwrap();
        assert_eq!(place_of(&b, 2), Some(Place::Withdrawn));
        assert!(!b.bouts.contains_key(&BoutKey::ThirdPlace));
    }

    #[test]
    fn with_no_third_place_bout_a_semifinal_loser_holds_the_bronze() {
        let mut b = filled(2, 4);
        red_wins(&mut b, pair(2, 0));
        let before = b.clone();
        assert_eq!(
            b.withdraw_entrant(e(2), WinMethod::OpponentWithdrew),
            Ok(Vec::new())
        );
        assert_eq!(b, before);
        assert_eq!(place_of(&b, 2), Some(Place::SharedThird));
    }

    // --- Team match ---

    #[test]
    fn a_team_match_decided_from_outside_keeps_its_own_record() {
        let key = pair(1, 0);
        let bout = |seq| TeamBout {
            seq,
            red_fighter: None,
            blue_fighter: None,
            result: TeamBoutResult::Voted {
                judges: vec![JudgeTotal::default(); 4],
                red: SideStats::default(),
                blue: SideStats::default(),
                tally: VoteTally {
                    red: 1,
                    blue: 3,
                    tie: 0,
                },
            },
        };
        let mut b = filled(1, 2);
        b.start_team_match(key, None, None, 0, 0, 5).unwrap();
        let running = b.record_team_bout(key, bout(1)).unwrap();
        assert!(matches!(
            running,
            TeamMatchStatus::InProgress { played: 1, .. }
        ));

        assert_eq!(
            b.withdraw_entrant(e(2), WinMethod::OpponentWithdrew),
            Ok(vec![key])
        );
        assert_eq!(b.bout(key).unwrap().winner, Some(Side::Red));
        assert_eq!(place_of(&b, 1), Some(Place::Exact(1)));
        // The status reads the record of the bouts fought; the winner lives on the bout.
        assert_eq!(b.team_match_status(key), Ok(running.clone()));
        assert_eq!(b.record_team_bout(key, bout(1)), Ok(running));
        assert_eq!(
            b.record_team_bout(key, bout(2)),
            Err(BracketError::AlreadyDecided(key))
        );
    }

    // --- Festival ---

    #[test]
    fn a_part_winner_withdrawing_in_the_main_bracket_keeps_the_festival_medal() {
        let entrants: Vec<DrawEntrant> = (1..=8)
            .map(|i| DrawEntrant {
                id: e(i),
                key: None,
                seed: None,
            })
            .collect();
        let mut b = draw_festival(&entrants, 7).unwrap().0;
        assert_eq!(b.festival.as_ref().unwrap().main_round, 1);
        while let Some(&key) = b.pending_bouts().first() {
            if b.bout_part(key).is_none() {
                break;
            }
            red_wins(&mut b, key);
        }
        let earned = b.festival_medals();
        assert_eq!(earned.len(), 8);
        let main_final = pair(1, 0);
        assert_eq!(b.pending_bouts(), vec![main_final]);
        let (Some(out), Some(opponent)) = b.bout_entrants(main_final).unwrap() else {
            panic!("the part winners are at their roots");
        };

        assert_eq!(
            b.withdraw_entrant(out, WinMethod::OpponentDisqualified),
            Ok(vec![main_final])
        );
        assert_eq!(b.slot(s(1, 0)).unwrap().outcome, Outcome::Withdrawn);
        assert_eq!(b.festival_medals(), earned);
        assert_eq!(places(&b)[&out], Place::Withdrawn);
        assert_eq!(places(&b)[&opponent], Place::Exact(1));
        assert_eq!(b.slot(s(0, 0)).unwrap().entrant, Some(opponent));
    }

    #[test]
    fn a_withdrawn_part_member_loses_the_festival_medal_and_the_opponent_advances() {
        let entrants: Vec<DrawEntrant> = (1..=8)
            .map(|i| DrawEntrant {
                id: e(i),
                key: None,
                seed: None,
            })
            .collect();
        let mut b = draw_festival(&entrants, 7).unwrap().0;
        let key = b.pending_bouts()[0];
        assert_eq!(b.bout_part(key), Some(1));
        let (Ok((Some(out), Some(opponent))), BoutKey::Main { round, pair: p }) =
            (b.bout_entrants(key), key)
        else {
            panic!("a pending pair holds both entrants");
        };

        assert_eq!(
            b.withdraw_entrant(out, WinMethod::OpponentWithdrew),
            Ok(vec![key])
        );
        assert_eq!(b.slot(s(round - 1, p)).unwrap().entrant, Some(opponent));
        play_out(&mut b);

        let medals = b.festival_medals();
        assert_eq!(medals.len(), 7);
        assert!(medals.iter().all(|medal| medal.entrant != out));
        assert!(medals.iter().any(|medal| medal.entrant == opponent));
        assert_eq!(places(&b)[&out], Place::Withdrawn);
    }
}
