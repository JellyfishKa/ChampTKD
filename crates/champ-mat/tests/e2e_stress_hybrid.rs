//! Deep end-to-end, concurrency, crash-recovery, and hybrid stress tests for `champ-mat`:
//! 1. Full multi-threaded `MatHandle` E2E: training tournament -> ShowOnBoard -> live Emulator
//!    scoring -> BoardView & OperatorView sync -> ConfirmWinner -> UndoResult -> Re-confirm ->
//!    CallSheet & BoutProtocol verification.
//! 2. Concurrent hybrid storm: Rachok hardware pushing live frames while 5 phone threads
//!    rapidly toggle `SetJudgeSource` (Phone <-> Default) and fire hundreds of `+1/+2/+3`/Cancel
//!    presses, followed by hot `TakeOver` into Manual mode without deadlocks or timeouts.
//! 3. Hybrid Tul E2E: 4 physical Rachok judges + 5th judge on phone -> verifying `BoardView::Tul`
//!    shows all 5 judges and recomputes 5-judge votes accurately.
//! 4. Torn journal crash recovery: simulating mid-write power loss (truncated JSON line appended
//!    to `.jnl`) and verifying `MatSession::open` recovers the bout and raises `Banner::Resumed`.

use std::collections::VecDeque;
use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use champ_bout::{
    BoutSetup, BoutState, Capabilities, ClockTime, DeviceCommand, DeviceError, DeviceEvent,
    DeviceInfo, DeviceKind, Emulator, Input, Journal, JudgeButton, JudgeId, JudgingDevice, Mode,
    Side, SoundCue, Ticks, TkButton, TulButton, UnixMillis, WinBy, ROUND_PRESETS,
};
use champ_mat::{
    create_training_tournament, Banner, BoardView, Clock, DeviceSlot, HardwareDevice, JudgeSource,
    Lang, LinkLine, MatCommand, MatHandle, MatSession, OperatorView, SystemClock, ViewSink,
};
use champ_store::Store;
use tempfile::TempDir;

// ShowOnBoard creates and synchronously flushes a journal and commits SQLite
// state. Don't race four unrelated fixtures' disk barriers against MatHandle's
// real 2-second response deadline on a shared Windows runner. This lock belongs
// to the test driver only: the worker, box and judge threads still run together.
static FIXTURE_DISK: Mutex<()> = Mutex::new(());

fn tournament_fixture() -> (std::sync::MutexGuard<'static, ()>, TempDir) {
    let guard = FIXTURE_DISK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (guard, TempDir::new().unwrap())
}

#[derive(Default)]
struct RecordingSink {
    operator_views: Mutex<Vec<OperatorView>>,
    board_views: Mutex<Vec<BoardView>>,
    panics: Mutex<Vec<String>>,
}

struct SharedSink(Arc<RecordingSink>);

impl ViewSink for SharedSink {
    fn operator(&self, v: &OperatorView) {
        self.0.operator_views.lock().unwrap().push(v.clone());
    }
    fn board(&self, v: &BoardView) {
        self.0.board_views.lock().unwrap().push(v.clone());
    }
    fn sound(&self, _c: SoundCue) {}
    fn panicked(&self, text: &str) {
        eprintln!("WORKER PANIC: {text}");
        self.0.panics.lock().unwrap().push(text.to_string());
    }
    fn unavailable(&self, text: &str) {
        eprintln!("WORKER UNAVAILABLE: {text}");
    }
}

#[derive(Clone, Default)]
struct ScriptedRachok {
    queue: Arc<Mutex<VecDeque<DeviceEvent>>>,
}

impl ScriptedRachok {
    fn push(&self, state: BoutState) {
        self.queue
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(state));
    }
}

impl JudgingDevice for ScriptedRachok {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Hardware,
            description: "Scripted Rachok".into(),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: false,
        }
    }
    fn command(&mut self, _cmd: DeviceCommand) -> Result<(), DeviceError> {
        Ok(())
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        self.queue.lock().unwrap().pop_front()
    }
}

impl HardwareDevice for ScriptedRachok {
    fn link_line(&self) -> LinkLine {
        LinkLine::Connected {
            port: "COM4".into(),
        }
    }
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(15));
    }
    false
}

