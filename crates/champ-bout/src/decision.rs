//! Decision by judges' votes, the extra round and the first technical action (spec 5 [З]):
//! draw, then extra round, then first technical action.

use crate::engine::{Awaiting, Engine, Outcome, Phase, WinBy};
use crate::guesses::{
    EXTRA_ROUND_DISPLAY_NUMBER, EXTRA_ROUND_ZERO_DELAY_TICKS, EXTRA_WAIT_DISPLAY_NUMBER,
    FIRST_TECHNICAL_WINDOW_TICKS, FIRST_TECHNICAL_ZEROES_BOARD, PENALTIES_CARRY_INTO_EXTRA_TIME,
    PENALTY_CANCEL_LIFTS_LOSS, VOTES_UPDATED_LIVE,
};
use crate::input::Output;
use crate::penalties::{
    disqualification_reason, disqualification_winner, disqualify, penalty_disqualifies,
    penalty_points, votes_on_disqualification, RemarkDeduction,
};
use crate::setup::{RuleSet, EXTRA_ROUND_SECONDS};
use crate::team;
use crate::tul;
use crate::types::{
    BoutState, ClockTime, JudgeId, Mode, RoundKind, Side, SoundCue, Votes, JUDGE_COUNT,
};

/// §8 [Ф], T4: judge 5's handset does not vote in sparring.
pub const VOTING_JUDGES: [JudgeId; 4] = [
    JudgeId::ALL[0],
    JudgeId::ALL[1],
    JudgeId::ALL[2],
    JudgeId::ALL[3],
];
/// T4 ii.d, SP5, 09 2.3.
pub const MIN_VOTES_TO_WIN: u8 = 2;

/// The two numbers the board alternates while the first technical waits for `Start`
/// (03-sparring-4).
pub(crate) const FIRST_TECHNICAL_ROUND_NUMBERS: [u8; 2] = [9, 0];

/// Each voting judge compares the two scores on his card. Penalties count in a regular and an extra
/// round, not in a first-technical one, where the raw cells are compared. The score is signed. The
/// device's own comparison floors at 0 (03-sparring-5: one and two warnings on 0:0 still read 0-4-0);
/// the rules table is the owner's and stays as it is.
pub fn votes(state: &BoutState) -> Votes {
    votes_with(state, RuleSet::Standard, RemarkDeduction::EachTime)
}

/// `votes` with the remarks counted as `rules` and `deduction` say.
pub fn votes_with(state: &BoutState, rules: RuleSet, deduction: RemarkDeduction) -> Votes {
    votes_by(|side, judge| {
        let s = state.side(side);
        let points = i16::from(s.points[judge.index()]);
        if state.round_kind == RoundKind::FirstTechnical {
            points
        } else {
            points - penalty_points(rules, deduction, s.remarks, s.warnings)
        }
    })
}

/// The votes of the engine's board under its setup.
pub(crate) fn engine_votes(e: &Engine) -> Votes {
    votes_with(&e.state, e.setup.rules, e.setup.remark_deduction)
}

/// The per-judge comparison, whoever supplies the scores (the rules layer has its own true ones).
pub(crate) fn votes_by(score: impl Fn(Side, JudgeId) -> i16) -> Votes {
    let mut v = Votes {
        red: 0,
        draw: 0,
        blue: 0,
    };
    for judge in VOTING_JUDGES {
        match score(Side::Red, judge).cmp(&score(Side::Blue, judge)) {
            std::cmp::Ordering::Greater => v.red += 1,
            std::cmp::Ordering::Equal => v.draw += 1,
            std::cmp::Ordering::Less => v.blue += 1,
        }
    }
    v
}

/// More votes than the other side and at least `MIN_VOTES_TO_WIN`; else a tie. Draws are never
/// compared.
pub fn decide(v: Votes) -> Option<Side> {
    if v.red > v.blue && v.red >= MIN_VOTES_TO_WIN {
        Some(Side::Red)
    } else if v.blue > v.red && v.blue >= MIN_VOTES_TO_WIN {
        Some(Side::Blue)
    } else {
        None
    }
}

/// The main timer reached 0 in the last regular round or the extra round. Silent: the caller
/// has sent the one end cue (ruling T6a).
pub(crate) fn end_of_last_round(e: &mut Engine) {
    let (by, next) = match e.state.round_kind {
        RoundKind::Extra => (WinBy::ExtraRound, Awaiting::FirstTechnical),
        RoundKind::Regular | RoundKind::FirstTechnical => (WinBy::Votes, Awaiting::ExtraRound),
    };
    let current = engine_votes(e);
    e.state.votes = current;
    e.state.flags.main_timer_running = false;
    match decide(current) {
        Some(winner) => {
            e.phase = Phase::Finished;
            e.outcome = Some(Outcome { winner, by });
        }
        None if next == Awaiting::ExtraRound => await_extra_round(e),
        None => await_first_technical(e),
    }
}

