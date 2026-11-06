//! Team sparring match: the score is the sum of judges' votes across fights, not fights won and
//! not points (09-judging-rules 5.2). The firmware has no extra round in this mode (07 §8).

use serde::{Deserialize, Serialize};

use crate::decision::{self, decide, votes, VOTING_JUDGES};
use crate::engine::{Awaiting, Engine, Outcome, Phase, WinBy};
use crate::guesses::{
    ROUND_END_CUE, TEAM_BREAK_TAKES_SCORE, TEAM_EXTRA_BOUT_VOTES_ADDED, TEAM_FIGHT_END_CUE,
    TEAM_LOST_FIGHT_KEEPS_CARDS,
};
use crate::input::Output;
use crate::penalties::{effective, votes_on_disqualification};
use crate::rule_timers::RuleClock;
use crate::setup::{BoutSetup, TeamSetup, TEAM_EXTRA_BOUT_SECONDS};
use crate::timer;
use crate::types::{
    BoutState, ClockTime, Mode, RoundKind, Side, SideState, TeamTally, Votes, JUDGE_COUNT,
};

/// T32 b. Always five, also for a team of 3 or 4, ответ заказчика: «выходит кто-то еще раз, штраф
/// прикладывается сверху»: another member fights again.
pub const TEAM_FIGHTS: u8 = 5;
/// The extra bout's number on the board (T32 b.ii, SP6 b).
pub const TEAM_EXTRA_BOUT_ROUND: u8 = 6;

/// One finished fight. `by` is how the fight itself was decided, `None` when it was tied; the match
/// outcome is apart from it. `red` and `blue` are the board as the fight ended, whose fifth cell shows
/// the tally before this fight's votes. A first technical action that decided the match is listed
/// under the extra bout's number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FightResult {
    pub fight: u8,
    pub winner: Option<Side>,
    pub by: Option<WinBy>,
    pub votes: Votes,
    pub red: SideState,
    pub blue: SideState,
}

impl FightResult {
    /// `effective` Red minus Blue per voting judge: the program's result after a fight, ответ
    /// заказчика: «итоговое после боя думаю будем показывать, по разнице очков (судей)».
    pub fn judge_differences(&self) -> [i16; 4] {
        VOTING_JUDGES.map(|judge| {
            let card = |side: &SideState| {
                effective(side.points[judge.index()], side.remarks, side.warnings)
            };
            card(&self.red) - card(&self.blue)
        })
    }
}

impl Engine {
    pub fn fights(&self) -> &[FightResult] {
        &self.fights
    }
}

/// The tally a match starts with: each member missing on one side gives the other side the penalty,
/// on top of the five fights (ответ заказчика, see `TEAM_FIGHTS`).
pub(crate) fn starting_tally(team: &TeamSetup) -> TeamTally {
    TeamTally {
        red: team
            .missing_member_penalty
            .saturating_mul(team.blue_missing),
        blue: team.missing_member_penalty.saturating_mul(team.red_missing),
        draws: 0,
    }
}

/// The fight in progress is the extra bout or the first action that follows it; a forced first
/// action is only for these (`TkButton::FirstTechnical` in a normal fight is ignored).
pub(crate) fn in_extra_bout(state: &BoutState) -> bool {
    state.round == TEAM_EXTRA_BOUT_ROUND || state.round_kind == RoundKind::FirstTechnical
}

/// The main timer reached 0.
pub(crate) fn end_of_fight(e: &mut Engine, out: &mut Vec<Output>) {
    out.extend(TEAM_FIGHT_END_CUE.map(Output::Sound));
    out.extend(ROUND_END_CUE.map(Output::Sound));
    let current = votes(&e.state);
    let by = decide(current).map(|_| WinBy::Votes);
    if e.state.round == TEAM_EXTRA_BOUT_ROUND {
        end_extra_bout(e, current, by);
    } else {
        close_fight(e, current, by);
    }
}

/// A third warning or a disqualification; neither was recorded in team sparring. Silent, the caller
/// sends the cue. In a normal fight the opponent takes the disqualification votes and the match goes
/// on; the extra bout and the first action decide the match.
pub(crate) fn fighter_lost(e: &mut Engine, loser: Side, by: WinBy) {
    if e.idle_round {
        // Lost before the first `Start`: the board's 5 is the number of fights, this is fight 1.
        e.state.round = 1;
        e.idle_round = false;
    }
    let winner = loser.other();
    let given = votes_on_disqualification(winner);
    if e.state.round_kind == RoundKind::FirstTechnical
        || e.phase == Phase::Awaiting(Awaiting::FirstTechnical)
    {
        e.state.votes = given;
        finish_match(e, winner);
    } else if e.state.round == TEAM_EXTRA_BOUT_ROUND {
        e.state.timer = ClockTime::ZERO;
        end_extra_bout(e, given, Some(by));
    } else {
        close_fight(e, given, Some(by));
    }
}

/// First `Start` after a level match: the coaches choose the fighters, the second press starts them.
pub(crate) fn prepare_extra_bout(e: &mut Engine) {
    decision::zero_board(e);
    e.state.round_kind = RoundKind::Regular;
    e.state.round = TEAM_EXTRA_BOUT_ROUND;
    e.round_seconds_current = TEAM_EXTRA_BOUT_SECONDS;
    e.state.timer = ClockTime::from_seconds(TEAM_EXTRA_BOUT_SECONDS);
    e.phase = Phase::Ready;
}

/// A restored fight whose fighter is over the penalty limit. A normal fight outside a break had not
/// been closed; an extra bout was counted before the snapshot, and is not again.
pub(crate) fn restored_loss(e: &mut Engine, loser: Side, by: WinBy) {
    if in_extra_bout(&e.state) {
        let winner = loser.other();
        e.state.votes = votes_on_disqualification(winner);
        finish_match(e, winner);
    } else {
        close_fight(e, votes_on_disqualification(loser.other()), Some(by));
    }
}

/// Ruling T9b: a snapshot at 0:00 outside a break. Nothing is added to the tally: it is in the
/// snapshot. Fight 6 at 0:00 with a clear board and no votes is the wait for the extra bout, which
/// has not been held; the bout itself always leaves its votes on the board.
pub(crate) fn conclude_restored_at_zero(e: &mut Engine) {
    if shows_extra_bout_wait(&e.state) {
        e.phase = Phase::Awaiting(Awaiting::ExtraRound);
    } else if e.state.round == TEAM_EXTRA_BOUT_ROUND {
        let current = votes(&e.state);
        e.state.votes = current;
        decide_extra_bout(e, current);
    } else if e.state.round >= TEAM_FIGHTS {
        decide_on_tally(e);
    }
}