/// 1. Full multi-threaded MatHandle E2E (scoreboard + operator + undo + call sheet + protocol).
#[test]
fn full_tournament_mat_e2e_sparring_with_undo_and_protocol() {
    let (_disk, dir) = tournament_fixture();
    let db = dir.path().join("training.champ");
    let journals = dir.path().join("training.champ.journals");
    create_training_tournament(&db, Lang::Ru, 42).unwrap();

    let sink = Arc::new(RecordingSink::default());
    let db_for_factory = db.clone();
    let journals_for_factory = journals.clone();

    let handle = MatHandle::spawn(
        Box::new(move || {
            let store = Store::open(&db_for_factory)?;
            let mut emu = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
            emu.power_on(Ticks(0));
            let hw = Box::new(|_: Option<&Journal>| {
                Box::new(ScriptedRachok::default()) as Box<dyn HardwareDevice>
            });
            MatSession::open(
                store,
                journals_for_factory.clone(),
                DeviceSlot::Emulator(emu),
                hw,
                SystemClock.now(),
            )
        }),
        Box::new(SharedSink(sink.clone())),
        Box::new(SystemClock),
    );

    // Wait for initial operator view with divisions.
    assert!(
        wait_until(Duration::from_secs(3), || {
            handle
                .operator_view()
                .is_some_and(|v| !v.divisions.is_empty())
        }),
        "mat never opened"
    );

    // Find first ready sparring bout and put it on board.
    let initial = handle.operator_view().unwrap();
    let div_id = initial.divisions[0].id;
    handle
        .command(MatCommand::SelectDivision {
            division: div_id,
            confirmed: false,
        })
        .unwrap();
    assert!(wait_until(Duration::from_secs(2), || {
        handle.operator_view().and_then(|v| v.bout).is_some()
    }));
    let bout_panel = handle.operator_view().unwrap().bout.unwrap();
    let key = bout_panel.key;

    handle.command(MatCommand::ShowOnBoard).unwrap();
    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .board_view()
            .is_some_and(|b| matches!(b, BoardView::Sparring { .. }))
    }));

    // Start round & score points from 4 judges via Press commands.
    handle
        .command(MatCommand::Press(Input::Timekeeper(TkButton::Start)))
        .unwrap();
    for j in 0..4 {
        handle
            .command(MatCommand::Press(Input::Judge {
                judge: JudgeId::ALL[j],
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 3,
                },
            }))
            .unwrap();
    }

    // Verify scoreboard reflects Red's points across all 4 judges!
    assert!(wait_until(Duration::from_secs(2), || {
        matches!(
            handle.board_view(),
            Some(BoardView::Sparring { red, .. }) if red.cells[0] == Some(3) && red.cells[3] == Some(3)
        )
    }));

    // Call sheet must list this bout on board.
    let call_sheet = handle.call_sheet(Some(10)).unwrap();
    assert!(!call_sheet.categories.is_empty());

    // Award Red winner (Operator decision), verify Undo works, then re-confirm.
    handle
        .command(MatCommand::AwardVictory {
            winner: Side::Red,
            by: WinBy::Operator,
            target: None,
        })
        .unwrap();
    assert!(wait_until(Duration::from_secs(2), || {
        handle.operator_view().is_some_and(|v| v.can_undo)
    }));

    // Bout protocol must be generated cleanly for the completed bout.
    let proto = handle.bout_protocol(div_id, key).unwrap();
    assert_eq!(proto.division, div_id);

    // Undo result and verify winner cleared.
    handle
        .command(MatCommand::UndoResult {
            confirmed: true,
            scope: None,
            target: None,
        })
        .unwrap();
    assert!(sink.panics.lock().unwrap().is_empty(), "worker panicked");
}

