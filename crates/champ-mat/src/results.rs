//! A confirmed result written into the bracket, step by step, with the outbox payload of each step.
//! Nothing is saved here, so a refusal changes nothing.

use champ_bout::{
    decide, BoutSetup, BoutState, Journal, Mode, Outcome, RoundKind, TulMeeting, UnixMillis, WinBy,
    TEAM_EXTRA_BOUT_ROUND,
};
use champ_core::{
    Attempt, AttemptOutcome, AttemptScores, BoutKey, Bracket, BracketError, Division,
    DivisionEntryId, EntryId, ReroundBasis, StrikeResult, TeamBout, TeamExtraBout, TeamMatch,
    TeamMatchStatus, TulMeetingStatus, TulName, TulPass, TulSelection, TulsPerMeeting, WinMethod,
};
use champ_store::StoreError;
use serde::Serialize;

use crate::bridge;
use crate::session::MatError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChosenTul {
    pub(crate) pass_no: u8,
    pub(crate) tul: TulName,
    pub(crate) selection: TulSelection,
}

/// What an outbox row carries: the record the bracket took, or the rows a cancellation takes back.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Payload<'a> {
    Attempt {
        attempt: &'a Attempt,
    },
    TulPass {
        seq: u8,
        pass: &'a TulPass,
    },
    // Older heads must reject this row rather than silently waiting for a second tul.
    ShortTulPass {
        seq: u8,
        pass: &'a TulPass,
    },
    TeamBout {
        bout: &'a TeamBout,
        setup: &'a TeamMatch,
    },
    TeamExtra {
        extra: &'a TeamExtraBout,
    },
    Decided {
        side: champ_core::Side,
        method: WinMethod,
    },
    Cancelled {
        cancels: &'a [String],
    },
    /// A scored event's strike, as `SetStrike` gave it.
    Strike {
        entrant: DivisionEntryId,
        round_no: u16,
        strike_no: u8,
        result: &'a StrikeResult,
    },
    /// A scored event's re-round, as `OpenReround` opened it.
    Reround {
        contested_place: u16,
        basis: &'a ReroundBasis,
        target_boards: Option<u8>,
    },
    ScoredClosed {
        closed: bool,
    },
}

/// The kinds of the rows a scored event writes: no bout's result.
pub(crate) const SCORED_KINDS: [&str; 3] = ["strike", "reround", "scored_closed"];

/// A scored event has no bouts: its rows stand on round 0, which no bracket has.
pub(crate) const SCORED_BOUT: BoutKey = BoutKey::Main { round: 0, pair: 0 };

impl Payload<'_> {
    pub(crate) fn json(&self) -> Result<String, MatError> {
        Ok(serde_json::to_string(self).map_err(StoreError::from)?)
    }
}

/// A step's attempt number for the outbox, and its payload.
pub(crate) type Step = (u8, String);

/// What the bout on the board left for its result.
pub(crate) struct Played<'a> {
    pub(crate) setup: &'a BoutSetup,
    pub(crate) journal: &'a Journal,
    pub(crate) tuls: &'a [ChosenTul],
    pub(crate) fighters: Option<(EntryId, EntryId)>,
}

/// Writes the bout's result into `b`. The outbox numbers go on from `base`.
pub(crate) fn results(
    b: &mut Bracket,
    d: &Division,
    key: BoutKey,
    played: &Played,
    outcome: Outcome,
    base: u8,
) -> Result<Vec<Step>, MatError> {
    match played.setup.mode {
        Mode::Sparring => sparring_results(b, key, played.journal, outcome, base),
        Mode::TeamSparring => team_results(b, key, played, outcome, base),
        Mode::Tul | Mode::TeamTul | Mode::TraditionalSparring => {
            tul_results(b, d, key, played.journal, played.tuls, outcome, base)
        }
    }
}

