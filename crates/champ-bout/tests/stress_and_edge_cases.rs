//! Stress, fuzz-style, and extreme boundary tests for `champ-bout`:
//! - Extreme u8::MAX / 0 scoring, remarks, warnings in `derive`, `derive_tul`, `derive_team_match`,
//!   `Journal::protocol`, and `Journal::replay` (checking for i16/u8 overflow or panics).
//! - 5,000-step chaotic input marathon across all 5 modes (`Sparring`, `TeamSparring`, `Tul`,
//!   `TeamTul`, `TraditionalSparring`) on `Emulator` and `ManualDevice::take_over`.
//! - 10,000-record Journal replay & protocol performance and corruption rejection tests.

use std::time::{Duration, Instant};

use champ_bout::guesses::DEVICE_POINT_STORAGE;
use champ_bout::{
    derive, derive_team_match, derive_tul, BoutSetup, BoutState, ClockTime, DeviceEvent, Emulator,
    Input, Journal, JudgeButton, JudgeId, JudgingDevice, ManualDevice, Mode, PenaltyKind,
    RecordBody, ReplayError, Side, Ticks, TkButton, TulButton, UnixMillis, ROUND_PRESETS,
    TEAM_ROUND_PRESETS,
};

struct XorShift64(u64);
impl XorShift64 {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.next() as usize) % n
    }
}

/// 1. Extreme u8::MAX values must never overflow i16/u8 or panic in rules/protocol/replay.
#[test]
fn extreme_u8_max_states_never_panic_in_rules_or_protocol() {
    let modes = [
        (Mode::Sparring, BoutSetup::sparring(ROUND_PRESETS[0])),
        (
            Mode::TeamSparring,
            BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring),
        ),
        (
            Mode::Tul,
            BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul),
        ),
        (
            Mode::TeamTul,
            BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamTul),
        ),
        (
            Mode::TraditionalSparring,
            BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring),
        ),
    ];

    for (mode, setup) in modes {
        let mut journal = Journal::new();
        journal.record_setup(UnixMillis(1), setup.clone());

        let mut extreme = BoutState::blank(mode);
        extreme.timer = ClockTime {
            minutes: 255,
            seconds: 255,
        };
        extreme.round = 255;
        extreme.red.points = [255; 5];
        extreme.red.remarks = 255;
        extreme.red.warnings = 255;
        extreme.blue.points = [255; 5];
        extreme.blue.remarks = 255;
        extreme.blue.warnings = 255;
        extreme.votes.red = 255;
        extreme.votes.draw = 255;
        extreme.votes.blue = 255;

        journal.record_snapshot(UnixMillis(2), extreme.clone());

        let mut zeroed = BoutState::blank(mode);
        zeroed.timer = ClockTime::ZERO;
        zeroed.red.remarks = 255;
        zeroed.blue.warnings = 255;
        journal.record_snapshot(UnixMillis(3), zeroed.clone());

        let snapshots = journal.snapshots();
        let _ = derive(&setup, DEVICE_POINT_STORAGE, &snapshots);
        let _ = derive_tul(&setup, &snapshots);
        let _ = derive_team_match(&setup, DEVICE_POINT_STORAGE, &snapshots);
        let protocol = journal.protocol();
        assert!(!protocol.rows.is_empty());

        let replayed = Journal::replay(journal.records().to_vec())
            .expect("extreme journal must round-trip through replay");
        assert_eq!(replayed.records().len(), 3);
    }
}

