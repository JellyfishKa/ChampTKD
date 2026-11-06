use champ_bout::*;
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::select;

fn any_side() -> impl Strategy<Value = Side> {
    select(Side::BOTH.to_vec())
}

fn any_tk_button() -> impl Strategy<Value = TkButton> {
    select(vec![
        TkButton::Start,
        TkButton::Stop,
        TkButton::Pause,
        TkButton::RoundAbort,
        TkButton::TechPause,
        TkButton::Equipment,
        TkButton::Doctor,
        TkButton::FirstTechnical,
        TkButton::F1,
        TkButton::F2,
        TkButton::F3,
        TkButton::F4,
    ])
}

fn any_tul_button() -> impl Strategy<Value = TulButton> {
    select(vec![TulButton::B1, TulButton::B2, TulButton::B3])
}

/// The + and − panel buttons.
fn any_penalty_input() -> impl Strategy<Value = Input> {
    let kind = select(vec![PenaltyKind::Remark, PenaltyKind::Warning]);
    (any_side(), kind, any::<bool>()).prop_map(|(side, kind, cancel)| Input::Penalty {
        side,
        kind,
        cancel,
    })
}

/// Judge presses, including out-of-range values so `BadValue` paths are exercised.
fn any_judge_input() -> impl Strategy<Value = Input> {
    let button = prop_oneof![
        (any_side(), 0u8..=4).prop_map(|(side, value)| JudgeButton::Point { side, value }),
        (any_side(), 0u8..=4).prop_map(|(side, value)| JudgeButton::Cancel { side, value }),
        (any_side(), any_tul_button())
            .prop_map(|(performer, button)| JudgeButton::Tul { performer, button }),
        (any_side(), any_tul_button())
            .prop_map(|(performer, button)| JudgeButton::TulCancel { performer, button }),
    ];
    (select(JudgeId::ALL.to_vec()), button)
        .prop_map(|(judge, button)| Input::Judge { judge, button })
}

fn any_operator_input() -> impl Strategy<Value = OperatorInput> {
    let kind = select(vec![
        RuleTimerKind::NoShow,
        RuleTimerKind::CoachReplacement,
        RuleTimerKind::Medical,
        RuleTimerKind::Equipment,
    ]);
    prop_oneof![
        (kind, any_side()).prop_map(|(kind, side)| OperatorInput::RuleTimer { kind, side }),
        any_side().prop_map(|side| OperatorInput::DisqualifyFighter { side }),
    ]
}

fn any_input() -> impl Strategy<Value = Input> {
    prop_oneof![
        any_judge_input(),
        any_penalty_input(),
        any_tk_button().prop_map(Input::Timekeeper),
        any_operator_input().prop_map(Input::Operator),
    ]
}

/// `any_input()` without the setup keys `F1`-`F4`.
fn any_bout_input() -> impl Strategy<Value = Input> {
    let timekeeper = select(vec![
        TkButton::Start,
        TkButton::Stop,
        TkButton::Pause,
        TkButton::RoundAbort,
        TkButton::TechPause,
        TkButton::Equipment,
        TkButton::Doctor,
        TkButton::FirstTechnical,
    ]);
    prop_oneof![
        any_judge_input(),
        any_penalty_input(),
        timekeeper.prop_map(Input::Timekeeper),
        any_operator_input().prop_map(Input::Operator),
    ]
}

fn small_ticks() -> impl Strategy<Value = u64> {
    1u64..=300
}

fn sparring() -> Engine {
    Engine::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap()
}

/// Short enough that a run of steps crosses breaks and the end of the bout.
fn short_bout() -> Engine {
    let mut setup = BoutSetup::sparring(RoundPreset {
        seconds: 3,
        rounds: 2,
    });
    setup.break_seconds = 2;
    Engine::new(setup).unwrap()
}

fn short_team_match() -> Engine {
    let mut setup = BoutSetup::sparring(RoundPreset {
        seconds: 3,
        rounds: TEAM_FIGHTS,
    })
    .with_mode(Mode::TeamSparring);
    setup.break_seconds = 2;
    Engine::new(setup).unwrap()
}

fn step_to(e: &Engine, dt: u64) -> Ticks {
    Ticks(e.now().0 + dt)
}