/// Where the bout went on from a period: the first change from a regular round to the extra
/// round, then the first from the extra round to the first technical. Returns of the kind after
/// those, which the box's frames show while the first technical waits, are no new period.
fn period_ends(states: &[BoutState]) -> Vec<usize> {
    let first = |from: RoundKind, to: RoundKind, after: usize| {
        states
            .windows(2)
            .enumerate()
            .skip(after)
            .find(|(_, w)| w[0].round_kind == from && w[1].round_kind == to)
            .map(|(i, _)| i + 1)
    };
    let mut ends = Vec::new();
    if let Some(extra) = first(RoundKind::Regular, RoundKind::Extra, 0) {
        ends.push(extra);
        if let Some(first_technical) = first(RoundKind::Extra, RoundKind::FirstTechnical, extra) {
            ends.push(first_technical);
        }
    }
    ends
}

/// The period a ground is won in: the regular rounds, the extra round, the first technical.
/// `None` for a ground that is not won on the cards of a period.
fn period_of(by: WinBy) -> Option<usize> {
    match by {
        WinBy::Votes => Some(0),
        WinBy::ExtraRound => Some(1),
        WinBy::FirstTechnical => Some(2),
        _ => None,
    }
}

/// The ground the rules layer gives for winning period `index`.
const PERIOD_GROUNDS: [WinBy; 2] = [WinBy::Votes, WinBy::ExtraRound];

/// A ground won in a period writes each earlier period as a tie attempt, when the rules layer
/// reads it as a tie too, and the winner's attempt for the period of the ground: cut at the end of
/// that period when the bout went on from it, else the whole journal. An earlier period the device
/// took for a tie but the rules layer decides (a warning on 0:0) ends the bout there, with the
/// operator's side and that period's own ground: the operator has seen `ResultDiffersFromDevice`,
/// and the confirmation screen says the ground was changed. Any other ground writes the winner's
/// attempt alone.
fn sparring_results(
    b: &mut Bracket,
    key: BoutKey,
    j: &Journal,
    outcome: Outcome,
    base: u8,
) -> Result<Vec<Step>, MatError> {
    let mut steps = Vec::new();
    let mut seq = base;
    let Some(won_in) = period_of(outcome.by) else {
        push_attempt(b, key, j, Some(outcome), &mut seq, &mut steps)?;
        return Ok(steps);
    };
    let cuts = period_cuts(j);
    let decided = first_decided(&cuts, won_in);
    for period in cuts.iter().take(decided.unwrap_or(won_in)) {
        push_attempt(b, key, period, None, &mut seq, &mut steps)?;
    }
    if let Some(index) = decided {
        let decided = Outcome {
            winner: outcome.winner,
            by: PERIOD_GROUNDS[index],
        };
        push_attempt(b, key, &cuts[index], Some(decided), &mut seq, &mut steps)?;
        return Ok(steps);
    }
    let last = cuts.get(won_in).unwrap_or(j);
    push_attempt(b, key, last, Some(outcome), &mut seq, &mut steps)?;
    Ok(steps)
}

/// The journal cut at the end of each period the bout went on from.
fn period_cuts(j: &Journal) -> Vec<Journal> {
    let states = j.snapshots();
    period_ends(&states)
        .into_iter()
        .map(|end| journal_until(j, &states[..end]))
        .collect()
}

/// The first period before `won_in` that the rules layer does not read as a tie.
fn first_decided(cuts: &[Journal], won_in: usize) -> Option<usize> {
    cuts.iter()
        .take(won_in)
        .position(|period| !period.derived().is_some_and(|d| decide(d.votes).is_none()))
}

/// The ground a sparring result confirmed as `by` is stored with, when it is not `by`: an earlier
/// period that the rules layer decides ends the bout there, with that period's own ground. The
/// confirmation screen says so.
pub(crate) fn ground_changed(j: &Journal, by: WinBy) -> Option<WinBy> {
    let won_in = period_of(by)?;
    first_decided(&period_cuts(j), won_in).map(|index| PERIOD_GROUNDS[index])
}