/// Ruling T7e for fights: the ones after the snapshot did not happen. A first action shows no fight
/// number and comes after them all.
pub(crate) fn forget_later_fights(e: &mut Engine) {
    if e.idle_round {
        e.fights.clear();
        return;
    }
    let first_action = e.state.round_kind == RoundKind::FirstTechnical;
    // The first action's own entry stands only on the very board it was decided on.
    let (red, blue) = (e.state.red, e.state.blue);
    e.fights.retain(|f| {
        f.by != Some(WinBy::FirstTechnical) || (first_action && f.red == red && f.blue == blue)
    });
    if first_action {
        return;
    }
    let round = e.state.round;
    // A break's fight is closed; it shows the fight just held until `Start` makes the next number.
    let concluded = e.state.flags.in_break
        || (e.state.timer == ClockTime::ZERO && !shows_extra_bout_wait(&e.state));
    e.fights
        .retain(|f| f.fight < round || (concluded && f.fight == round));
}

/// Fight 6 with a clear board and no votes: read at 0:00, the extra bout has not been held.
fn shows_extra_bout_wait(state: &BoutState) -> bool {
    state.round == TEAM_EXTRA_BOUT_ROUND && fighters_clear(state)
}

/// No votes, cards or penalties. The fifth cells show the tally and say nothing of the fighters.
pub(crate) fn fighters_clear(state: &BoutState) -> bool {
    let blank = BoutState::blank(state.mode);
    let clear = |side: &SideState| {
        side.points[..JUDGE_COUNT - 1] == blank.red.points[..JUDGE_COUNT - 1]
            && side.remarks == 0
            && side.warnings == 0
    };
    state.votes == blank.votes && clear(&state.red) && clear(&state.blue)
}

/// The start of a match whatever the timer and the number show: no cards, penalties or votes, the
/// setup's starting tally, stopped, not in a break. A clear gives the fresh board each time, ответ
/// заказчика: «после очистки каждый раз новое». The device shows 1:00 round 5 only on selecting the
/// mode (`06-team` 8.431, 92.199, 255.959); after `Stop` its clear reads 2:00 round 2, votes 0-0-0
/// (63.439, 80.874), after the match 1:00 round 2 (252.040). Why the box shows them, and whether it
/// depends on the preset, is not known. The votes tell it from a fight in progress: the device leaves
/// 0-0-0 only on a clear, and the engine's fights show them live.
pub(crate) fn is_idle_frame(state: &BoutState, setup: &BoutSetup) -> bool {
    state.mode == Mode::TeamSparring
        && state.round_kind == RoundKind::Regular
        && !state.flags.in_break
        && !state.flags.main_timer_running
        && state.team == Some(starting_tally(&setup.team))
        && fighters_clear(state)
}

/// A team break holds the closed fight: it is in the tally, and `Start` clears it.
pub(crate) fn holds_closed_fight(state: &BoutState) -> bool {
    state.mode == Mode::TeamSparring && state.flags.in_break
}

/// Nothing scores on the cards of a closed fight.
pub(crate) fn refuses_score(state: &BoutState) -> bool {
    holds_closed_fight(state) && !TEAM_BREAK_TAKES_SCORE
}

/// The next two fighters: clear cards, counters and votes. The tally stays in the fifth cells.
pub(crate) fn clear_fighters(e: &mut Engine) {
    let blank = BoutState::blank(e.state.mode);
    e.state.red = blank.red;
    e.state.blue = blank.blue;
    e.state.votes = blank.votes;
    e.state.show_team_tally();
}

/// A first technical action decided the match: it joins the list and, unlike the fights, no tally.
pub(crate) fn record_first_action(e: &mut Engine, given: Votes) {
    if e.state.mode != Mode::TeamSparring {
        return;
    }
    e.fights.push(FightResult {
        fight: TEAM_EXTRA_BOUT_ROUND,
        winner: decide(given),
        by: Some(WinBy::FirstTechnical),
        votes: given,
        red: e.state.red,
        blue: e.state.blue,
    });
}

fn push_result(e: &mut Engine, given: Votes, by: Option<WinBy>) {
    let result = FightResult {
        fight: e.state.round,
        winner: decide(given),
        by,
        votes: given,
        red: e.state.red,
        blue: e.state.blue,
    };
    e.fights.push(result);
}

/// Ruling T9a: additions saturate, the penalty being a free setting.
fn add_to_tally(e: &mut Engine, given: Votes) {
    if let Some(tally) = e.state.team.as_mut() {
        add_votes(tally, given);
    }
    e.state.show_team_tally();
}

pub(crate) fn add_votes(tally: &mut TeamTally, given: Votes) {
    tally.red = tally.red.saturating_add(given.red);
    tally.blue = tally.blue.saturating_add(given.blue);
    tally.draws = tally.draws.saturating_add(given.draw);
}

/// A normal fight is over: its votes join the tally at once (the device about 0.8 s later). Its cards
/// and votes stay on the board through the break, in the same number, until `Start` or the end of the
/// break clears them for the next two fighters (`06-team` 155.9 to 159.5). The last fight leaves a
/// clear board for the decision; that board was not recorded, as `06-team` held two fights and then
/// `Stop` (`TEAM_LAST_FIGHT_CLEARS_BOARD`).
fn close_fight(e: &mut Engine, given: Votes, by: Option<WinBy>) {
    if e.state.flags.in_break {
        // A loss during a break is the coming fight's: the board still shows the one just held.
        clear_fighters(e);
        e.state.round = e.state.round.saturating_add(1);
    }
    push_result(e, given, by);
    add_to_tally(e, given);
    e.state.votes = given;
    e.clear_extra_timer();
    // Ответ заказчика: «на бой у каждого спортсмена (у каждого есть 3мин на врача)». Each team fight
    // is a bout, and the next two athletes have theirs.
    e.rule_clock = RuleClock::new();
    if e.state.round < TEAM_FIGHTS {
        let lost = by.is_some_and(|by| by != WinBy::Votes);
        if lost && !TEAM_LOST_FIGHT_KEEPS_CARDS {
            clear_fighters(e);
        }
        timer::to_break(e);
    } else {
        clear_fighters(e);
        decide_on_tally(e);
    }
}

fn decide_on_tally(e: &mut Engine) {
    e.state.timer = ClockTime::ZERO;
    e.state.flags.main_timer_running = false;
    e.state.flags.in_break = false;
    e.clear_extra_timer();
    let (red, blue) = e.state.team.map_or((0, 0), |t| (t.red, t.blue));
    match red.cmp(&blue) {
        std::cmp::Ordering::Greater => finish_match(e, Side::Red),
        std::cmp::Ordering::Less => finish_match(e, Side::Blue),
        std::cmp::Ordering::Equal => {
            e.state.round = TEAM_EXTRA_BOUT_ROUND;
            e.phase = Phase::Awaiting(Awaiting::ExtraRound);
        }
    }
}

/// The board stays, as after any deciding round, until the next `Start` or a new bout.
fn end_extra_bout(e: &mut Engine, given: Votes, by: Option<WinBy>) {
    push_result(e, given, by);
    if TEAM_EXTRA_BOUT_VOTES_ADDED {
        add_to_tally(e, given);
    }
    e.state.votes = given;
    decide_extra_bout(e, given);
}