fn assert_flags_match_phase(e: &Engine) -> Result<(), TestCaseError> {
    let flags = e.state().flags;
    prop_assert_eq!(
        flags.main_timer_running,
        matches!(e.phase(), Phase::Running | Phase::Break)
    );
    let extra_phase = matches!(
        e.phase(),
        Phase::Paused {
            cause: PauseCause::Extra(_),
            ..
        }
    );
    prop_assert_eq!(flags.extra_timer_running, extra_phase);
    prop_assert_eq!(e.extra_timer().is_some(), extra_phase);
    Ok(())
}

proptest! {
    #[test]
    fn timer_never_increases_while_running(seq in vec((any_tk_button(), small_ticks()), 0..40)) {
        let mut e = sparring();
        for (button, dt) in seq {
            e.apply(Input::Timekeeper(button));
            let (phase, timer) = (e.phase(), e.state().timer);
            e.advance(step_to(&e, dt));
            // Traditional sparring counts up from Task 8 on (ruling T3e).
            if e.state().mode != Mode::TraditionalSparring
                && phase == Phase::Running
                && e.phase() == Phase::Running
            {
                prop_assert!(e.state().timer <= timer);
            }
        }
    }

    #[test]
    fn timer_never_changes_while_paused(seq in vec((any_tk_button(), small_ticks()), 0..40)) {
        let mut e = sparring();
        for (button, dt) in seq {
            e.apply(Input::Timekeeper(button));
            let (phase, timer) = (e.phase(), e.state().timer);
            e.advance(step_to(&e, dt));
            if matches!(phase, Phase::Paused { .. }) && matches!(e.phase(), Phase::Paused { .. }) {
                prop_assert_eq!(e.state().timer, timer);
            }
        }
    }

    #[test]
    fn flags_follow_the_phase_and_apply_reports_once(
        seq in vec((any_bout_input(), small_ticks()), 0..60)
    ) {
        for mut e in [short_bout(), short_team_match()] {
            for (input, dt) in &seq {
                let before = e.state().clone();
                let out = e.apply(input.clone());
                let changes = out.iter().filter(|o| matches!(o, Output::StateChanged(_))).count();
                prop_assert_eq!(changes, usize::from(*e.state() != before));
                assert_flags_match_phase(&e)?;
                e.advance(step_to(&e, *dt));
                assert_flags_match_phase(&e)?;
            }
        }
    }

    #[test]
    fn setup_stays_valid_after_any_input(seq in vec(any_input(), 0..60)) {
        let mut e = sparring();
        for input in seq {
            e.apply(input);
            prop_assert_eq!(e.setup().validate(), Ok(()));
            prop_assert_eq!(e.state().mode, e.setup().mode);
        }
    }
}

/// The operator's way through any bout: `Start` wherever it is due, also to clear a bout stopped
/// with no result, judges pressing in first technical, `Stop` where a decided loss has no clock left
/// to run out.
fn drive_to_the_end(e: &mut Engine) -> bool {
    for _ in 0..30 {
        if e.phase() == Phase::Finished && e.outcome().is_some() {
            return true;
        }
        e.advance(step_to(e, 7_000));
        let start_due = match e.phase() {
            Phase::Running => false,
            Phase::Finished => e.outcome().is_none(),
            _ => true,
        };
        if start_due {
            e.apply(Input::Timekeeper(TkButton::Start));
        }
        if e.phase() == Phase::Running && e.state().round_kind == RoundKind::FirstTechnical {
            if e.outcome().is_some() {
                e.apply(Input::Timekeeper(TkButton::Stop));
                continue;
            }
            // Three judges: one card may hold a lead too large to overtake here.
            for judge in [1, 2, 3] {
                e.apply(Input::Judge {
                    judge: JudgeId::new(judge).unwrap(),
                    button: JudgeButton::Point {
                        side: Side::Red,
                        value: 1,
                    },
                });
            }
        }
    }
    e.phase() == Phase::Finished && e.outcome().is_some()
}

proptest! {
    #[test]
    fn bout_always_terminates(seq in vec(any_bout_input(), 0..60)) {
        let setups = [
            BoutSetup::sparring(ROUND_PRESETS[5]),
            BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring),
        ];
        for setup in setups {
            let mut e = Engine::new(setup).unwrap();
            for input in &seq {
                e.apply(input.clone());
                e.advance(step_to(&e, 50));
            }
            prop_assert!(drive_to_the_end(&mut e));
        }
    }
}

fn tul_values_in_range(state: &BoutState) -> bool {
    [&state.red, &state.blue]
        .iter()
        .all(|side| side.points.iter().all(|p| *p <= TUL_START_TENTHS))
}