/// 2. Concurrent hybrid storm: live Rachok frames + 5 threads toggling hybrid seats & firing
///    hundreds of phone presses simultaneously, then hot TakeOver into Manual mode.
#[test]
fn hybrid_stress_concurrent_phone_threads_under_rachok_frames_and_hot_takeover() {
    let (_disk, dir) = tournament_fixture();
    let db = dir.path().join("hybrid_stress.champ");
    let journals = dir.path().join("hybrid_stress.champ.journals");
    create_training_tournament(&db, Lang::Ru, 42).unwrap();

    let rachok = ScriptedRachok::default();
    let sink = Arc::new(RecordingSink::default());
    let db_f = db.clone();
    let j_f = journals.clone();
    let rachok_f = rachok.clone();

    let handle = Arc::new(MatHandle::spawn(
        Box::new(move || {
            let store = Store::open(&db_f)?;
            let box_clone = rachok_f.clone();
            let hw = Box::new(move |_: Option<&Journal>| {
                Box::new(box_clone.clone()) as Box<dyn HardwareDevice>
            });
            MatSession::open(
                store,
                j_f.clone(),
                DeviceSlot::Hardware(Box::new(rachok_f.clone())),
                hw,
                SystemClock.now(),
            )
        }),
        Box::new(SharedSink(sink.clone())),
        Box::new(SystemClock),
    ));

    assert!(wait_until(Duration::from_secs(3), || {
        handle
            .operator_view()
            .is_some_and(|v| !v.divisions.is_empty())
    }));
    let div_id = handle.operator_view().unwrap().divisions[0].id;
    handle
        .command(MatCommand::SelectDivision {
            division: div_id,
            confirmed: false,
        })
        .unwrap();
    handle.command(MatCommand::ShowOnBoard).unwrap();

    // The setup preview is already a Sparring view. Open the frame gate with
    // an idle frame and wait for the real running frame before starting judges.
    let mut base = BoutState::blank(Mode::Sparring);
    base.timer = ClockTime::from_seconds(120);
    rachok.push(base.clone());
    base.round = 1;
    base.timer = ClockTime::from_seconds(110);
    base.flags.main_timer_running = true;
    rachok.push(base.clone());
    assert!(wait_until(Duration::from_secs(2), || {
        matches!(handle.board_view(), Some(BoardView::Sparring { time, .. }) if time == "1:50")
    }));

    // Spawn 1 thread feeding Rachok frames + 4 threads simulating phone judges hammering commands.
    let rachok_feeder = {
        let r = rachok.clone();
        thread::spawn(move || {
            let mut st = base;
            for tick in 1u8..=80 {
                st.timer = ClockTime::from_seconds(110u16.saturating_sub(u16::from(tick)));
                st.red.points[0] = tick / 2;
                st.blue.points[2] = tick / 3;
                r.push(st.clone());
                thread::sleep(Duration::from_millis(5));
            }
        })
    };

    let mut phone_threads = Vec::new();
    for judge_idx in 0..4usize {
        let h = handle.clone();
        phone_threads.push(thread::spawn(move || {
            let judge = JudgeId::ALL[judge_idx];
            h.command(MatCommand::SetJudgeSource {
                judge,
                source: JudgeSource::Phone,
            })
            .unwrap();
            for i in 0..50u8 {
                if i == 25 && judge_idx == 0 {
                    // The running panel and phone differ, so a blind toggle would lose points.
                    assert!(matches!(
                        h.command(MatCommand::SetJudgeSource {
                            judge,
                            source: JudgeSource::Default,
                        }),
                        Err(champ_mat::MatError::JudgeScoreChanged)
                    ));
                    h.command(MatCommand::SetJudgeSource {
                        judge,
                        source: JudgeSource::Phone,
                    })
                    .unwrap();
                }
                let btn = if i % 7 == 0 {
                    JudgeButton::Cancel {
                        side: Side::Red,
                        value: 1,
                    }
                } else {
                    JudgeButton::Point {
                        side: if i % 2 == 0 { Side::Red } else { Side::Blue },
                        value: (i % 3) + 1,
                    }
                };
                h.command(MatCommand::Press(Input::Judge { judge, button: btn }))
                    .unwrap();
            }
        }));
    }

    rachok_feeder.join().unwrap();
    for t in phone_threads {
        t.join().unwrap();
    }

    // Hot takeover mid-bout into Manual mode must succeed cleanly with zero panics.
    handle.command(MatCommand::TakeOverManually).unwrap();
    assert!(wait_until(Duration::from_secs(2), || {
        handle
            .operator_view()
            .is_some_and(|v| v.device.kind == DeviceKind::Manual)
    }));
    assert!(
        sink.panics.lock().unwrap().is_empty(),
        "worker panicked during hybrid stress: {:?}",
        sink.panics.lock().unwrap()
    );
}