/// The next attempt, from `journal`: the winner's, or a tie for `None`.
fn push_attempt(
    b: &mut Bracket,
    key: BoutKey,
    journal: &Journal,
    winner: Option<Outcome>,
    seq: &mut u8,
    steps: &mut Vec<Step>,
) -> Result<(), MatError> {
    *seq = seq.saturating_add(1);
    let attempt = bridge::sparring_attempt(*seq, journal, winner, None);
    b.record_attempt(key, attempt.clone())?;
    steps.push((*seq, Payload::Attempt { attempt: &attempt }.json()?));
    Ok(())
}

/// The journal's setup with only these boards: the bout as it stood at the end of a period.
fn journal_until(j: &Journal, states: &[BoutState]) -> Journal {
    let mut out = Journal::new();
    if let Some(setup) = j.setup() {
        out.record_setup(UnixMillis(0), setup.clone());
    }
    for (at, state) in (1..).zip(states) {
        out.record_snapshot(UnixMillis(at), state.clone());
    }
    out
}

/// The performances of a tul meeting that go into the bracket, as (attempt, performance) of
/// `derived_tul`, concluded attempts only. Every performance of the first attempt is a regular pass.
/// Each later performance is a separate tie-break pass, ending at the first decisive one.
pub fn performances_to_record(meeting: &TulMeeting) -> Vec<(usize, usize)> {
    meeting
        .attempts
        .iter()
        .enumerate()
        .flat_map(|(a, attempt)| {
            let count = attempt.scored_performances(a > 0).len();
            (0..count).map(move |p| (a, p))
        })
        .collect()
}

fn tul_results(
    b: &mut Bracket,
    d: &Division,
    key: BoutKey,
    j: &Journal,
    tuls: &[ChosenTul],
    outcome: Outcome,
    base: u8,
) -> Result<Vec<Step>, MatError> {
    let traditional = d.discipline == champ_core::Discipline::Traditional;
    let mut steps = Vec::new();
    let mut seq = base;
    let mut status = None;
    let meeting = j.derived_tul();
    let mut order = meeting
        .as_ref()
        .map(performances_to_record)
        .unwrap_or_default();
    if let Some((last, _)) = meeting
        .as_ref()
        .filter(|_| !traditional)
        .and_then(TulMeeting::decisive_attempt)
    {
        order.retain(|(attempt, _)| *attempt <= last);
    }
    // Ruling: an attempt that concluded with fewer performances than the meeting requires (stopped
    // early) is recorded as a one-tul meeting, so that the winner the screen offers can be confirmed.
    let required = match b.tuls_for(key, d.tuls_at(b, key))? {
        TulsPerMeeting::One => 1,
        TulsPerMeeting::Two => 2,
    };
    let short = meeting
        .as_ref()
        .and_then(|m| m.attempts.first())
        .is_some_and(|a| a.concluded && a.performances.len() < required);
    for (pass_no, (attempt, performance)) in (1u8..).zip(order) {
        let chosen = tuls.iter().find(|t| t.pass_no == pass_no);
        let tul = chosen.filter(|_| !traditional).map(|t| t.tul.clone());
        let selection = chosen.map_or(TulSelection::Manual, |t| t.selection);
        let pass = bridge::tul_pass(j, attempt, performance, tul.clone(), tul, selection);
        seq = seq.saturating_add(1);
        let payload = if short {
            status = Some(b.record_short_tul_pass(key, seq, pass.clone(), TulsPerMeeting::One)?);
            Payload::ShortTulPass { seq, pass: &pass }
        } else {
            status = Some(b.record_tul_pass(key, seq, pass.clone(), d.tuls_at(b, key))?);
            Payload::TulPass { seq, pass: &pass }
        };
        steps.push((seq, payload.json()?));
    }
    let winner = bridge::core_side(outcome.winner);
    let method = bridge::win_method(outcome.by);
    match status {
        Some(TulMeetingStatus::Decided { side, .. }) if side == winner => Ok(steps),
        Some(TulMeetingStatus::Decided { .. }) => {
            Err(BracketError::OutcomeContradictsVotes(key).into())
        }
        _ if method.needs_votes() => Err(BracketError::OutcomeContradictsVotes(key).into()),
        _ => {
            // Numbered as the outbox row, not as core's `decide` would (after the bracket's last
            // attempt): an undo takes back the attempts above the mat's base.
            let seq = seq.saturating_add(1);
            let attempt = Attempt {
                seq,
                scores: AttemptScores::None,
                outcome: AttemptOutcome::Winner {
                    side: winner,
                    method,
                },
                duration_seconds: None,
            };
            b.record_attempt(key, attempt)?;
            let payload = Payload::Decided {
                side: winner,
                method,
            };
            steps.push((seq, payload.json()?));
            Ok(steps)
        }
    }
}