/// 2. 5,000-step chaotic input marathon across all 5 modes on Emulator + ManualDevice::take_over.
#[test]
fn chaotic_emulator_and_manual_takeover_marathon_across_all_modes() {
    let mut rng = XorShift64(0x1234_5678_9ABC_DEF0);
    let setups = [
        BoutSetup::sparring(ROUND_PRESETS[0]),
        BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring),
        BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul),
        BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamTul),
        BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring),
    ];

    let tk_buttons = [
        TkButton::Start,
        TkButton::Pause,
        TkButton::Stop,
        TkButton::RoundAbort,
        TkButton::F1,
        TkButton::F2,
        TkButton::F3,
        TkButton::F4,
        TkButton::Doctor,
        TkButton::Equipment,
        TkButton::TechPause,
        TkButton::FirstTechnical,
    ];
    let tul_buttons = [TulButton::B1, TulButton::B2, TulButton::B3];

    for setup in setups {
        let mut emu = Emulator::new(setup.clone()).unwrap();
        let mut t = 0u64;
        emu.power_on(Ticks(t));

        let mut journal = Journal::new();
        journal.record_setup(UnixMillis(1), setup.clone());

        for step in 0..1_000u64 {
            t += 1 + (rng.next() % 500);
            let input = match rng.pick(4) {
                0 => Input::Timekeeper(tk_buttons[rng.pick(tk_buttons.len())]),
                1 => {
                    let judge = JudgeId::ALL[rng.pick(5)];
                    let side = if rng.pick(2) == 0 {
                        Side::Red
                    } else {
                        Side::Blue
                    };
                    let btn = match rng.pick(4) {
                        0 => JudgeButton::Point {
                            side,
                            value: (rng.pick(3) + 1) as u8,
                        },
                        1 => JudgeButton::Cancel { side, value: 1 },
                        2 => JudgeButton::Tul {
                            performer: side,
                            button: tul_buttons[rng.pick(3)],
                        },
                        _ => JudgeButton::TulCancel {
                            performer: side,
                            button: tul_buttons[rng.pick(3)],
                        },
                    };
                    Input::Judge { judge, button: btn }
                }
                2 => {
                    let side = if rng.pick(2) == 0 {
                        Side::Red
                    } else {
                        Side::Blue
                    };
                    let kind = if rng.pick(2) == 0 {
                        PenaltyKind::Remark
                    } else {
                        PenaltyKind::Warning
                    };
                    Input::Penalty {
                        side,
                        kind,
                        cancel: rng.pick(3) == 0,
                    }
                }
                _ => {
                    emu.advance(Ticks(t));
                    continue;
                }
            };
            let _ = emu.press(input, Ticks(t));
            emu.advance(Ticks(t + 10));

            while let Some(ev) = emu.poll() {
                match ev {
                    DeviceEvent::State(s) => {
                        journal.record_snapshot(UnixMillis(t as i64 + 10), s);
                    }
                    DeviceEvent::Sound(c) => {
                        journal.record_sound(UnixMillis(t as i64 + 10), c);
                    }
                    DeviceEvent::Link(l) => {
                        journal.record_link(UnixMillis(t as i64 + 10), l);
                    }
                    DeviceEvent::Raw(r) => {
                        journal.record_device_raw(UnixMillis(t as i64 + 10), r);
                    }
                }
            }

            // Mid-marathon, verify hot takeover into ManualDevice succeeds and handles presses.
            if step == 500 {
                if let Some(res) = ManualDevice::take_over(&journal) {
                    let mut manual = res.expect("manual takeover must succeed");
                    let _ = manual.act(
                        champ_bout::ManualAction::Press(Input::Timekeeper(TkButton::Pause)),
                        Ticks(t + 1),
                    );
                    let _ = manual.act(
                        champ_bout::ManualAction::Press(Input::Judge {
                            judge: JudgeId::ALL[0],
                            button: JudgeButton::Point {
                                side: Side::Red,
                                value: 1,
                            },
                        }),
                        Ticks(t + 2),
                    );
                }
            }
        }

        // Every chaotic journal must pass strict replay & protocol generation!
        let replayed = Journal::replay(journal.records().to_vec())
            .expect("chaotic emulator journal must pass replay");
        let _ = replayed.protocol();
        let _ = replayed.derived();
        let _ = replayed.derived_tul();
        let _ = replayed.derived_team_match();
    }
}

/// 3. Large journal (10,000 snapshots) performance + strict corruption detection in `Journal::replay`.
#[test]
fn large_journal_replay_performance_and_corruption_rejection() {
    let setup = BoutSetup::sparring(ROUND_PRESETS[0]);
    let mut journal = Journal::new();
    journal.record_setup(UnixMillis(1), setup);

    let mut st = BoutState::blank(Mode::Sparring);
    st.round = 1;
    for i in 1u64..=10_000 {
        st.timer = ClockTime::from_seconds((i % 120) as u16);
        if i % 10 == 0 {
            st.red.points[0] = st.red.points[0].wrapping_add(1) % 200;
        }
        journal.record_snapshot(UnixMillis(i as i64 * 100), st.clone());
    }

    let started = Instant::now();
    let records = journal.records().to_vec();
    let replayed = Journal::replay(records.clone()).expect("10k journal replay must pass");
    let protocol = replayed.protocol();
    assert!(protocol.rows.len() >= 1_000);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "10k journal replay + protocol too slow: {:?}",
        started.elapsed()
    );

    // Corruption A: seq gap
    let mut gapped = records[..5].to_vec();
    gapped[3].seq = 99;
    assert!(matches!(
        Journal::replay(gapped),
        Err(ReplayError::SeqGap {
            expected: 4,
            found: 99
        })
    ));

    // Corruption B: snapshot before setup
    let mut no_setup = records[1..5].to_vec();
    for (idx, r) in no_setup.iter_mut().enumerate() {
        r.seq = idx as u64 + 1;
    }
    assert!(matches!(
        Journal::replay(no_setup),
        Err(ReplayError::SnapshotBeforeSetup { seq: 1 })
    ));

    // Corruption C: tampered snapshot points without matching diff
    let mut tampered = records[..5].to_vec();
    if let RecordBody::Snapshot { ref mut state, .. } = tampered[2].body {
        state.red.points[0] = state.red.points[0].wrapping_add(50);
    }
    assert!(matches!(
        Journal::replay(tampered),
        Err(ReplayError::DiffMismatch { seq: 3 })
    ));
}

/// 4. Huge forward wall-clock jump (+10 years!) must finish in milliseconds instead of hanging
///    the mat worker thread in an unbounded tick loop.
#[test]
fn huge_wall_clock_jump_does_not_hang_engine_advance() {
    let setup = BoutSetup::sparring(ROUND_PRESETS[0]);
    let mut emu = Emulator::new(setup).unwrap();
    emu.power_on(Ticks(0));

    let started = Instant::now();
    // 10 years in 100 Hz ticks = ~31.5 billion ticks!
    let ten_years_ticks = Ticks(10 * 365 * 24 * 3600 * 100);
    // Quiescent jump (Ready state)
    emu.advance(ten_years_ticks);
    // Active jump (Running round)
    emu.press(Input::Timekeeper(TkButton::Start), ten_years_ticks);
    emu.advance(Ticks(ten_years_ticks.0 + 10 * 365 * 24 * 3600 * 100));

    assert!(
        started.elapsed() < Duration::from_secs(2),
        "Engine::advance hung on huge wall-clock jump: {:?}",
        started.elapsed()
    );
}