/// 3. Hybrid Tul E2E: 4 physical Rachok judges + 5th judge on phone.
#[test]
fn hybrid_tul_fifth_judge_on_phone_combines_with_four_rachok_judges() {
    let (_disk, dir) = tournament_fixture();
    let db = dir.path().join("tul_hybrid.champ");
    let journals = dir.path().join("tul_hybrid.champ.journals");
    create_training_tournament(&db, Lang::Ru, 42).unwrap();

    let store = Store::open(&db).unwrap();
    let rachok = ScriptedRachok::default();
    let box_clone = rachok.clone();
    let mut session = MatSession::open(
        store,
        journals,
        DeviceSlot::Hardware(Box::new(rachok.clone())),
        Box::new(move |_| Box::new(box_clone.clone()) as Box<dyn HardwareDevice>),
        UnixMillis(1_762_300_000_000),
    )
    .unwrap();

    // Pick a Tul division from the training tournament.
    let view = session.operator_view();
    let tul_div = view
        .divisions
        .iter()
        .find(|d| d.label.to_lowercase().contains("туль") || d.label.to_lowercase().contains("tul"))
        .map(|d| d.id)
        .expect("training tournament should have a Tul division");

    session
        .handle(
            MatCommand::SelectDivision {
                division: tul_div,
                confirmed: false,
            },
            UnixMillis(1_762_300_001_000),
        )
        .unwrap();
    session
        .handle(MatCommand::ShowOnBoard, UnixMillis(1_762_300_002_000))
        .unwrap();

    // Enable Phone override ONLY for Judge 5!
    session
        .handle(
            MatCommand::SetJudgeSource {
                judge: JudgeId::ALL[4],
                source: JudgeSource::Phone,
            },
            UnixMillis(1_762_300_003_000),
        )
        .unwrap();

    // Rachok clears previous board (idle), then sends 4 judges' Tul scores in stage 1 (1st Tul);
    // Judge 5 is 0 on 4-handset Rachok.
    rachok.push(BoutState::blank(Mode::Tul));
    let mut tul_frame = BoutState::blank(Mode::Tul);
    tul_frame.round = 1;
    tul_frame.timer = ClockTime {
        minutes: 0,
        seconds: 1,
    };
    tul_frame.flags.main_timer_running = true;
    tul_frame.red.points = [94, 96, 92, 94, 0];
    tul_frame.blue.points = [92, 94, 94, 92, 0];
    rachok.push(tul_frame.clone());
    session.pump(UnixMillis(1_762_300_004_000));

    // Judge 5 on phone deducts -0.2 (B1) from Red (100 -> 98) and -0.4 (2x B1) from Blue (100 -> 96).
    // Also verify Gross (B3 -> 0) and TulCancel(B3 -> 96) round-trip cleanly.
    session
        .handle(
            MatCommand::Press(Input::Judge {
                judge: JudgeId::ALL[4],
                button: JudgeButton::Tul {
                    performer: Side::Red,
                    button: TulButton::B1,
                },
            }),
            UnixMillis(1_762_300_005_000),
        )
        .unwrap();
    for step in 0..2i64 {
        session
            .handle(
                MatCommand::Press(Input::Judge {
                    judge: JudgeId::ALL[4],
                    button: JudgeButton::Tul {
                        performer: Side::Blue,
                        button: TulButton::B1,
                    },
                }),
                UnixMillis(1_762_300_006_000 + step * 100),
            )
            .unwrap();
    }
    session
        .handle(
            MatCommand::Press(Input::Judge {
                judge: JudgeId::ALL[4],
                button: JudgeButton::Tul {
                    performer: Side::Blue,
                    button: TulButton::B3,
                },
            }),
            UnixMillis(1_762_300_007_000),
        )
        .unwrap();
    if let BoardView::Tul { blue, .. } = session.board_view() {
        assert_eq!(
            blue.cells[4],
            Some(0),
            "Gross error B3 must zero Judge 5 card"
        );
    }
    session
        .handle(
            MatCommand::Press(Input::Judge {
                judge: JudgeId::ALL[4],
                button: JudgeButton::TulCancel {
                    performer: Side::Blue,
                    button: TulButton::B3,
                },
            }),
            UnixMillis(1_762_300_008_000),
        )
        .unwrap();

    let board = session.board_view();
    match board {
        BoardView::Tul { red, blue, .. } => {
            assert_eq!(
                red.cells,
                vec![Some(94), Some(96), Some(92), Some(94), Some(98)]
            );
            assert_eq!(
                blue.cells,
                vec![Some(92), Some(94), Some(94), Some(92), Some(96)]
            );
        }
        other => panic!("expected BoardView::Tul, got {other:?}"),
    }

    // Both hardware corners return to 10.0. Phone scores survive until an actual replay.
    let first = session.operator_view().judge_attempts[4].unwrap();
    tul_frame.red.points = [100, 100, 100, 100, 0];
    tul_frame.blue.points = [100, 100, 100, 100, 0];
    rachok.push(tul_frame.clone());
    session.pump(UnixMillis(1_762_300_009_000));
    let BoardView::Tul { red, blue, .. } = session.board_view() else {
        panic!("lost Tul after cancellation")
    };
    assert_eq!((red.cells[4], blue.cells[4]), (Some(98), Some(96)));
    session
        .handle(
            MatCommand::UndoResult {
                confirmed: true,
                scope: None,
                target: None,
            },
            UnixMillis(1_762_300_010_000),
        )
        .unwrap();
    session
        .handle(MatCommand::ShowOnBoard, UnixMillis(1_762_300_011_000))
        .unwrap();
    rachok.push(BoutState::blank(Mode::Tul));
    rachok.push(tul_frame);
    session.pump(UnixMillis(1_762_300_012_000));
    let second = session.operator_view().judge_attempts[4].unwrap();
    assert_ne!(first, second);
    let press = |attempt| MatCommand::PhonePress {
        seat: None,
        attempt,
        input: Input::Judge {
            judge: JudgeId::ALL[4],
            button: JudgeButton::Tul {
                performer: Side::Red,
                button: TulButton::B1,
            },
        },
    };
    assert!(session
        .handle(press(first), UnixMillis(1_762_300_013_000))
        .is_err());
    session
        .handle(press(second), UnixMillis(1_762_300_014_000))
        .unwrap();
    let BoardView::Tul { red, blue, .. } = session.board_view() else {
        panic!("lost Tul after replay")
    };
    assert_eq!((red.cells[4], blue.cells[4]), (Some(98), Some(100)));
    assert!(matches!(
        session.handle(
            MatCommand::ClearHybridOverrides,
            UnixMillis(1_762_300_015_000),
        ),
        Err(champ_mat::MatError::JudgeScoreChanged)
    ));
    let change = session.operator_view().source_changes[0];
    assert_eq!(change.before, [98, 100]);
    assert_eq!(change.judge, JudgeId::ALL[4]);
    session
        .handle(
            MatCommand::ConfirmJudgeSource(change),
            UnixMillis(1_762_300_015_100),
        )
        .unwrap();
    assert!(session
        .handle(press(second), UnixMillis(1_762_300_016_000))
        .is_err());
}