fn decide_extra_bout(e: &mut Engine, given: Votes) {
    match decide(given) {
        Some(winner) => finish_match(e, winner),
        None => {
            e.state.flags.main_timer_running = false;
            e.phase = Phase::Awaiting(Awaiting::FirstTechnical);
        }
    }
}

fn finish_match(e: &mut Engine, winner: Side) {
    e.state.flags.main_timer_running = false;
    e.state.flags.in_break = false;
    e.clear_extra_timer();
    e.phase = Phase::Finished;
    e.outcome = Some(Outcome {
        winner,
        by: WinBy::MatchScore,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::*;
    use crate::guesses::ROUND_END_CUE;
    use crate::input::*;
    use crate::penalties::VOTES_ON_DISQUALIFICATION;
    use crate::rule_timers::RuleTimerKind;
    use crate::setup::*;
    use crate::test_support::{pt, reason, rk, tk, wn};
    use crate::types::*;

    fn time(minutes: u8, seconds: u8) -> ClockTime {
        ClockTime { minutes, seconds }
    }

    fn v(red: u8, draw: u8, blue: u8) -> Votes {
        Votes { red, draw, blue }
    }

    fn tally(red: u8, blue: u8, draws: u8) -> Option<TeamTally> {
        Some(TeamTally { red, blue, draws })
    }

    fn outcome(winner: Side, by: WinBy) -> Option<Outcome> {
        Some(Outcome { winner, by })
    }

    fn team_setup() -> BoutSetup {
        BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring)
    }

    /// 1:00 x 5.
    fn team_eng() -> Engine {
        Engine::new(team_setup()).unwrap()
    }

    fn missing(red: u8, blue: u8) -> Engine {
        let mut s = team_setup();
        s.team.red_missing = red;
        s.team.blue_missing = blue;
        Engine::new(s).unwrap()
    }

    /// Runs the clock on the board out, whichever clock it is.
    fn run_out(e: &mut Engine) -> Vec<Output> {
        let left = u64::from(e.state().timer.total_seconds()) * TICKS_PER_SECOND;
        e.advance(Ticks(e.now().0 + left))
    }

    /// One whole fight: out of a break if in one, `Start`, a point per listed judge, the clock out.
    fn play(e: &mut Engine, red_judges: &[u8], blue_judges: &[u8]) -> Vec<Output> {
        if e.phase() == Phase::Break {
            run_out(e);
        }
        tk(e, TkButton::Start);
        for judge in red_judges {
            pt(e, *judge, Side::Red, 1);
        }
        for judge in blue_judges {
            pt(e, *judge, Side::Blue, 1);
        }
        run_out(e)
    }

    /// Five pointless fights: the match waits for the extra bout.
    fn level_match() -> Engine {
        let mut e = team_eng();
        for _ in 0..5 {
            play(&mut e, &[], &[]);
        }
        e
    }

    /// The extra bout running.
    fn in_extra_bout() -> Engine {
        let mut e = level_match();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Start);
        e
    }

    /// The extra bout tied 1-3-0, the first action waiting.
    fn awaiting_first_action() -> Engine {
        let mut e = in_extra_bout();
        pt(&mut e, 1, Side::Red, 1);
        run_out(&mut e);
        e
    }

    fn warn(e: &mut Engine, side: Side) -> Vec<Output> {
        wn(e, side)
    }

    fn dq(e: &mut Engine, side: Side) -> Vec<Output> {
        e.apply(Input::Operator(OperatorInput::DisqualifyFighter { side }))
    }

    fn count_sound(out: &[Output], cue: SoundCue) -> usize {
        out.iter().filter(|o| **o == Output::Sound(cue)).count()
    }

    fn count_stops(out: &[Output]) -> usize {
        count_sound(out, SoundCue::Stop)
    }

    // ---- the score ----

    #[test]
    fn fight_votes_go_to_tally_and_start_resets_the_sides() {
        let mut e = team_eng();
        play(&mut e, &[1], &[]);
        assert_eq!(e.state().team, tally(1, 0, 3));
        assert_eq!(e.state().red.points, [1, 0, 0, 0, 1]);
        assert_eq!(e.state().round, 1);
        assert_eq!(e.phase(), Phase::Break);
        assert_eq!(e.state().votes, v(1, 3, 0));
        assert_eq!(e.fights()[0].votes, v(1, 3, 0));
        assert_eq!(e.fights()[0].winner, None);
        assert_eq!(e.fights()[0].by, None);
        assert_eq!(e.fights()[0].fight, 1);
        assert_eq!(e.fights()[0].red.points, [1, 0, 0, 0, 0]);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().red.points, [0, 0, 0, 0, 1]);
        assert_eq!(e.state().round, 2);
        assert_eq!(e.state().votes, v(0, 4, 0));
    }

    #[test]
    fn match_score_is_the_sum_of_votes_worked_example() {
        // PR p. 74-75: 1-1-2, 3-1-0, 1-2-1, 1-0-3, 1-3-0 gives 7 : 6.
        let mut e = team_eng();
        play(&mut e, &[1], &[3, 4]);
        play(&mut e, &[1, 2, 3], &[]);
        play(&mut e, &[1], &[4]);
        play(&mut e, &[1], &[2, 3, 4]);
        play(&mut e, &[1], &[]);
        assert_eq!(e.state().team, tally(7, 6, 7));
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::MatchScore));
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert!(!e.state().flags.main_timer_running);
        assert!(!e.state().flags.in_break);
        let winners: Vec<_> = e.fights().iter().map(|f| f.winner).collect();
        assert_eq!(
            winners,
            [
                Some(Side::Blue),
                Some(Side::Red),
                None,
                Some(Side::Blue),
                None
            ]
        );
        assert_eq!(e.fights()[0].by, Some(WinBy::Votes));
        assert_eq!(e.fights()[4].by, None);
    }

    #[test]
    fn a_winner_of_more_fights_can_lose_the_match() {
        // Red wins three fights 2-2-0, Blue two fights 0-0-4: votes decide, not fights won.
        let mut e = team_eng();
        for _ in 0..3 {
            play(&mut e, &[1, 2], &[]);
        }
        for _ in 0..2 {
            play(&mut e, &[], &[1, 2, 3, 4]);
        }
        assert_eq!(e.state().team, tally(6, 8, 6));
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::MatchScore));
    }

    #[test]
    fn tied_fight_has_no_extra_round() {
        let mut e = team_eng();
        play(&mut e, &[], &[]);
        assert_eq!(e.state().team, tally(0, 0, 4));
        assert_eq!(e.state().round, 1);
        assert_eq!(e.state().round_kind, RoundKind::Regular);
        assert_eq!(e.phase(), Phase::Break);
    }

    #[test]
    fn a_fight_ends_with_one_cue_and_the_break_leads_to_the_next() {
        let mut e = team_eng();
        let out = play(&mut e, &[], &[]);
        assert_eq!(count_sound(&out, ROUND_END_CUE.unwrap()), 1);
        assert_eq!(count_stops(&out), 0);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert_eq!(e.break_remaining(), BREAK_SECONDS_FULL);
        assert!(e.state().flags.in_break);
        assert!(e.state().flags.main_timer_running);
        e.advance(Ticks(
            e.now().0 + u64::from(BREAK_SECONDS_FULL) * TICKS_PER_SECOND,
        ));
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().timer, time(1, 0));
        assert_eq!(e.state().round, 2);
    }

    #[test]
    fn remarks_and_warnings_do_not_pass_to_the_next_fighter() {
        let mut e = team_eng();
        tk(&mut e, TkButton::Start);
        warn(&mut e, Side::Red);
        rk(&mut e, Side::Blue);
        run_out(&mut e);
        assert_eq!(e.state().red.warnings, 1); // on the board through the break
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().red.warnings, 0);
        assert_eq!(e.state().blue.remarks, 0);
        assert_eq!(e.fights()[0].votes, v(0, 0, 4));
        assert_eq!(e.fights()[0].red.warnings, 1);
        assert_eq!(e.fights()[0].blue.remarks, 1);
    }

    #[test]
    fn tally_additions_saturate() {
        // Ruling T9a: the penalty is a free setting.
        let mut s = team_setup();
        s.team.red_missing = 2;
        s.team.missing_member_penalty = 200;
        let mut e = Engine::new(s).unwrap();
        assert_eq!(e.state().team, tally(0, u8::MAX, 0));
        tk(&mut e, TkButton::Start);
        dq(&mut e, Side::Red);
        assert_eq!(e.state().team, tally(0, u8::MAX, 0));
    }

    // ---- warnings and disqualification ----

    #[test]
    fn third_warning_gives_four_votes_and_the_match_goes_on() {
        let mut e = team_eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Blue, 3);
        warn(&mut e, Side::Blue);
        warn(&mut e, Side::Blue);
        let out = warn(&mut e, Side::Blue);
        assert_eq!(count_stops(&out), 1);
        assert_eq!(e.state().team, tally(4, 0, 0));
        assert_eq!(e.phase(), Phase::Break);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().round, 1);
        assert_eq!(e.state().blue.warnings, 3);
        assert_eq!(e.state().blue.points, [3, 0, 0, 0, 0]);
        assert_eq!(e.state().votes, v(4, 0, 0));
        assert_eq!(e.break_remaining(), BREAK_SECONDS_FULL);
        let fight = &e.fights()[0];
        assert_eq!(fight.by, Some(WinBy::Warnings));
        assert_eq!(fight.winner, Some(Side::Red));
        assert_eq!(fight.votes, v(4, 0, 0));
        assert_eq!(fight.blue.warnings, 3);
    }

    #[test]
    fn disqualification_gives_the_opponent_four_votes() {
        let mut e = team_eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Blue, 3);
        let out = dq(&mut e, Side::Blue);
        assert_eq!(count_stops(&out), 1);
        assert_eq!(e.state().team, tally(4, 0, 0));
        assert_eq!(e.fights()[0].by, Some(WinBy::Disqualification));
        assert_eq!(e.fights()[0].winner, Some(Side::Red));
        assert_eq!(e.phase(), Phase::Break);
        assert_eq!(e.outcome(), None);
    }

    #[test]
    fn disqualification_during_the_doctor_timer_ends_the_fight_and_the_timer() {
        // SP6 d: an injured fighter who cannot continue.
        let mut e = team_eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Doctor);
        dq(&mut e, Side::Red);
        assert_eq!(e.state().team, tally(0, 4, 0));
        assert_eq!(e.phase(), Phase::Break);
        assert_eq!(e.extra_timer(), None);
        assert!(!e.state().flags.extra_timer_running);
        assert!(e.state().flags.main_timer_running);
    }

    #[test]
    fn disqualification_in_the_last_fight_decides_the_match() {
        let mut e = team_eng();
        for _ in 0..4 {
            play(&mut e, &[], &[]);
        }
        run_out(&mut e);
        tk(&mut e, TkButton::Start);
        dq(&mut e, Side::Blue);
        assert_eq!(e.state().team, tally(4, 0, 16));
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::MatchScore));
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert_eq!(reason(&dq(&mut e, Side::Blue)), IgnoreReason::Finished);
    }

    #[test]
    fn each_fighter_has_his_own_medical_allowance() {
        let mut e = team_eng();
        let medical = Input::Operator(OperatorInput::RuleTimer {
            kind: RuleTimerKind::Medical,
            side: Side::Red,
        });
        tk(&mut e, TkButton::Start);
        e.apply(medical.clone());
        e.advance(Ticks(e.now().0 + 1_000));
        dq(&mut e, Side::Red);
        run_out(&mut e);
        e.apply(medical);
        assert_eq!(
            e.extra_timer(),
            Some((
                ExtraTimerKind::Rule(RuleTimerKind::Medical, Side::Red),
                RULE_MEDICAL_SECONDS
            ))
        );
    }

    /// Ответ заказчика: «на бой у каждого спортсмена (у каждого есть 3мин на врача)».
    #[test]
    fn the_medical_allowance_is_per_athlete_and_a_new_fight_restores_both() {
        let medical = |side| {
            Input::Operator(OperatorInput::RuleTimer {
                kind: RuleTimerKind::Medical,
                side,
            })
        };
        let mut e = team_eng();
        tk(&mut e, TkButton::Start);
        e.apply(medical(Side::Red));
        e.advance(Ticks(e.now().0 + 10 * TICKS_PER_SECOND));
        tk(&mut e, TkButton::Start);
        e.apply(medical(Side::Blue));
        assert_eq!(
            e.extra_timer(),
            Some((
                ExtraTimerKind::Rule(RuleTimerKind::Medical, Side::Blue),
                RULE_MEDICAL_SECONDS
            ))
        );
        e.advance(Ticks(e.now().0 + 20 * TICKS_PER_SECOND));
        tk(&mut e, TkButton::Start);
        assert_eq!(
            e.rule_clock.medical_remaining(Side::Red),
            RULE_MEDICAL_SECONDS - 10
        );
        assert_eq!(
            e.rule_clock.medical_remaining(Side::Blue),
            RULE_MEDICAL_SECONDS - 20
        );

        run_out(&mut e);
        for side in Side::BOTH {
            assert_eq!(e.rule_clock.medical_remaining(side), RULE_MEDICAL_SECONDS);
        }
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().round, 2);
        for side in Side::BOTH {
            e.apply(medical(side));
            assert_eq!(
                e.extra_timer(),
                Some((
                    ExtraTimerKind::Rule(RuleTimerKind::Medical, side),
                    RULE_MEDICAL_SECONDS
                ))
            );
            tk(&mut e, TkButton::Start);
        }
    }

    // ---- the program's result after a fight ----

    #[test]
    fn judge_differences_are_the_effective_cards_red_minus_blue() {
        let mut e = team_eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 2);
        pt(&mut e, 2, Side::Red, 1);
        pt(&mut e, 3, Side::Blue, 1);
        warn(&mut e, Side::Red);
        warn(&mut e, Side::Red);
        for _ in 0..3 {
            rk(&mut e, Side::Blue);
        }
        run_out(&mut e);
        // Red 0 -1 -2 -2 after two warnings, Blue -1 -1 0 -1 after three remarks.
        assert_eq!(e.fights()[0].judge_differences(), [1, 0, -2, -1]);
    }

    #[test]
    fn judge_differences_leave_the_tally_in_the_fifth_cell_out() {
        let mut e = missing(0, 1);
        play(&mut e, &[1, 1, 2], &[3]);
        assert_eq!(e.state().team, tally(7, 1, 1));
        assert_eq!(e.fights()[0].judge_differences(), [2, 1, -1, 0]);
    }

    #[test]
    fn outside_team_sparring_disqualification_finishes_the_bout() {
        for mode in [
            Mode::Sparring,
            Mode::Tul,
            Mode::TeamTul,
            Mode::TraditionalSparring,
        ] {
            let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(mode);
            let mut e = Engine::new(setup).unwrap();
            tk(&mut e, TkButton::Start);
            let out = dq(&mut e, Side::Blue);
            assert_eq!(count_stops(&out), 1, "{mode:?}");
            assert_eq!(e.phase(), Phase::Finished);
            assert_eq!(e.outcome(), outcome(Side::Red, WinBy::Disqualification));
            assert_eq!(e.state().votes, v(VOTES_ON_DISQUALIFICATION, 0, 0));
            assert!(!e.state().flags.main_timer_running);
            assert_eq!(reason(&dq(&mut e, Side::Red)), IgnoreReason::Finished);
            assert_eq!(e.outcome(), outcome(Side::Red, WinBy::Disqualification));
            assert!(e.fights().is_empty());
        }
    }

    #[test]
    fn outside_team_sparring_disqualification_works_in_a_pause_and_a_break() {
        let mut paused = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        tk(&mut paused, TkButton::Start);
        tk(&mut paused, TkButton::Doctor);
        dq(&mut paused, Side::Red);
        assert_eq!(
            paused.outcome(),
            outcome(Side::Blue, WinBy::Disqualification)
        );
        assert_eq!(paused.extra_timer(), None);
        assert!(!paused.state().flags.extra_timer_running);

        let mut in_break = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        tk(&mut in_break, TkButton::Start);
        run_out(&mut in_break);
        assert_eq!(in_break.phase(), Phase::Break);
        dq(&mut in_break, Side::Red);
        assert_eq!(in_break.phase(), Phase::Finished);
        assert!(!in_break.state().flags.in_break);
    }

    // ---- F keys and the first technical button ----

    #[test]
    fn fifteen_point_keys_do_nothing() {
        let mut e = team_eng();
        play(&mut e, &[1, 2], &[]);
        let before = e.state().team;
        assert!(matches!(
            tk(&mut e, TkButton::F1)[0],
            Output::Ignored {
                reason: IgnoreReason::CancelledByRules,
                ..
            }
        ));
        assert!(matches!(
            tk(&mut e, TkButton::F4)[0],
            Output::Ignored {
                reason: IgnoreReason::CancelledByRules,
                ..
            }
        ));
        assert_eq!(e.state().team, before);
    }

    #[test]
    fn fifteen_point_keys_are_cancelled_in_every_phase_but_setup() {
        let mut running = team_eng();
        tk(&mut running, TkButton::Start);
        let finished = {
            let mut e = team_eng();
            play(&mut e, &[1, 2, 3, 4], &[]);
            for _ in 0..4 {
                play(&mut e, &[], &[]);
            }
            e
        };
        for mut e in [running, level_match(), finished] {
            for key in [TkButton::F1, TkButton::F4] {
                assert_eq!(reason(&tk(&mut e, key)), IgnoreReason::CancelledByRules);
            }
        }
    }

    #[test]
    fn f_keys_in_setup_keep_their_setup_meaning() {
        let mut e = team_eng();
        tk(&mut e, TkButton::F1);
        assert_eq!(e.setup().round_seconds, TEAM_ROUND_PRESETS[1].seconds);
        assert_eq!(
            reason(&tk(&mut e, TkButton::F4)),
            IgnoreReason::NotInThisMode
        );
        tk(&mut e, TkButton::Start);
        for key in [TkButton::F2, TkButton::F3] {
            assert_eq!(reason(&tk(&mut e, key)), IgnoreReason::NotInThisPhase);
        }
    }

    #[test]
    fn first_technical_button_is_not_for_a_normal_fight() {
        let mut e = team_eng();
        assert_eq!(
            reason(&tk(&mut e, TkButton::FirstTechnical)),
            IgnoreReason::NotInThisMode
        );
        tk(&mut e, TkButton::Start);
        assert_eq!(
            reason(&tk(&mut e, TkButton::FirstTechnical)),
            IgnoreReason::NotInThisMode
        );
        assert_eq!(e.phase(), Phase::Running);
    }

    #[test]
    fn first_technical_button_works_in_the_extra_bout() {
        for mut e in [level_match(), in_extra_bout()] {
            tk(&mut e, TkButton::FirstTechnical);
            assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
            tk(&mut e, TkButton::Start);
            assert_eq!(e.state().round_kind, RoundKind::FirstTechnical);
            pt(&mut e, 1, Side::Red, 1);
            pt(&mut e, 2, Side::Red, 1);
            assert_eq!(e.outcome(), outcome(Side::Red, WinBy::MatchScore));
        }
    }

    // ---- missing members ----

    #[test]
    fn missing_member_penalty_is_a_setting_default_five() {
        let mut s = team_setup();
        s.team.red_missing = 1;
        let e = Engine::new(s.clone()).unwrap();
        assert_eq!(e.state().team, tally(0, 5, 0));
        s.team.missing_member_penalty = 4;
        s.team.red_missing = 2;
        assert_eq!(Engine::new(s).unwrap().state().team, tally(0, 8, 0));
    }

    #[test]
    fn missing_members_of_both_sides_count_separately() {
        let mut s = team_setup();
        s.team.red_missing = 2;
        s.team.blue_missing = 1;
        s.team.missing_member_penalty = 4;
        assert_eq!(Engine::new(s).unwrap().state().team, tally(4, 8, 0));
    }

    #[test]
    fn a_new_bout_keeps_the_missing_member_penalty() {
        // Ruling T3c.
        let mut e = missing(1, 0);
        play(&mut e, &[1, 2], &[]);
        tk(&mut e, TkButton::Stop);
        assert_eq!(e.state().team, tally(2, 5, 2)); // the board stays until the next press
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().team, tally(0, 5, 0));
        assert_eq!(e.state().round, TEAM_FIGHTS);
        assert!(e.fights().is_empty());
        tk(&mut e, TkButton::F1);
        assert_eq!(e.state().team, tally(0, 5, 0));
    }

    /// Ответ заказчика: «выходит кто-то еще раз, штраф прикладывается сверху».
    #[test]
    fn a_missing_member_takes_no_fight_away_and_the_penalty_goes_on_top() {
        for (red, blue) in [(1, 0), (0, 1), (1, 1), (2, 0), (0, 2), (2, 1), (2, 2)] {
            let mut e = missing(red, blue);
            for fight in 1..=TEAM_FIGHTS - 1 {
                play(&mut e, &[], &[]);
                assert_eq!(e.state().round, fight, "{red} {blue}");
                assert_eq!(e.phase(), Phase::Break, "{red} {blue}");
            }
            play(&mut e, &[], &[]);
            assert_eq!(e.fights().len(), usize::from(TEAM_FIGHTS), "{red} {blue}");
        }
    }

    #[test]
    fn the_penalty_decides_only_after_all_five_fights() {
        let mut e = missing(1, 0);
        for _ in 0..TEAM_FIGHTS {
            assert_eq!(e.outcome(), None);
            play(&mut e, &[], &[]);
        }
        assert_eq!(e.state().team, tally(0, 5, 20));
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::MatchScore));
    }

    #[test]
    fn level_short_teams_go_to_the_extra_bout_after_five_fights() {
        let mut e = missing(2, 2);
        for fight in 1..=TEAM_FIGHTS - 1 {
            play(&mut e, &[], &[]);
            assert_eq!(e.state().round, fight);
            assert_eq!(e.phase(), Phase::Break);
        }
        play(&mut e, &[], &[]);
        assert_eq!(e.state().team, tally(10, 10, 20));
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(e.state().round, TEAM_EXTRA_BOUT_ROUND);
    }

    #[test]
    fn a_restored_short_team_is_not_concluded_before_the_fifth_fight() {
        let mut e = missing(1, 0);
        e.restore(snapshot(TEAM_FIGHTS - 1, ClockTime::ZERO, tally(0, 5, 16)));
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.outcome(), None);

        let mut e = missing(1, 0);
        e.restore(snapshot(TEAM_FIGHTS, ClockTime::ZERO, tally(0, 5, 20)));
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::MatchScore));
    }

    // ---- extra bout ----

    #[test]
    fn tied_match_gets_extra_bout_of_two_minutes() {
        let mut e = level_match();
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(e.state().round, TEAM_EXTRA_BOUT_ROUND);
        assert_eq!(e.outcome(), None);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().timer, time(2, 0));
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.state().round_kind, RoundKind::Regular);
        assert_eq!(e.state().round, TEAM_EXTRA_BOUT_ROUND);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        e.advance(Ticks(e.now().0 + 100));
        assert_eq!(e.state().timer, time(1, 59));
    }

    #[test]
    fn a_round_abort_in_the_extra_bout_shows_two_minutes_again() {
        let mut e = in_extra_bout();
        e.advance(Ticks(e.now().0 + 1_000));
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.state().timer, time(2, 0));
    }

    #[test]
    fn extra_bout_winner_takes_the_match_and_its_votes_count() {
        let mut e = in_extra_bout();
        pt(&mut e, 1, Side::Blue, 1);
        pt(&mut e, 2, Side::Blue, 1);
        let out = run_out(&mut e);
        assert_eq!(count_sound(&out, ROUND_END_CUE.unwrap()), 1);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::MatchScore));
        assert_eq!(e.state().votes, v(0, 2, 2));
        let added = |n: u8| if TEAM_EXTRA_BOUT_VOTES_ADDED { n } else { 0 };
        assert_eq!(e.state().team, tally(0, added(2), 20 + added(2)));
        let last = e.fights().last().unwrap();
        assert_eq!(last.fight, TEAM_EXTRA_BOUT_ROUND);
        assert_eq!(last.winner, Some(Side::Blue));
        assert_eq!(last.by, Some(WinBy::Votes));
        assert_eq!(e.fights().len(), 6);
    }

    #[test]
    fn tied_extra_bout_goes_to_first_action() {
        let mut e = awaiting_first_action();
        assert_eq!(e.state().votes, v(1, 3, 0));
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
        assert_eq!(e.outcome(), None);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().round_kind, RoundKind::FirstTechnical);
        pt(&mut e, 1, Side::Blue, 1);
        assert_eq!(e.phase(), Phase::Running);
        let out = pt(&mut e, 2, Side::Blue, 1);
        assert_eq!(count_stops(&out), 1);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::MatchScore));
    }

    #[test]
    fn the_first_action_adds_nothing_to_the_tally() {
        let mut e = awaiting_first_action();
        let before = e.state().team;
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Blue, 1);
        pt(&mut e, 2, Side::Blue, 1);
        assert_eq!(e.state().team, before);
    }

    fn first_action_won_by_blue() -> Engine {
        let mut e = awaiting_first_action();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Blue, 1);
        pt(&mut e, 2, Side::Blue, 1);
        e
    }

    #[test]
    fn the_first_action_is_listed_after_the_extra_bout() {
        let e = first_action_won_by_blue();
        assert_eq!(e.fights().len(), 7);
        let last = e.fights().last().unwrap();
        assert_eq!(last.fight, TEAM_EXTRA_BOUT_ROUND);
        assert_eq!(last.winner, Some(Side::Blue));
        assert_eq!(last.by, Some(WinBy::FirstTechnical));
        assert_eq!(last.votes, v(0, 2, 2));
        assert_eq!(last.blue.points, [1, 1, 0, 0, 0]);
        // The match outcome stays what it was.
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::MatchScore));
    }

    #[test]
    fn a_first_action_sent_by_button_is_listed_without_an_extra_bout() {
        let mut e = level_match();
        tk(&mut e, TkButton::FirstTechnical);
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        pt(&mut e, 2, Side::Red, 1);
        assert_eq!(e.fights().len(), 6);
        assert_eq!(e.fights()[5].by, Some(WinBy::FirstTechnical));
    }

    #[test]
    fn a_restore_to_another_majority_forgets_the_first_action_of_the_old_one() {
        let mut e = first_action_won_by_blue();
        let mut other = e.state().clone();
        other.blue.points = [0; JUDGE_COUNT];
        other.red.points = [1, 1, 0, 0, 0];
        other.votes = v(2, 2, 0);
        e.restore(other);
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::MatchScore));
        assert_eq!(e.fights().len(), 6);
        assert!(e
            .fights()
            .iter()
            .all(|f| f.by != Some(WinBy::FirstTechnical)));
    }

    #[test]
    fn restoring_the_decided_first_action_does_not_list_it_twice() {
        let mut e = first_action_won_by_blue();
        let finished = e.state().clone();
        e.restore(finished);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.fights().len(), 7);
    }

    #[test]
    fn a_restore_from_before_the_decision_forgets_the_first_action() {
        // The first action still undecided, then the extra bout's closing board.
        let mut undecided = awaiting_first_action();
        let before_extra_cleared = undecided.state().clone();
        tk(&mut undecided, TkButton::Start);
        pt(&mut undecided, 1, Side::Blue, 1);
        let one_card = undecided.state().clone();

        let mut e = undecided.clone();
        pt(&mut e, 2, Side::Blue, 1);
        assert_eq!(e.fights().len(), 7);
        e.restore(one_card);
        assert_eq!(e.fights().len(), 6);
        assert_eq!(e.outcome(), None);
        // The same win again is listed once.
        tk(&mut e, TkButton::Start);
        pt(&mut e, 2, Side::Blue, 1);
        assert_eq!(e.fights().len(), 7);

        e.restore(before_extra_cleared);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
        assert_eq!(e.fights().len(), 6);
    }

    #[test]
    fn a_warning_loss_in_the_extra_bout_is_a_match_score_win() {
        let mut e = in_extra_bout();
        warn(&mut e, Side::Red);
        warn(&mut e, Side::Red);
        let out = warn(&mut e, Side::Red);
        assert_eq!(count_stops(&out), 1);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::MatchScore));
        assert_eq!(e.state().votes, v(0, 0, 4));
        let last = e.fights().last().unwrap();
        assert_eq!(last.by, Some(WinBy::Warnings));
        assert_eq!(last.votes, v(0, 0, 4));
        let added = if TEAM_EXTRA_BOUT_VOTES_ADDED { 4 } else { 0 };
        assert_eq!(e.state().team, tally(0, added, 20));
    }

    #[test]
    fn disqualification_in_the_extra_bout_is_a_match_score_win() {
        let mut waiting = level_match();
        dq(&mut waiting, Side::Red);
        assert_eq!(waiting.outcome(), outcome(Side::Blue, WinBy::MatchScore));

        let mut running = in_extra_bout();
        dq(&mut running, Side::Red);
        assert_eq!(running.outcome(), outcome(Side::Blue, WinBy::MatchScore));
        assert_eq!(
            running.fights().last().unwrap().by,
            Some(WinBy::Disqualification)
        );
        assert_eq!(running.state().timer, ClockTime::ZERO);
    }

    #[test]
    fn disqualification_at_the_first_action_adds_nothing_to_the_tally() {
        let mut waiting = awaiting_first_action();
        let before = waiting.state().team;
        dq(&mut waiting, Side::Red);
        assert_eq!(waiting.outcome(), outcome(Side::Blue, WinBy::MatchScore));
        assert_eq!(waiting.state().votes, v(0, 0, 4));
        assert_eq!(waiting.state().team, before);
        assert_eq!(waiting.fights().len(), 6);

        let mut running = awaiting_first_action();
        tk(&mut running, TkButton::Start);
        dq(&mut running, Side::Red);
        assert_eq!(running.outcome(), outcome(Side::Blue, WinBy::MatchScore));
        assert_eq!(running.state().team, before);
        assert!(!running.state().flags.main_timer_running);
    }

    // ---- restore (T6c, T9b) ----

    fn snapshot(round: u8, timer: ClockTime, team: Option<TeamTally>) -> BoutState {
        let mut s = BoutState::blank(Mode::TeamSparring);
        s.round = round;
        s.timer = timer;
        s.team = team;
        s
    }

    fn restored(state: BoutState) -> Engine {
        let mut e = team_eng();
        e.restore(state);
        e
    }

    #[test]
    fn restored_last_fight_with_a_lead_is_finished() {
        let e = restored(snapshot(5, ClockTime::ZERO, tally(7, 6, 7)));
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::MatchScore));
        assert!(e.fights().is_empty());
        assert_eq!(e.state().team, tally(7, 6, 7));
    }

    #[test]
    fn restored_level_match_awaits_the_extra_bout() {
        let e = restored(snapshot(5, ClockTime::ZERO, tally(6, 6, 8)));
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(e.state().round, TEAM_EXTRA_BOUT_ROUND);
        assert_eq!(e.outcome(), None);
    }

    #[test]
    fn restored_snapshots_of_a_real_match_come_back_the_same() {
        let mut won = team_eng();
        play(&mut won, &[1, 2], &[]);
        for _ in 0..4 {
            play(&mut won, &[], &[]);
        }
        let mut lost_on_warnings = in_extra_bout();
        for _ in 0..3 {
            warn(&mut lost_on_warnings, Side::Red);
        }
        let mut extra_won = in_extra_bout();
        pt(&mut extra_won, 1, Side::Red, 1);
        pt(&mut extra_won, 2, Side::Red, 1);
        run_out(&mut extra_won);
        let mut extra_dq = in_extra_bout();
        dq(&mut extra_dq, Side::Blue);
        for original in [
            won,
            level_match(),
            lost_on_warnings,
            extra_won,
            extra_dq,
            awaiting_first_action(),
        ] {
            let e = restored(original.state().clone());
            assert_eq!(e.phase(), original.phase());
            assert_eq!(e.outcome(), original.outcome());
            // Nothing is counted twice.
            assert_eq!(e.state().team, original.state().team);
            assert_eq!(e.state().votes, original.state().votes);
            assert_eq!(e.state().round, original.state().round);
        }
    }

    fn assert_stays_won_by_blue(state: BoutState) {
        let before = state.team;
        let mut e = restored(state);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::MatchScore));
        assert_eq!(e.state().team, before);
        assert_eq!(e.advance(Ticks(e.now().0 + 10_000)), vec![]);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Setup); // a new bout, not a rerun
    }

    #[test]
    fn restored_disqualification_at_the_first_action_stays_won() {
        // Ruling T9c: running, waiting after the tie, and forced with time left on the clock.
        let mut running = awaiting_first_action();
        tk(&mut running, TkButton::Start);
        assert_eq!(running.state().round_kind, RoundKind::FirstTechnical);
        pt(&mut running, 3, Side::Red, 1);
        dq(&mut running, Side::Red);

        let mut waiting = awaiting_first_action();
        dq(&mut waiting, Side::Red);

        let mut forced = in_extra_bout();
        forced.advance(Ticks(forced.now().0 + 1_000));
        tk(&mut forced, TkButton::FirstTechnical);
        assert_ne!(forced.state().timer, ClockTime::ZERO);
        dq(&mut forced, Side::Red);

        for e in [running, waiting, forced] {
            assert_stays_won_by_blue(e.state().clone());
        }
    }

    #[test]
    fn restored_disqualification_in_the_extra_bout_stays_won() {
        let mut e = in_extra_bout();
        pt(&mut e, 1, Side::Red, 1);
        dq(&mut e, Side::Red);
        assert_stays_won_by_blue(e.state().clone());
    }

    #[test]
    fn restored_disqualification_with_the_same_cards_in_the_extra_bout_is_still_decided() {
        // The cards already read 0-0-4; the extra bout's 0:00 decides it all the same.
        let mut e = in_extra_bout();
        for judge in 1..=4 {
            pt(&mut e, judge, Side::Blue, 1);
        }
        dq(&mut e, Side::Red);
        assert_stays_won_by_blue(e.state().clone());
    }

    #[test]
    fn four_votes_on_the_board_do_not_end_a_normal_fight_on_restore() {
        // Ruling T9c names only the extra bout and the first action: a normal fight shows such votes
        // only in the break that follows its closing.
        let mut s = snapshot(2, time(0, 40), tally(1, 0, 3));
        s.votes = v(4, 0, 0);
        let e = restored(s);
        assert!(matches!(e.phase(), Phase::Paused { .. }));
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().team, tally(1, 0, 3));
    }

    #[test]
    fn same_engine_restore_of_the_extra_bout_wait_forgets_the_bout() {
        let mut e = level_match();
        let wait = e.state().clone();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        pt(&mut e, 2, Side::Red, 1);
        run_out(&mut e);
        assert_eq!(e.fights().len(), 6);

        e.restore(wait);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(e.fights().len(), 5);

        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Blue, 1);
        pt(&mut e, 2, Side::Blue, 1);
        run_out(&mut e);
        let extra: Vec<_> = e
            .fights()
            .iter()
            .filter(|f| f.fight == TEAM_EXTRA_BOUT_ROUND)
            .collect();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].winner, Some(Side::Blue));
    }

    #[test]
    fn same_engine_restore_of_a_decided_extra_bout_keeps_it() {
        let mut e = in_extra_bout();
        pt(&mut e, 1, Side::Red, 1);
        pt(&mut e, 2, Side::Red, 1);
        run_out(&mut e);
        let decided = e.state().clone();
        e.restore(decided);
        assert_eq!(e.fights().len(), 6);
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::MatchScore));
    }

    #[test]
    fn restored_extra_bout_at_zero_is_decided_from_the_board() {
        let mut won = snapshot(TEAM_EXTRA_BOUT_ROUND, ClockTime::ZERO, tally(6, 6, 8));
        won.blue.points = [1, 1, 0, 0, 0];
        let e = restored(won);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::MatchScore));
        assert_eq!(e.state().team, tally(6, 6, 8));

        let mut level = snapshot(TEAM_EXTRA_BOUT_ROUND, ClockTime::ZERO, tally(6, 6, 8));
        level.blue.points = [1, 0, 0, 0, 0];
        let e = restored(level);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
        assert_eq!(e.outcome(), None);
    }

    #[test]
    fn restored_wait_for_the_extra_bout_does_not_skip_it() {
        // The frame of `Awaiting(ExtraRound)`: fight 6, 0:00, nothing on the board, no votes.
        let snapshot = level_match().state().clone();
        let mut e = restored(snapshot);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().timer, time(2, 0));
    }

    #[test]
    fn restored_extra_bout_in_progress_runs_to_its_decision() {
        let mut e = restored(snapshot(TEAM_EXTRA_BOUT_ROUND, time(0, 30), tally(6, 6, 8)));
        assert!(matches!(e.phase(), Phase::Paused { .. }));
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.state().timer, time(2, 0));
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        pt(&mut e, 2, Side::Red, 1);
        run_out(&mut e);
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::MatchScore));
    }

    #[test]
    fn restored_first_action_with_a_winner_is_a_match_score_win() {
        // Ruling T6d, in this mode's outcome.
        let mut s = snapshot(9, ClockTime::ZERO, tally(6, 6, 8));
        s.round_kind = RoundKind::FirstTechnical;
        s.red.points = [1, 1, 0, 0, 0];
        let e = restored(s);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::MatchScore));
    }

    #[test]
    fn restored_fight_is_not_concluded_before_the_last_one() {
        let e = restored(snapshot(3, ClockTime::ZERO, tally(4, 1, 3)));
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.outcome(), None);

        let mut in_break = snapshot(5, ClockTime::ZERO, tally(4, 1, 3));
        in_break.flags.in_break = true;
        assert!(matches!(restored(in_break).phase(), Phase::Paused { .. }));

        let e = restored(snapshot(5, time(0, 10), tally(4, 1, 3)));
        assert!(matches!(e.phase(), Phase::Paused { .. }));
        assert_eq!(e.outcome(), None);
    }

    #[test]
    fn restored_idle_frame_is_not_concluded() {
        // Ruling T6e, with a penalty on the board: the idle frame, 5 for the fights.
        let mut e = missing(1, 0);
        let frame = e.state().clone();
        e.restore(frame);
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.outcome(), None);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().timer, time(1, 0));
    }

    #[test]
    fn restored_fight_with_three_warnings_closes_that_fight() {
        let mut s = snapshot(2, time(0, 40), tally(1, 0, 3));
        s.blue.warnings = 3;
        let e = restored(s);
        assert_eq!(e.phase(), Phase::Break);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().team, tally(5, 0, 3));
        assert_eq!(e.state().round, 2);
        assert_eq!(e.fights()[0].by, Some(WinBy::Warnings));
    }

    #[test]
    fn restore_on_the_same_engine_forgets_the_fights_after_the_snapshot() {
        let mut e = team_eng();
        play(&mut e, &[1], &[]);
        let after_one = e.state().clone();
        play(&mut e, &[2], &[]);
        assert_eq!(e.fights().len(), 2);
        e.restore(after_one);
        assert_eq!(e.fights().len(), 1);
        tk(&mut e, TkButton::Start); // resume the break
        tk(&mut e, TkButton::Start); // skip it, if it may be skipped
        if e.phase() != Phase::Running {
            run_out(&mut e);
            tk(&mut e, TkButton::Start);
        }
        run_out(&mut e);
        assert_eq!(e.fights().len(), 2);
        assert_eq!(e.fights()[1].fight, 2);
    }

    #[test]
    fn restore_of_a_finished_match_on_the_same_engine_keeps_its_fights() {
        let mut e = team_eng();
        play(&mut e, &[1, 2], &[]);
        for _ in 0..4 {
            play(&mut e, &[], &[]);
        }
        let finished = e.state().clone();
        e.restore(finished);
        assert_eq!(e.fights().len(), 5);
        assert_eq!(e.phase(), Phase::Finished);
    }

    #[test]
    fn fights_survive_a_serde_round_trip() {
        let mut e = team_eng();
        play(&mut e, &[1], &[]);
        let text = serde_json::to_string(&e).unwrap();
        assert_eq!(serde_json::from_str::<Engine>(&text).unwrap(), e);
    }
}