proptest! {
    #[test]
    fn tul_values_stay_in_range(seq in vec(any_bout_input(), 0..200)) {
        for mode in [Mode::Tul, Mode::TeamTul, Mode::TraditionalSparring] {
            let setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(mode).with_tuls(1);

            let mut e = Engine::new(setup.clone()).unwrap();
            for input in &seq {
                let mut outputs = e.apply(input.clone());
                outputs.extend(e.advance(step_to(&e, 50)));
                prop_assert!(tul_values_in_range(e.state()));
                assert_flags_match_phase(&e)?;
                for output in outputs {
                    if let Output::StateChanged(state) = output {
                        prop_assert!(tul_values_in_range(&state));
                    }
                }
            }

            let mut e = Engine::new(setup).unwrap();
            for input in seq.iter().filter(|i| !matches!(i, Input::Operator(_))) {
                e.apply(input.clone());
                e.advance(step_to(&e, 50));
                if let Some(outcome) = e.outcome() {
                    prop_assert_eq!(outcome.by, WinBy::Votes);
                }
            }
        }
    }
}

fn any_rule_set() -> impl Strategy<Value = RuleSet> {
    select(vec![
        RuleSet::Standard,
        RuleSet::FullLight,
        RuleSet::LightLow,
    ])
}

fn collect_states(outputs: Vec<Output>, states: &mut Vec<BoutState>) {
    states.extend(outputs.into_iter().filter_map(|output| match output {
        Output::StateChanged(state) => Some(state),
        _ => None,
    }));
}

/// `derive` reads the snapshots only, and must land where the engine stands.
fn assert_derive_agrees(e: &Engine, states: &[BoutState]) -> Result<(), TestCaseError> {
    let derived = derive(e.setup(), DevicePointStorage::Raw, states);
    prop_assert_eq!(derived.votes, e.state().votes);
    if let Some(outcome) = e.outcome() {
        prop_assert_eq!(derived.verdict, Verdict::Winner(outcome));
    }
    Ok(())
}

proptest! {
    #[test]
    fn derive_agrees_with_engine(seq in vec(any_bout_input(), 0..80), rules in any_rule_set()) {
        let setup = BoutSetup::sparring(ROUND_PRESETS[3]).with_rules(rules);
        let mut e = Engine::new(setup).unwrap();
        let mut states = Vec::new();
        for input in seq.into_iter().filter(|i| !matches!(i, Input::Operator(_))) {
            collect_states(e.apply(input), &mut states);
            assert_derive_agrees(&e, &states)?;
        }
    }

    /// The same with the clock running, so that rounds end and extra time is reached.
    #[test]
    fn derive_agrees_with_engine_as_time_passes(
        seq in vec((any_bout_input(), small_ticks()), 0..80),
        rules in any_rule_set(),
        rounds in 1u8..=2,
    ) {
        let mut setup = BoutSetup::sparring(RoundPreset { seconds: 3, rounds }).with_rules(rules);
        setup.break_seconds = 2;
        let mut e = Engine::new(setup).unwrap();
        let mut states = Vec::new();
        for (input, dt) in seq {
            if !matches!(input, Input::Operator(_)) {
                collect_states(e.apply(input), &mut states);
                assert_derive_agrees(&e, &states)?;
            }
            collect_states(e.advance(step_to(&e, dt)), &mut states);
            assert_derive_agrees(&e, &states)?;
        }
    }
}

proptest! {
    /// With the operator's disqualifications too: their votes show only as a jump in the tally.
    #[test]
    fn derive_team_match_agrees_with_engine(seq in vec((any_bout_input(), small_ticks()), 0..80)) {
        let mut e = short_team_match();
        let mut states = vec![e.state().clone()];
        for (input, dt) in seq {
            collect_states(e.apply(input), &mut states);
            let derived = derive_team_match(e.setup(), DevicePointStorage::Raw, &states);
            prop_assert_eq!(Some(derived.tally), e.state().team);
            prop_assert_eq!(derived.winner, e.outcome().map(|o| o.winner));
            collect_states(e.advance(step_to(&e, dt)), &mut states);
            let derived = derive_team_match(e.setup(), DevicePointStorage::Raw, &states);
            prop_assert_eq!(Some(derived.tally), e.state().team);
            prop_assert_eq!(derived.winner, e.outcome().map(|o| o.winner));
        }
    }
}