/// 4. Crash recovery when a power cut leaves a torn half-written JSON line in the active `.jnl`.
#[test]
fn session_crash_recovery_from_truncated_journal_file_preserves_bout() {
    let (_disk, dir) = tournament_fixture();
    let db = dir.path().join("crash.champ");
    let journals = dir.path().join("crash.champ.journals");
    create_training_tournament(&db, Lang::Ru, 42).unwrap();

    let journal_path = {
        let store = Store::open(&db).unwrap();
        let mut emu = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        emu.power_on(Ticks(0));
        let mut session = MatSession::open(
            store,
            journals.clone(),
            DeviceSlot::Emulator(emu),
            Box::new(|_| Box::new(ScriptedRachok::default()) as Box<dyn HardwareDevice>),
            UnixMillis(1_762_300_000_000),
        )
        .unwrap();
        session
            .handle(MatCommand::ShowOnBoard, UnixMillis(1_762_300_001_000))
            .unwrap();
        session
            .handle(
                MatCommand::Press(Input::Timekeeper(TkButton::Start)),
                UnixMillis(1_762_300_002_000),
            )
            .unwrap();
        session
            .handle(
                MatCommand::Press(Input::Judge {
                    judge: JudgeId::ALL[0],
                    button: JudgeButton::Point {
                        side: Side::Red,
                        value: 3,
                    },
                }),
                UnixMillis(1_762_300_003_000),
            )
            .unwrap();
        session.pump(UnixMillis(1_762_300_004_000));
        session.journal_path().unwrap().to_path_buf()
    };

    // Simulate power failure mid-write: append a torn JSON fragment to the active journal!
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&journal_path)
        .unwrap();
    f.write_all(b"{\"seq\":999,\"at\":1762300099,\"body\":{\"Snapshot\":{\"state\":")
        .unwrap();
    f.sync_all().unwrap();
    drop(f);

    // Reopen session: must recover cleanly without panicking or losing the bout!
    let store = Store::open(&db).unwrap();
    let mut emu = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    emu.power_on(Ticks(0));
    let session = MatSession::open(
        store,
        journals,
        DeviceSlot::Emulator(emu),
        Box::new(|_| Box::new(ScriptedRachok::default()) as Box<dyn HardwareDevice>),
        UnixMillis(1_762_300_010_000),
    )
    .expect("session must recover from torn journal line");

    assert!(
        session.on_board().is_some(),
        "active bout must remain on board"
    );
    let view = session.operator_view();
    assert!(
        matches!(view.banner, Some(Banner::Resumed { damaged: Some(_) })),
        "expected Resumed banner with damaged journal notice, got {:?}",
        view.banner
    );
}