/// The outbox number of a team match decided outside its fights (a team that did not come, say):
/// after the extra bout's and the first technique's.
const TEAM_DECIDED_SEQ: u8 = bridge::TEAM_FIRST_TECHNIQUE_SEQ + 1;

/// Every closed fight up to the match's number of regular fights, then the extra bout and the
/// first technique after it, through `record_team_bout` and `record_team_extra`. The outbox
/// numbers are the fight numbers on the board above `base`.
fn team_results(
    b: &mut Bracket,
    key: BoutKey,
    played: &Played,
    outcome: Outcome,
    base: u8,
) -> Result<Vec<Step>, MatError> {
    let j = played.journal;
    if b.bout(key)?.team.is_none() {
        let team = &played.setup.team;
        b.start_team_match(
            key,
            None,
            None,
            team.red_missing,
            team.blue_missing,
            u16::from(team.missing_member_penalty),
        )?;
    }
    // The receiving bracket may not yet have a team match. Carry its starting
    // conditions on each regular row, without replaying any other fight.
    let team = b
        .bout(key)?
        .team
        .as_ref()
        .ok_or(MatError::TeamSetupUnavailable)?;
    let setup = TeamMatch {
        coin_winner: team.coin_winner,
        first_out: team.first_out,
        red_absent: team.red_absent,
        blue_absent: team.blue_absent,
        absent_penalty: team.absent_penalty,
        bouts: Vec::new(),
        extra: Vec::new(),
    };
    let regular = team.regular_bouts();
    let numbers = j
        .derived_team_match()
        .map(|m| m.fight_numbers)
        .unwrap_or_default();
    let mut fought: Vec<u8> = numbers
        .iter()
        .copied()
        .filter(|&n| (1..=regular).contains(&n))
        .collect();
    fought.sort_unstable();
    fought.dedup();
    let mut steps = Vec::new();
    for n in fought {
        let (red, blue) = j
            .team_bout_fighters(n)
            .map(|(r, b)| (Some(EntryId(r)), Some(EntryId(b))))
            .unwrap_or_default();
        let bout = bridge::team_bout(n, red, blue, j)?;
        b.record_team_bout(key, bout.clone())?;
        steps.push((
            base.saturating_add(n),
            Payload::TeamBout {
                bout: &bout,
                setup: &setup,
            }
            .json()?,
        ));
    }
    if numbers.contains(&TEAM_EXTRA_BOUT_ROUND) {
        let (red, blue) = played.fighters.ok_or(MatError::ExtraFightersMissing)?;
        for extra in bridge::team_extra_bouts(red, blue, j)? {
            b.record_team_extra(key, extra.clone())?;
            steps.push((
                base.saturating_add(extra.seq),
                Payload::TeamExtra { extra: &extra }.json()?,
            ));
        }
    }
    let winner = bridge::core_side(outcome.winner);
    let method = bridge::win_method(outcome.by);
    match b.team_match_status(key)? {
        TeamMatchStatus::Decided { side, .. } if side == winner => Ok(steps),
        TeamMatchStatus::Decided { .. } => Err(BracketError::OutcomeContradictsVotes(key).into()),
        _ if method.needs_votes() || method == WinMethod::TeamVotes => {
            Err(BracketError::OutcomeContradictsVotes(key).into())
        }
        _ => {
            b.decide(key, winner, method)?;
            let payload = Payload::Decided {
                side: winner,
                method,
            };
            steps.push((base.saturating_add(TEAM_DECIDED_SEQ), payload.json()?));
            Ok(steps)
        }
    }
}