proptest! {
    /// 06-team: the judge-5 cell of each side shows the match tally at every moment.
    #[test]
    fn the_fifth_cell_shows_the_tally(seq in vec((any_bout_input(), small_ticks()), 0..80)) {
        let mut e = short_team_match();
        for (input, dt) in seq {
            let mut outputs = e.apply(input);
            outputs.extend(e.advance(step_to(&e, dt)));
            let mut states = vec![e.state().clone()];
            collect_states(outputs, &mut states);
            for state in states {
                let tally = state.team.unwrap();
                prop_assert_eq!(state.red.points[4], tally.red);
                prop_assert_eq!(state.blue.points[4], tally.blue);
            }
        }
    }
}

fn points_in_range(state: &BoutState) -> bool {
    [&state.red, &state.blue]
        .iter()
        .all(|side| side.points.iter().all(|p| *p <= MAX_POINTS))
}

proptest! {
    #[test]
    fn points_never_negative_and_never_above_cap(seq in vec(any_input(), 0..200)) {
        let mut e = sparring();
        for input in seq {
            let mut outputs = e.apply(input);
            outputs.extend(e.advance(step_to(&e, 50)));
            // F2 can leave the sparring modes; the run stops checking there.
            if e.state().mode.is_tul_like() {
                break;
            }
            prop_assert!(points_in_range(e.state()));
            for output in outputs {
                if let Output::StateChanged(state) = output {
                    prop_assert!(points_in_range(&state));
                }
            }
        }
    }
}

fn any_side_state() -> impl Strategy<Value = SideState> {
    (prop::array::uniform5(any::<u8>()), any::<u8>(), any::<u8>()).prop_map(
        |(points, remarks, warnings)| SideState {
            points,
            remarks,
            warnings,
        },
    )
}

fn any_state() -> impl Strategy<Value = BoutState> {
    let mode = select(vec![
        Mode::Sparring,
        Mode::Tul,
        Mode::TeamTul,
        Mode::TraditionalSparring,
        Mode::TeamSparring,
    ]);
    let kind = select(vec![
        RoundKind::Regular,
        RoundKind::Extra,
        RoundKind::FirstTechnical,
    ]);
    let head = (
        mode,
        (any::<u8>(), any::<u8>()),
        any_side_state(),
        any_side_state(),
        any::<u8>(),
        kind,
    );
    let tail = (
        (any::<u8>(), any::<u8>(), any::<u8>()),
        (any::<bool>(), any::<bool>(), any::<bool>()),
        prop::option::of((any::<u8>(), any::<u8>(), any::<u8>())),
    );
    (head, tail).prop_map(
        |((mode, (minutes, seconds), red, blue, round, round_kind), (votes, flags, team))| {
            BoutState {
                mode,
                timer: ClockTime { minutes, seconds },
                red,
                blue,
                round,
                round_kind,
                votes: Votes {
                    red: votes.0,
                    draw: votes.1,
                    blue: votes.2,
                },
                flags: Flags {
                    in_break: flags.0,
                    main_timer_running: flags.1,
                    extra_timer_running: flags.2,
                },
                team: team.map(|(red, blue, draws)| TeamTally { red, blue, draws }),
            }
        },
    )
}

proptest! {
    #[test]
    fn apply_diff_reproduces_next(a in any_state(), b in any_state()) {
        prop_assert_eq!(apply(&a, &diff(&a, &b)), b);
    }

    #[test]
    fn diff_is_empty_iff_equal(a in any_state(), b in any_state()) {
        prop_assert_eq!(diff(&a, &b).is_empty(), a == b);
    }

    #[test]
    fn diff_of_near_equal_states_applies(a in any_state(), p in any::<u8>(), t in any::<u8>()) {
        let mut b = a.clone();
        b.red.points[1] = p;
        b.timer.seconds = t;
        prop_assert_eq!(apply(&a, &diff(&a, &b)), b);
    }

    #[test]
    fn replay_reproduces_final_state(states in vec(any_state(), 1..30)) {
        let mode = states[0].mode;
        let mut journal = Journal::new();
        journal.record_setup(
            UnixMillis(0),
            BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(mode),
        );
        for (i, state) in states.iter().enumerate() {
            journal.record_snapshot(UnixMillis(i as i64 + 1), state.clone());
        }
        let replayed = Journal::replay(journal.records().to_vec()).unwrap();
        prop_assert_eq!(replayed.last_state(), states.last());
        // The stored diffs alone rebuild the final state from the blank board.
        let mut rebuilt = BoutState::blank(mode);
        for record in replayed.records() {
            if let RecordBody::Snapshot { diff, .. } = &record.body {
                rebuilt = apply(&rebuilt, diff);
            }
        }
        prop_assert_eq!(&rebuilt, states.last().unwrap());
    }
}