/// 03-sparring-4 109.1 to 141.9: round 1 on the board, which zeroes by itself after a moment. A
/// correction made during the wait does not arm the zeroing again.
fn await_extra_round(e: &mut Engine) {
    if e.phase != Phase::Awaiting(Awaiting::ExtraRound) {
        e.extra_round_zero_ticks = Some(EXTRA_ROUND_ZERO_DELAY_TICKS);
    }
    e.state.round = EXTRA_WAIT_DISPLAY_NUMBER;
    e.phase = Phase::Awaiting(Awaiting::ExtraRound);
}

/// The wait's alternating number, in personal sparring; a team match keeps the extra bout's number
/// on the board (not recorded).
pub(crate) fn await_first_technical(e: &mut Engine) {
    if e.state.mode == Mode::Sparring && e.phase != Phase::Awaiting(Awaiting::FirstTechnical) {
        e.state.round = FIRST_TECHNICAL_ROUND_NUMBERS[0];
        e.round_toggle_ticks = 0;
    }
    e.phase = Phase::Awaiting(Awaiting::FirstTechnical);
}

/// The wait's moment has passed: the board zeroes by itself (03-sparring-4 113.7). The votes stay
/// live, as the frame shows.
pub(crate) fn zero_board_in_the_wait(e: &mut Engine) {
    zero_board(e);
    e.state.votes = engine_votes(e);
}

/// A loss by penalties is decided while the bout has not stopped (03-sparring-5).
pub(crate) fn loss_holds(e: &Engine) -> bool {
    e.outcome.is_some() && e.phase != Phase::Finished
}

/// Runs after every accepted point, cancel, remark or warning that did not close a team fight. A
/// loss by penalties is a function of the counters: reached, it fixes the votes at four for the
/// opponent; gone, the votes are live again.
pub(crate) fn after_scoring_change(e: &mut Engine) {
    // The votes of a closed team fight stay on the board through the break (`06-team` 155.9 to 159.3).
    if e.state.mode.is_tul_like() || team::holds_closed_fight(&e.state) {
        return;
    }
    if e.state.mode == Mode::Sparring {
        settle_penalty_loss(e);
        if loss_holds(e) {
            return;
        }
    }
    if VOTES_UPDATED_LIVE {
        e.state.votes = engine_votes(e);
    }
}

fn settle_penalty_loss(e: &mut Engine) {
    let over = Side::BOTH.into_iter().find(|side| {
        let s = e.state.side(*side);
        penalty_disqualifies(e.setup.rules, s.remarks, s.warnings)
    });
    match over {
        Some(loser) => {
            let s = e.state.side(loser);
            let by = disqualification_reason(s.remarks, s.warnings);
            let winner = loser.other();
            e.outcome = Some(Outcome { winner, by });
            e.state.votes = votes_on_disqualification(winner);
        }
        None if PENALTY_CANCEL_LIFTS_LOSS && loss_holds(e) => e.outcome = None,
        None => {}
    }
}

/// A first-technical round ends when an accepted press leaves a majority on the raw cells, also when
/// it stands in `Ready`, or when the operator types one, also in a pause. A decided loss by penalties
/// already stands.
pub(crate) fn check_first_technical(e: &mut Engine, out: &mut Vec<Output>) {
    if e.state.round_kind == RoundKind::FirstTechnical
        && matches!(
            e.phase,
            Phase::Running | Phase::Ready | Phase::Paused { .. }
        )
        && e.outcome.is_none()
    {
        let current = engine_votes(e);
        if let Some(winner) = decide(current) {
            finish_first_technical(e, winner, current);
            team::record_first_action(e, current);
            out.push(Output::Sound(SoundCue::Stop));
        }
    }
}

/// A press in a first-technical round clears itself after its window (03-sparring-4 220.0 to 221.0),
/// and the votes follow. A majority that this leaves behind does not finish the bout.
pub(crate) fn tick_first_technical_windows(e: &mut Engine) {
    let mut cleared = false;
    for side in Side::BOTH {
        for judge in JudgeId::ALL {
            let window = &mut e.first_technical_windows[side.index()][judge.index()];
            if *window > 0 {
                *window -= 1;
                if *window == 0 {
                    e.state.side_mut(side).points[judge.index()] = 0;
                    cleared = true;
                }
            }
        }
    }
    if cleared {
        after_scoring_change(e);
    }
}

/// Fresh windows for what a restored first-technical board holds.
pub(crate) fn rewindow_first_technical(e: &mut Engine) {
    e.first_technical_windows = [[0; JUDGE_COUNT]; 2];
    if e.state.round_kind != RoundKind::FirstTechnical {
        return;
    }
    // Judge 5's cell holds no press in the sparring modes: a team match's shows the tally.
    for side in Side::BOTH {
        for judge in VOTING_JUDGES {
            if e.state.side(side).points[judge.index()] != 0 {
                e.first_technical_windows[side.index()][judge.index()] =
                    FIRST_TECHNICAL_WINDOW_TICKS;
            }
        }
    }
}

/// A card corrected during the wait the horn left: the decision is taken again, silently. A first
/// technical action sent by its button out of a regular round or a stopped first action stands. Sent
/// from an extra round whose clock was typed to 0:00 it does not: that extra round is over, so a later
/// correction can finish the bout by `ExtraRound`. A team match stays as it is: its tally closed with
/// the fight.
pub(crate) fn recheck_after_the_horn(e: &mut Engine) {
    let waiting_on_the_cards = matches!(
        (e.phase, e.state.round_kind),
        (Phase::Awaiting(Awaiting::ExtraRound), RoundKind::Regular)
            | (Phase::Awaiting(Awaiting::FirstTechnical), RoundKind::Extra)
    );
    if e.state.mode == Mode::Sparring && waiting_on_the_cards && e.state.timer == ClockTime::ZERO {
        end_of_last_round(e);
    }
}

/// Silent, so that `restore` can use it; a live finish adds the cue and the team match's list entry.
fn finish_first_technical(e: &mut Engine, winner: Side, current: Votes) {
    e.state.votes = current;
    e.clear_extra_timer();
    e.state.flags.main_timer_running = false;
    e.phase = Phase::Finished;
    // In a team match the first action only ends the extra bout's tie.
    let by = if e.state.mode == Mode::TeamSparring {
        WinBy::MatchScore
    } else {
        WinBy::FirstTechnical
    };
    e.outcome = Some(Outcome { winner, by });
}

/// `Start` during the wait. Personal sparring: one press, at any moment of it, clears the board and
/// runs the extra round (03-sparring-4 141.9; the manual's two presses are not what this box does).
/// A team match still takes one press to prepare its extra bout and another to run it.
pub(crate) fn begin_extra_round(e: &mut Engine, out: &mut Vec<Output>) {
    if e.state.mode == Mode::TeamSparring {
        team::prepare_extra_bout(e);
        return;
    }
    zero_board(e);
    e.state.round_kind = RoundKind::Extra;
    e.state.round = EXTRA_ROUND_DISPLAY_NUMBER;
    e.round_seconds_current = EXTRA_ROUND_SECONDS;
    e.state.timer = ClockTime::from_seconds(EXTRA_ROUND_SECONDS);
    e.begin_round(out);
}

/// The only `Start` of the first technical action: the round number stands at 0 from here on.
pub(crate) fn begin_first_technical(e: &mut Engine, out: &mut Vec<Output>) {
    if FIRST_TECHNICAL_ZEROES_BOARD {
        zero_board(e);
    }
    e.state.round_kind = RoundKind::FirstTechnical;
    e.state.round = FIRST_TECHNICAL_ROUND_NUMBERS[1];
    e.state.timer = ClockTime::ZERO;
    e.begin_round(out);
}

pub(crate) fn zero_board(e: &mut Engine) {
    e.first_technical_windows = [[0; JUDGE_COUNT]; 2];
    for side in Side::BOTH {
        let s = e.state.side_mut(side);
        s.points = [0; JUDGE_COUNT];
        if !PENALTIES_CARRY_INTO_EXTRA_TIME {
            s.remarks = 0;
            s.warnings = 0;
        }
    }
    e.state.show_team_tally();
    e.state.votes = Votes {
        red: 0,
        draw: 0,
        blue: 0,
    };
}

/// Rulings T6c, T6d: a snapshot of a concluded bout comes back concluded, silently. The idle frame
/// is not one, nor a board nobody has scored on that shows no votes (T6e). Both sides over the
/// penalty limit cannot arise in a bout (`penalties::penalty`); Red is then checked first.
pub(crate) fn conclude_restored(e: &mut Engine, was_running: bool) {
    if e.state.mode.is_tul_like() {
        tul::conclude_restored(e, was_running);
        return;
    }
    // A team break holds a fight already in the tally, cards and all.
    if e.idle_round || team::holds_closed_fight(&e.state) {
        return;
    }
    for side in Side::BOTH {
        let s = e.state.side(side);
        let (remarks, warnings) = (s.remarks, s.warnings);
        if penalty_disqualifies(e.setup.rules, remarks, warnings) {
            lost_on_restore(e, side, disqualification_reason(remarks, warnings));
            return;
        }
    }
    // Ruling T9c: an operator's disqualification shows only in the votes. When the cards already
    // read the same the snapshot cannot tell it from a round in progress, and the bout resumes; the
    // journal is the authority on that result. A normal team fight never reaches this: it closes into
    // a break, or into a cleared board at the end of the match.
    let shown = e.state.votes;
    if (e.state.mode != Mode::TeamSparring || team::in_extra_bout(&e.state))
        && shown != engine_votes(e)
    {
        if let Some(winner) = disqualification_winner(shown) {
            lost_on_restore(e, winner.other(), WinBy::Disqualification);
            return;
        }
    }
    if e.state.round_kind == RoundKind::FirstTechnical {
        let current = engine_votes(e);
        if let Some(winner) = decide(current) {
            finish_first_technical(e, winner, current);
        }
        return;
    }
    let time_is_up = e.state.timer == ClockTime::ZERO && !e.state.flags.in_break;
    if e.state.mode == Mode::TeamSparring {
        if time_is_up {
            team::conclude_restored_at_zero(e);
        }
        return;
    }
    // Real frames end at round 1 after the final round; a non-final end shows `in_break`.
    let blank = BoutState::blank(e.state.mode);
    let never_scored = e.state.round_kind == RoundKind::Regular
        && e.state.votes == blank.votes
        && e.state.red == blank.red
        && e.state.blue == blank.blue;
    if time_is_up && !never_scored {
        end_of_last_round(e);
    }
}

fn lost_on_restore(e: &mut Engine, loser: Side, by: WinBy) {
    if e.state.mode == Mode::TeamSparring {
        team::restored_loss(e, loser, by);
    } else {
        disqualify(e, loser, by);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::*;
    use crate::guesses::*;
    use crate::input::*;
    use crate::penalties::VOTES_ON_DISQUALIFICATION;
    use crate::setup::*;
    use crate::test_support::{eng, pt, reason, rk, tk, wn};
    use crate::types::*;

    const RED_ONLY: Votes = Votes {
        red: 1,
        draw: 3,
        blue: 0,
    };

    /// 1:00 x 1 sparring.
    fn one_round() -> Engine {
        Engine::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap()
    }

    fn run_for(e: &mut Engine, dt: u64) -> Vec<Output> {
        let until = Ticks(e.now().0 + dt);
        e.advance(until)
    }

    fn time(minutes: u8, seconds: u8) -> ClockTime {
        ClockTime { minutes, seconds }
    }

    fn outcome(winner: Side, by: WinBy) -> Option<Outcome> {
        Some(Outcome { winner, by })
    }

    fn count_sound(out: &[Output], cue: SoundCue) -> usize {
        out.iter().filter(|o| **o == Output::Sound(cue)).count()
    }

    fn count_stops(out: &[Output]) -> usize {
        count_sound(out, SoundCue::Stop)
    }

    /// A bout with no points, run to `Awaiting(ExtraRound)`.
    fn tied() -> Engine {
        let mut e = one_round();
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 6_000);
        e
    }

    /// The extra round running.
    fn in_extra_round() -> Engine {
        let mut e = tied();
        tk(&mut e, TkButton::Start);
        e
    }

    /// The first technical action running.
    fn in_first_technical() -> Engine {
        let mut e = in_extra_round();
        run_for(&mut e, 6_000);
        tk(&mut e, TkButton::Start);
        e
    }

    // ---- votes and decide ----

    #[test]
    fn voting_judges_are_one_to_four() {
        assert_eq!(VOTING_JUDGES.map(JudgeId::number), [1, 2, 3, 4]);
        assert_eq!(MIN_VOTES_TO_WIN, 2);
    }

    #[test]
    fn votes_use_judges_one_to_four_only() {
        let mut s = BoutState::blank(Mode::Sparring);
        s.red.points = [3, 0, 2, 2, 9];
        s.blue.points = [1, 0, 2, 5, 0]; // judge 5 would be a red vote
        assert_eq!(
            votes(&s),
            Votes {
                red: 1,
                draw: 2,
                blue: 1
            }
        );
    }

    #[test]
    fn remarks_change_votes() {
        let mut s = BoutState::blank(Mode::Sparring);
        s.red.points = [1, 1, 1, 1, 0];
        s.red.remarks = 3;
        assert_eq!(
            votes(&s),
            Votes {
                red: 0,
                draw: 4,
                blue: 0
            }
        );
    }

    #[test]
    fn negative_true_scores_vote_correctly() {
        let mut s = BoutState::blank(Mode::Sparring);
        s.red.warnings = 1;
        assert_eq!(
            votes(&s),
            Votes {
                red: 0,
                draw: 0,
                blue: 4
            }
        );
    }

    #[test]
    fn decide_needs_a_majority_and_two_votes() {
        let v = |red, draw, blue| Votes { red, draw, blue };
        assert_eq!(decide(v(1, 3, 0)), None); // 09 2.3: PR p. 75
        assert_eq!(decide(v(0, 3, 1)), None);
        assert_eq!(decide(v(0, 4, 0)), None);
        assert_eq!(decide(v(1, 2, 1)), None);
        assert_eq!(decide(v(2, 0, 2)), None);
        assert_eq!(decide(v(2, 2, 0)), Some(Side::Red));
        assert_eq!(decide(v(1, 0, 3)), Some(Side::Blue));
        assert_eq!(decide(v(2, 1, 2)), None);
        assert_eq!(decide(v(3, 0, 2)), Some(Side::Red)); // five judges in tul
    }

    #[test]
    fn votes_follow_every_scoring_change() {
        if !VOTES_UPDATED_LIVE {
            return;
        }
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        assert_eq!(e.state().votes, RED_ONLY);
        e.apply(Input::Judge {
            judge: JudgeId::new(1).unwrap(),
            button: JudgeButton::Cancel {
                side: Side::Red,
                value: 1,
            },
        });
        let all_draw = Votes {
            red: 0,
            draw: 4,
            blue: 0,
        };
        assert_eq!(e.state().votes, all_draw);
        for _ in 0..2 {
            rk(&mut e, Side::Blue);
        }
        assert_eq!(e.state().votes, all_draw); // two remarks cost nothing yet
        rk(&mut e, Side::Blue);
        let all_red = Votes {
            red: 4,
            draw: 0,
            blue: 0,
        };
        assert_eq!(e.state().votes, all_red);
        wn(&mut e, Side::Red);
        assert_eq!(e.state().votes, all_draw);
    }

    #[test]
    fn scoring_change_is_a_no_op_in_tul_like_modes() {
        for mode in [Mode::Tul, Mode::TeamTul, Mode::TraditionalSparring] {
            let mut e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(mode)).unwrap();
            e.state_mut().red.points = [3; JUDGE_COUNT];
            let before = e.state().clone();
            after_scoring_change(&mut e);
            assert_eq!(e.state(), &before);
        }
    }

    // ---- end of the last round ----

    #[test]
    fn win_by_votes_at_end_of_last_round() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        pt(&mut e, 2, Side::Red, 1);
        e.advance(Ticks(12_000));
        e.advance(Ticks(18_000));
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(30_000));
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::Votes));
        assert_eq!(e.phase(), Phase::Finished);
        assert!(!e.state().flags.main_timer_running);
    }

    #[test]
    fn one_three_zero_is_a_tie_not_a_win() {
        let mut e = one_round();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        e.advance(Ticks(6_000));
        assert_eq!(e.state().votes, RED_ONLY);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(e.outcome(), None);
        assert!(!e.state().flags.main_timer_running);
    }

    #[test]
    fn a_concluded_bout_gets_exactly_one_end_cue() {
        // Ruling T6a: the decision itself is silent, whatever it decides.
        let mut won = one_round();
        tk(&mut won, TkButton::Start);
        pt(&mut won, 1, Side::Blue, 1);
        pt(&mut won, 2, Side::Blue, 1);
        let out = run_for(&mut won, 6_000);
        assert_eq!(won.outcome(), outcome(Side::Blue, WinBy::Votes));
        assert_eq!(count_sound(&out, TIMED_WIN_END_CUE.unwrap()), 1);
        assert_eq!(count_stops(&out), 0);

        let mut level = one_round();
        tk(&mut level, TkButton::Start);
        let out = run_for(&mut level, 6_000);
        assert_eq!(count_sound(&out, ROUND_END_CUE.unwrap()), 1);
        assert_eq!(count_stops(&out), 0);
    }

    // ---- extra round ----

    #[test]
    fn one_press_zeroes_the_board_and_runs_the_extra_round() {
        let mut e = one_round();
        tk(&mut e, TkButton::Start);
        pt(&mut e, 1, Side::Red, 1);
        e.advance(Ticks(6_000));
        assert_eq!(e.state().red.points[0], 1); // board stays until the press or the moment passes
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().round_kind, RoundKind::Extra);
        assert_eq!(e.state().round, EXTRA_ROUND_DISPLAY_NUMBER);
        assert_eq!(e.state().timer, time(1, 0));
        assert_eq!(e.state().red.points, [0; JUDGE_COUNT]);
        assert_eq!(
            e.state().votes,
            Votes {
                red: 0,
                draw: 4,
                blue: 0
            }
        );
        run_for(&mut e, 100);
        assert_eq!(e.state().timer, time(0, 59));
    }

    #[test]
    fn penalties_do_not_carry_into_extra_round_by_default() {
        let mut e = one_round();
        tk(&mut e, TkButton::Start);
        rk(&mut e, Side::Red);
        wn(&mut e, Side::Blue);
        for judge in 1..=4 {
            pt(&mut e, judge, Side::Blue, 1); // level again on every card
        }
        run_for(&mut e, 6_000);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(e.state().red.remarks, 1);
        assert_eq!(e.state().blue.warnings, 1);
        tk(&mut e, TkButton::Start);
        let carried = u8::from(PENALTIES_CARRY_INTO_EXTRA_TIME);
        assert_eq!(e.state().red.remarks, carried);
        assert_eq!(e.state().blue.warnings, carried);
    }

    #[test]
    fn win_in_extra_round_is_reported_as_such() {
        let mut e = in_extra_round();
        pt(&mut e, 1, Side::Red, 1);
        pt(&mut e, 2, Side::Red, 1);
        let out = run_for(&mut e, 6_000);
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::ExtraRound));
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(count_sound(&out, TIMED_WIN_END_CUE.unwrap()), 1);
    }

    #[test]
    fn tie_after_extra_round_offers_first_technical() {
        let mut e = in_extra_round();
        run_for(&mut e, 6_000);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
        assert_eq!(e.outcome(), None);
    }

    #[test]
    fn extra_round_of_a_longer_bout_has_no_break_after_it() {
        // Round number 1 of 2 on the board: `round < rounds` must not send it to a break.
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(12_000));
        e.advance(Ticks(18_000));
        tk(&mut e, TkButton::Start);
        e.advance(Ticks(30_000));
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        tk(&mut e, TkButton::Start);
        assert_eq!(e.state().timer.total_seconds(), EXTRA_ROUND_SECONDS);
        run_for(&mut e, u64::from(EXTRA_ROUND_SECONDS) * TICKS_PER_SECOND);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
        assert!(!e.state().flags.in_break);
    }

    #[test]
    fn start_is_needed_while_awaiting_and_judges_are_not_heard() {
        let mut e = tied();
        assert_eq!(
            reason(&pt(&mut e, 1, Side::Red, 1)),
            IgnoreReason::NotInThisPhase
        );
        assert_eq!(reason(&rk(&mut e, Side::Red)), IgnoreReason::NotInThisPhase);
        assert_eq!(
            reason(&tk(&mut e, TkButton::Pause)),
            IgnoreReason::NotInThisPhase
        );
    }

    // ---- first technical action ----

    #[test]
    fn first_technical_starts_on_one_press_after_nine_and_zero() {
        let mut e = in_extra_round();
        run_for(&mut e, 6_000);
        assert_eq!(e.state().round, 9);
        run_for(&mut e, FIRST_TECHNICAL_ROUND_TOGGLE_TICKS - 1);
        assert_eq!(e.state().round, 9);
        run_for(&mut e, 1);
        assert_eq!(e.state().round, 0);
        run_for(&mut e, FIRST_TECHNICAL_ROUND_TOGGLE_TICKS);
        assert_eq!(e.state().round, 9);
        let out = tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert!(e.state().flags.main_timer_running);
        assert!(out.contains(&Output::Sound(ROUND_START_CUE.unwrap())));
        assert_eq!(e.state().round_kind, RoundKind::FirstTechnical);
        assert_eq!(e.state().round, 0);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        run_for(&mut e, 10 * FIRST_TECHNICAL_ROUND_TOGGLE_TICKS);
        assert_eq!(e.state().round, 0);
        assert_eq!(e.state().timer, ClockTime::ZERO);
    }

    #[test]
    fn first_technical_stands_still_in_a_pause() {
        let mut e = in_first_technical();
        pt(&mut e, 1, Side::Red, 1);
        tk(&mut e, TkButton::Pause);
        assert_eq!(run_for(&mut e, 1_000), vec![]);
        assert_eq!(e.state().round, 0);
        assert_eq!(e.state().red.points[0], 1); // the window waits too
    }

    #[test]
    fn first_technical_never_ends_by_time() {
        let mut e = in_first_technical();
        run_for(&mut e, 100_000);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.outcome(), None);
    }

    #[test]
    fn first_technical_needs_two_judges() {
        let mut e = in_first_technical();
        pt(&mut e, 3, Side::Blue, 1);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.outcome(), None);
        let out = pt(&mut e, 1, Side::Blue, 1);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::FirstTechnical));
        assert_eq!(count_stops(&out), 1);
        assert_eq!(
            e.state().votes,
            Votes {
                red: 0,
                draw: 2,
                blue: 2
            }
        );
        assert!(!e.state().flags.main_timer_running);
    }

    #[test]
    fn first_technical_ignores_a_carried_tie() {
        let mut e = in_extra_round();
        pt(&mut e, 1, Side::Red, 1);
        run_for(&mut e, 6_000);
        assert_eq!(e.state().votes, RED_ONLY);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
        tk(&mut e, TkButton::Start);
        if FIRST_TECHNICAL_ZEROES_BOARD {
            assert_eq!(e.state().red.points, [0; JUDGE_COUNT]);
        }
        pt(&mut e, 2, Side::Red, 1);
        assert_eq!(
            e.phase(),
            if FIRST_TECHNICAL_ZEROES_BOARD {
                Phase::Running
            } else {
                Phase::Finished
            }
        );
    }

    #[test]
    fn force_first_technical_button() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 3_000);
        assert_eq!(e.state().timer, time(1, 30));
        tk(&mut e, TkButton::FirstTechnical);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
        assert!(!e.state().flags.main_timer_running);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().round_kind, RoundKind::FirstTechnical);
        assert_eq!(e.state().timer, ClockTime::ZERO);
    }

    #[test]
    fn force_first_technical_works_in_every_open_phase() {
        let mut setup = eng();
        let mut ready = eng();
        tk(&mut ready, TkButton::Start);
        tk(&mut ready, TkButton::RoundAbort);
        let mut in_break = eng();
        tk(&mut in_break, TkButton::Start);
        in_break.advance(Ticks(12_000));
        let mut paused = eng();
        tk(&mut paused, TkButton::Start);
        tk(&mut paused, TkButton::Pause);
        let mut awaiting = tied();
        for e in [
            &mut setup,
            &mut ready,
            &mut in_break,
            &mut paused,
            &mut awaiting,
        ] {
            tk(e, TkButton::FirstTechnical);
            assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
            assert!(!e.state().flags.in_break);
            assert!(!e.state().flags.main_timer_running);
        }
    }

    #[test]
    fn force_first_technical_clears_the_extra_timer() {
        let mut e = eng();
        tk(&mut e, TkButton::Start);
        tk(&mut e, TkButton::Doctor);
        tk(&mut e, TkButton::FirstTechnical);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
        assert_eq!(e.extra_timer(), None);
        assert!(!e.state().flags.extra_timer_running);
    }

    #[test]
    fn force_first_technical_is_refused_when_finished_and_in_tul_like_modes() {
        let mut e = in_first_technical();
        pt(&mut e, 1, Side::Red, 1);
        pt(&mut e, 2, Side::Red, 1);
        assert_eq!(
            reason(&tk(&mut e, TkButton::FirstTechnical)),
            IgnoreReason::Finished
        );
        for mode in [Mode::Tul, Mode::TeamTul, Mode::TraditionalSparring] {
            let mut e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(mode)).unwrap();
            assert_eq!(
                reason(&tk(&mut e, TkButton::FirstTechnical)),
                IgnoreReason::NotInThisMode
            );
        }
    }

    #[test]
    fn a_remark_does_not_end_first_technical() {
        let mut e = in_first_technical();
        rk(&mut e, Side::Red);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().red.points[4], 0);
        assert_eq!(e.state().red.remarks, 1);
    }

    #[test]
    fn a_warning_in_first_technical_moves_no_card() {
        let mut e = in_first_technical();
        wn(&mut e, Side::Red);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(
            e.state().votes,
            Votes {
                red: 0,
                draw: 4,
                blue: 0
            }
        );
    }

    #[test]
    fn first_technical_finishes_on_a_press_in_ready_too() {
        let mut e = in_first_technical();
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.phase(), Phase::Ready);
        pt(&mut e, 1, Side::Red, 1);
        assert_eq!(e.phase(), Phase::Ready);
        let out = pt(&mut e, 2, Side::Red, 1);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::FirstTechnical));
        assert_eq!(count_stops(&out), 1);
    }

    #[test]
    fn round_abort_in_first_technical_keeps_the_clock_at_zero() {
        let mut e = in_first_technical();
        tk(&mut e, TkButton::RoundAbort);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().timer, ClockTime::ZERO);
        assert_eq!(e.state().round_kind, RoundKind::FirstTechnical);
    }

    #[test]
    fn stop_from_extra_time_then_start_begins_a_regular_bout() {
        let mut e = in_first_technical();
        let out = tk(&mut e, TkButton::Stop);
        assert_eq!(count_stops(&out), 1);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.state().round_kind, RoundKind::FirstTechnical);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Setup);
        assert_eq!(e.state().round_kind, RoundKind::Regular);
        assert_eq!(e.state().round, 1); // 1:00 x 1
        assert_eq!(e.state().timer, time(1, 0));
        tk(&mut e, TkButton::Start);
        run_for(&mut e, 100);
        assert_eq!(e.state().timer, time(0, 59));
    }

    // ---- restore (T6c) ----

    fn snapshot(round: u8, timer: ClockTime) -> BoutState {
        let mut s = BoutState::blank(Mode::Sparring);
        s.round = round;
        s.timer = timer;
        s
    }

    #[test]
    fn restore_with_three_warnings_is_finished_with_four_votes() {
        let mut s = snapshot(1, time(1, 5));
        s.blue.warnings = 3;
        s.flags.in_break = true;
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::Warnings));
        assert_eq!(
            e.state().votes,
            Votes {
                red: VOTES_ON_DISQUALIFICATION,
                draw: 0,
                blue: 0
            }
        );
        assert!(!e.state().flags.in_break);
        assert_eq!(run_for(&mut e, 10_000), vec![]);
    }

    #[test]
    fn restore_applies_the_rule_set_of_the_setup() {
        let mut s = snapshot(1, time(1, 5));
        s.red.remarks = 3;
        s.red.warnings = 2;
        let mut standard = eng();
        standard.restore(s.clone());
        assert_eq!(standard.outcome(), None);
        let mut fl =
            Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::FullLight))
                .unwrap();
        fl.restore(s);
        assert_eq!(fl.phase(), Phase::Finished);
        assert_eq!(fl.outcome(), outcome(Side::Blue, WinBy::PenaltySum));
    }

    #[test]
    fn restored_bout_won_on_votes_does_not_rerun_its_last_round() {
        let mut s = snapshot(2, ClockTime::ZERO);
        s.red.points = [1, 1, 0, 0, 0];
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Red, WinBy::Votes));
        assert_eq!(
            e.state().votes,
            Votes {
                red: 2,
                draw: 2,
                blue: 0
            }
        );
        assert_eq!(run_for(&mut e, 10_000), vec![]);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Setup);
    }

    #[test]
    fn restored_tie_after_the_last_round_awaits_the_extra_round() {
        let mut s = snapshot(2, ClockTime::ZERO);
        s.red.points = [1, 0, 0, 0, 0];
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state().red.points[0], 1); // board left as it is
    }

    #[test]
    fn restored_extra_round_at_zero_is_decided() {
        let extra = |red: [u8; JUDGE_COUNT]| {
            let mut s = snapshot(EXTRA_ROUND_DISPLAY_NUMBER, ClockTime::ZERO);
            s.round_kind = RoundKind::Extra;
            s.red.points = red;
            s
        };
        let mut won = eng();
        won.restore(extra([1, 1, 0, 0, 0]));
        assert_eq!(won.phase(), Phase::Finished);
        assert_eq!(won.outcome(), outcome(Side::Red, WinBy::ExtraRound));

        let mut level = eng();
        level.restore(extra([1, 0, 0, 0, 0]));
        assert_eq!(level.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
        assert_eq!(level.outcome(), None);
    }

    #[test]
    fn restored_first_technical_with_a_winner_is_finished() {
        // Ruling T6d.
        let mut s = snapshot(0, ClockTime::ZERO);
        s.round_kind = RoundKind::FirstTechnical;
        s.blue.points = [1, 0, 1, 0, 0];
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.phase(), Phase::Finished);
        assert_eq!(e.outcome(), outcome(Side::Blue, WinBy::FirstTechnical));
        assert_eq!(
            e.state().votes,
            Votes {
                red: 0,
                draw: 2,
                blue: 2
            }
        );
        assert!(!e.state().flags.main_timer_running);
        assert_eq!(run_for(&mut e, 10_000), vec![]);
    }

    #[test]
    fn restored_first_technical_with_one_vote_goes_on() {
        let mut s = snapshot(9, ClockTime::ZERO);
        s.round_kind = RoundKind::FirstTechnical;
        s.blue.points = [1, 0, 0, 0, 0];
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.outcome(), None);
    }

    #[test]
    fn a_board_nobody_scored_on_at_zero_is_not_concluded() {
        // Ruling T6e: with no votes on it the device has compared nothing yet.
        let mut e = one_round();
        let mut frame = e.state().clone();
        frame.timer = ClockTime::ZERO;
        e.restore(frame.clone());
        assert_eq!(e.phase(), Phase::Ready);
        assert_eq!(e.outcome(), None);
        assert_eq!(e.state(), &frame);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().timer, time(1, 0));
    }

    #[test]
    fn restored_pointless_tie_differs_from_a_blank_board() {
        // The same board at the end of a real round carries the four draw votes.
        let snapshot = tied().state().clone();
        let mut e = one_round();
        e.restore(snapshot);
        assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound));
    }

    #[test]
    fn restore_leaves_states_that_are_not_concluded_alone() {
        let paused_round = Phase::Paused {
            cause: PauseCause::Button,
            resume_to: Resume::Round,
        };

        // Time left in the last round.
        let mut e = eng();
        e.restore(snapshot(2, time(0, 1)));
        assert_eq!(e.phase(), paused_round);

        // Zero on the clock, but not the last round.
        let mut e = eng();
        e.restore(snapshot(1, ClockTime::ZERO));
        assert_eq!(e.phase(), Phase::Ready);

        // A break at zero, whatever the round.
        let mut s = snapshot(2, ClockTime::ZERO);
        s.flags.in_break = true;
        let mut e = eng();
        e.restore(s);
        assert_eq!(
            e.phase(),
            Phase::Paused {
                cause: PauseCause::Button,
                resume_to: Resume::Break
            }
        );

        // First technical always shows zero and is decided by presses, not by time.
        let mut s = snapshot(9, ClockTime::ZERO);
        s.round_kind = RoundKind::FirstTechnical;
        let mut e = eng();
        e.restore(s);
        assert_eq!(e.phase(), Phase::Ready);
        tk(&mut e, TkButton::Start);
        assert_eq!(e.phase(), Phase::Running);
        assert_eq!(e.state().round, 9);
        assert_eq!(e.state().timer, ClockTime::ZERO);

        // A tul-like board away from the result's stage is not concluded (ruling T7d).
        let mut e =
            Engine::new(BoutSetup::sparring(ROUND_PRESETS[5]).with_mode(Mode::Tul)).unwrap();
        e.restore(BoutState::blank(Mode::Tul));
        assert_eq!(e.phase(), Phase::Ready);
    }
}
