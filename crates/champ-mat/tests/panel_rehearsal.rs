//! Judge buttons -> engine -> fragmented B0 sends -> USB reader -> mat -> public board.
//! Only the serial port and the time source are simulated.
use champ_bout::*;
use champ_core::Discipline;
use champ_mat::{
    create_training_tournament, views::CellState, BoardView, DeviceSlot, HardwareDevice, Lang,
    LinkLine, MatCommand, MatSession,
};
use champ_rachok::{LinkStatus, ManualLineClock, Port, Ports, RachokDevice, SideCells, StateFrame};
use champ_store::Store;
use std::{
    io,
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

enum Read {
    Data(Vec<u8>),
    Barrier(mpsc::Sender<()>),
    Disconnect,
}

#[derive(Clone)]
struct Cable {
    port: Arc<Mutex<String>>,
    rx: Arc<Mutex<mpsc::Receiver<Read>>>,
}

impl Ports for Cable {
    fn candidates(&self) -> Vec<String> {
        vec![self.port.lock().unwrap().clone()]
    }
    fn open(&self, name: &str) -> io::Result<Box<dyn Port>> {
        assert_eq!(name, *self.port.lock().unwrap());
        Ok(Box::new(self.clone()))
    }
}

impl Port for Cable {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self
            .rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_millis(10))
        {
            Ok(Read::Data(data)) => {
                buf[..data.len()].copy_from_slice(&data);
                Ok(data.len())
            }
            Ok(Read::Barrier(tx)) => {
                let _ = tx.send(());
                Ok(0)
            }
            Ok(Read::Disconnect) => {
                *self.port.lock().unwrap() = "COM9".into();
                Err(io::ErrorKind::BrokenPipe.into())
            }
            Err(_) => Ok(0),
        }
    }
    fn write_all(&mut self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
}
/// The box as the desktop shell wraps it.
struct Rachok(RachokDevice);

impl JudgingDevice for Rachok {
    fn info(&self) -> DeviceInfo {
        self.0.info()
    }
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }
    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
        self.0.command(cmd)
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        self.0.poll()
    }
}

impl HardwareDevice for Rachok {
    fn link_line(&self) -> LinkLine {
        match self.0.link_status() {
            LinkStatus::Searching => LinkLine::Searching,
            LinkStatus::PortOpenSilent { port } => LinkLine::PortOpenSilent { port },
            LinkStatus::Connected { port } => LinkLine::Connected { port },
        }
    }
}

fn select_division_and_show_first_bout(
    session: &mut MatSession,
    predicate: impl Fn(&champ_core::Division) -> bool,
    now: UnixMillis,
) -> (champ_core::DivisionId, champ_core::BoutKey) {
    let div_id = session
        .store()
        .list_divisions()
        .unwrap()
        .into_iter()
        .find(|&id| {
            let (d, _, _) = session.store().load_division(id).unwrap();
            predicate(&d)
        })
        .expect("matching division must exist in training tournament");
    session
        .handle(
            MatCommand::SelectDivision {
                division: div_id,
                confirmed: false,
            },
            now,
        )
        .unwrap();
    let key = session
        .operator_view()
        .selected_division
        .unwrap()
        .bracket
        .unwrap()
        .rounds
        .into_iter()
        .flatten()
        .find(|c| c.winner.is_none() && matches!(c.state, CellState::Ready | CellState::Selected))
        .expect("ready bout must exist")
        .key;
    session
        .handle(
            MatCommand::SelectBout {
                division: div_id,
                key,
                confirmed: false,
            },
            now,
        )
        .unwrap();
    session.handle(MatCommand::ShowOnBoard, now).unwrap();
    (div_id, key)
}

struct Rig {
    mat: MatSession,
    engine: Engine,
    tx: mpsc::Sender<Read>,
    clock: Arc<ManualLineClock>,
    ms: u64,
    last_flip: u64,
    main_bit: bool,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn new(mode: Mode) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("panel.champ");
        create_training_tournament(&db, Lang::Ru, 777).unwrap();
        let (tx, rx) = mpsc::channel();
        let clock = Arc::new(ManualLineClock::default());
        let ports = Cable {
            port: Arc::new(Mutex::new("COM3".into())),
            rx: Arc::new(Mutex::new(rx)),
        };
        let device = RachokDevice::start_with_clock(Box::new(ports), None, clock.clone());
        let mut mat = MatSession::open(
            Store::open(&db).unwrap(),
            dir.path().join("journals"),
            DeviceSlot::Hardware(Box::new(Rachok(device))),
            Box::new(|_| unreachable!()),
            UnixMillis(0),
        )
        .unwrap()
        .with_explicit_hardware_tul();
        select_division_and_show_first_bout(
            &mut mat,
            |d| {
                d.mode == champ_core::Mode::Individual
                    && matches!(
                        (mode, d.discipline),
                        (Mode::Tul, Discipline::Tul) | (Mode::Sparring, Discipline::Sparring(_))
                    )
            },
            UnixMillis(0),
        );
        let setup = BoutSetup::sparring(ROUND_PRESETS[0])
            .with_mode(mode)
            .with_tuls(2);
        Self {
            mat,
            engine: Engine::new(setup).unwrap(),
            tx,
            clock,
            ms: 0,
            last_flip: 0,
            main_bit: false,
            _dir: dir,
        }
    }
    fn advance(&mut self, ms: u64) {
        self.ms += ms;
        self.clock.set_ms(self.ms);
    }
    fn now(&self) -> UnixMillis {
        UnixMillis(self.ms as i64)
    }
    // A read barrier guarantees the reader has processed every preceding fragment.
    fn flush(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.tx.send(Read::Barrier(tx)).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        self.mat.pump(self.now());
    }
    fn send(&mut self) {
        self.advance(50);
        let s = self.engine.state();
        // The wire carries a blinking lamp. A stopped clock keeps the last lamp
        // value. The real tracker has to infer the pause after a silent interval.
        // 03-sparring-4: the main bit stands still in the untimed first action.
        if s.round_kind != RoundKind::FirstTechnical
            && s.flags.main_timer_running
            && (self.last_flip == 0 || self.ms - self.last_flip >= 450)
        {
            self.last_flip = self.ms;
            self.main_bit = !self.main_bit;
        }
        assert!(!s.flags.extra_timer_running, "unexpected auxiliary timer");
        let side = |s: &SideState| SideCells {
            cells: s.points,
            remarks: s.remarks,
            warnings: s.warnings,
        };
        let frame = StateFrame {
            minutes: s.timer.minutes,
            seconds: s.timer.seconds,
            a: side(&s.red),
            b: side(&s.blue),
            round: if s.mode == Mode::Tul { 0x37 } else { s.round },
            votes: [s.votes.red, s.votes.draw, s.votes.blue],
            flags: u8::from(s.flags.in_break) | u8::from(self.main_bit) << 1,
        }
        .encode();
        let mut bytes = [frame, frame].concat();
        bytes.push(0xb3);
        bytes.extend([0xff; 6]);
        for chunk in bytes.chunks(7) {
            self.tx.send(Read::Data(chunk.to_vec())).unwrap();
        }
        self.flush();
    }
    fn confirm_twice(&mut self, cmd: MatCommand, expected: usize) {
        self.mat.handle(cmd.clone(), self.now()).unwrap();
        let first = self.mat.store().load_outbox().unwrap();
        assert_eq!(first.len(), expected);
        self.advance(500);
        self.mat.handle(cmd, self.now()).unwrap();
        assert_eq!(self.mat.store().load_outbox().unwrap(), first);
    }
    fn seconds(&mut self, seconds: u64) {
        for _ in 0..seconds * 2 {
            self.engine
                .advance(Ticks(self.engine.now().0 + TICKS_PER_SECOND / 2));
            self.advance(450);
            self.send();
        }
    }
    fn press(&mut self, input: Input) {
        self.engine.apply(input);
        self.send();
    }
    fn judge(&mut self, j: u8, button: JudgeButton) {
        self.press(Input::Judge {
            judge: JudgeId::new(j).unwrap(),
            button,
        })
    }
}

#[test]
fn tul_717_five_cards_and_frozen_result() {
    let mut r = Rig::new(Mode::Tul);
    assert_eq!(r.engine.state().mode.indicator(), "717");
    r.send();
    for j in 1..=5 {
        for _ in 0..j {
            r.judge(
                j,
                JudgeButton::Tul {
                    performer: Side::Red,
                    button: TulButton::B1,
                },
            );
        }
    }
    for _ in 0..27 {
        r.judge(
            3,
            JudgeButton::Tul {
                performer: Side::Red,
                button: TulButton::B1,
            },
        );
    }
    assert!(matches!(r.mat.board_view(),BoardView::Tul{red,..} if red.cells[2]==Some(40)));
    r.judge(
        3,
        JudgeButton::Tul {
            performer: Side::Red,
            button: TulButton::B1,
        },
    );
    r.judge(
        1,
        JudgeButton::Tul {
            performer: Side::Red,
            button: TulButton::B2,
        },
    );
    assert_eq!(
        r.engine.tul().unwrap().current.scores[0][0].presses[0],
        [1, 1, 0]
    );
    r.judge(
        1,
        JudgeButton::Tul {
            performer: Side::Red,
            button: TulButton::B3,
        },
    );
    assert!(matches!(r.mat.board_view(),BoardView::Tul{red,..} if red.cells[0]==Some(0)));
    r.judge(
        1,
        JudgeButton::TulCancel {
            performer: Side::Red,
            button: TulButton::B3,
        },
    );
    let BoardView::Tul { red, .. } = r.mat.board_view() else {
        panic!()
    };
    assert_eq!(red.cells, [98, 96, 38, 92, 90].map(Some));
    r.press(Input::Timekeeper(TkButton::Start));
    r.mat.handle(MatCommand::CaptureTul, r.now()).unwrap();
    r.press(Input::Timekeeper(TkButton::Start));
    r.judge(
        5,
        JudgeButton::Tul {
            performer: Side::Blue,
            button: TulButton::B1,
        },
    );
    r.mat.handle(MatCommand::CaptureTul, r.now()).unwrap();
    r.press(Input::Timekeeper(TkButton::Stop));
    assert_eq!(r.engine.state().timer.seconds, 3);
    assert_eq!(r.engine.state().red.points[4], 0);
    let result = r.mat.board_view();
    let BoardView::Tul {
        red,
        blue,
        stage,
        votes,
        ..
    } = &result
    else {
        panic!()
    };
    assert_eq!(stage.stage, champ_mat::views::TulStage::Result);
    assert_eq!(red.cells, [198, 196, 138, 192, 190].map(Some));
    assert_eq!(blue.cells, [200, 200, 200, 200, 198].map(Some));
    assert_eq!(votes.unwrap().blue, 5);
    r.judge(
        3,
        JudgeButton::Tul {
            performer: Side::Blue,
            button: TulButton::B3,
        },
    );
    r.engine.advance(Ticks(TICKS_PER_SECOND * 5));
    r.advance(5000);
    r.send();
    assert_eq!(r.engine.state().timer.seconds, 3);
    assert_eq!(r.mat.board_view(), result);
    let cmd = MatCommand::ConfirmResult {
        winner: Side::Blue,
        by: WinBy::Votes,
        target: None,
    };
    r.confirm_twice(cmd, 2);
}

#[test]
fn sparring_penalties_move_votes_before_the_first_point() {
    let mut r = Rig::new(Mode::Sparring);
    r.send();
    r.press(Input::Timekeeper(TkButton::Start));
    r.advance(450);
    r.send();
    r.engine.advance(Ticks(TICKS_PER_SECOND));
    r.advance(450);
    // At 0:0 the third remark, or a warning on its own, must change every vote.
    let check = |r: &Rig, expected| {
        let BoardView::Sparring {
            votes: Some(votes),
            winner: None,
            paused: false,
            ..
        } = r.mat.board_view()
        else {
            panic!("expected live sparring");
        };
        assert_eq!((votes.red, votes.draw, votes.blue), expected);
    };
    for i in 1..=3 {
        r.press(Input::Penalty {
            side: Side::Red,
            kind: PenaltyKind::Remark,
            cancel: false,
        });
        check(&r, if i < 3 { (0, 4, 0) } else { (0, 0, 4) });
    }
    for cancel in [false, true] {
        r.press(Input::Penalty {
            side: Side::Blue,
            kind: PenaltyKind::Warning,
            cancel,
        });
        check(&r, if cancel { (0, 0, 4) } else { (0, 4, 0) });
    }
}

#[test]
fn sparring_000_pause_and_move_to_another_port() {
    let mut r = Rig::new(Mode::Sparring);
    assert_eq!(r.engine.state().mode.indicator(), "000");
    r.send();
    r.press(Input::Timekeeper(TkButton::Start));
    r.advance(450);
    r.send();
    r.engine.advance(Ticks(TICKS_PER_SECOND));
    r.advance(450);
    for j in 1..=4 {
        r.judge(
            j,
            JudgeButton::Point {
                side: Side::Red,
                value: j.min(3),
            },
        );
    }
    r.press(Input::Penalty {
        side: Side::Blue,
        kind: PenaltyKind::Remark,
        cancel: false,
    });
    r.press(Input::Penalty {
        side: Side::Blue,
        kind: PenaltyKind::Warning,
        cancel: false,
    });
    let BoardView::Sparring {
        time,
        paused,
        red,
        blue,
        votes,
        ..
    } = r.mat.board_view()
    else {
        panic!()
    };
    assert_eq!(time, "1:59");
    assert!(!paused);
    assert_eq!(red.cells, [Some(1), Some(2), Some(3), Some(3), None]);
    assert_eq!((blue.remarks, blue.warnings), (1, 1));
    assert_eq!(votes.unwrap().red, 4);
    assert_eq!(
        r.mat.operator_view().device.link,
        Some(LinkLine::Connected {
            port: "COM3".into()
        })
    );
    r.press(Input::Timekeeper(TkButton::Pause));
    r.advance(2000);
    r.flush();
    // The first empty read ticks the tracker, the second waits for that tick.
    r.flush();
    let paused = r.mat.board_view();
    assert!(matches!(&paused,BoardView::Sparring{paused:true,time,..} if time=="1:59"));
    r.tx.send(Read::Disconnect).unwrap();
    let start = Instant::now();
    while r.mat.operator_view().device.link != Some(LinkLine::Searching) {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    r.advance(1000);
    r.send();
    assert_eq!(
        r.mat.operator_view().device.link,
        Some(LinkLine::Connected {
            port: "COM9".into()
        })
    );
    assert_eq!(r.mat.board_view(), paused);
    r.press(Input::Timekeeper(TkButton::Start));
    r.seconds(119);
    assert!(r.engine.state().flags.in_break);
    assert!(matches!(
        r.mat.board_view(),
        BoardView::Sparring { in_break: true, .. }
    ));
    r.seconds(60);
    assert_eq!(r.engine.state().round, 2);
    r.press(Input::Timekeeper(TkButton::Start));
    r.seconds(120);
    r.advance(2000);
    r.flush();
    r.flush();
    let champ_mat::views::PrimaryAction::ConfirmWinner { winner, by, .. } =
        r.mat.operator_view().primary_action
    else {
        panic!("no verdict after the final round");
    };
    assert_eq!((winner, by), (Side::Red, WinBy::Votes));
    r.confirm_twice(
        MatCommand::ConfirmResult {
            winner,
            by,
            target: None,
        },
        1,
    );
}

fn phone_judge(r: &mut Rig) -> JudgeId {
    let judge = JudgeId::ALL[0];
    r.mat
        .handle(
            MatCommand::SetJudgeSource {
                judge,
                source: champ_mat::JudgeSource::Phone,
            },
            r.now(),
        )
        .unwrap();
    r.send();
    judge
}

fn phone_press(r: &mut Rig, attempt: u64, judge: JudgeId, ok: bool) {
    let operator = r.mat.operator_view();
    if operator.judge_attempts[judge.index()] == Some(attempt) {
        assert_eq!(operator.judge_locked, !ok);
    }
    let button = if r.engine.state().mode == Mode::Tul {
        JudgeButton::Tul {
            performer: Side::Red,
            button: TulButton::B1,
        }
    } else {
        JudgeButton::Point {
            side: Side::Red,
            value: 1,
        }
    };
    let before = r.mat.frame().cloned();
    let result = r.mat.handle(
        MatCommand::PhonePress {
            seat: None,
            attempt,
            input: Input::Judge { judge, button },
        },
        r.now(),
    );
    if ok {
        result.unwrap();
    } else {
        let Err(champ_mat::MatError::PhoneRejected(reason)) = result else {
            panic!("expected a specific refusal for an active bout, got {result:?}");
        };
        if operator.judge_attempts[judge.index()] != Some(attempt) {
            assert_eq!(reason, "stale_attempt");
        } else {
            assert!(
                matches!(
                    reason,
                    "tul_saved"
                        | "tul_finished"
                        | "bout_finished"
                        | "round_break"
                        | "clock_stopped"
                        | "scoring_paused"
                ),
                "{reason}"
            );
        }
        assert_eq!(r.mat.frame(), before.as_ref());
    }
}

fn attempt(r: &Rig) -> u64 {
    r.mat.operator_view().judge_attempts[0].unwrap()
}

#[test]
fn phone_sparring_rejects_points_during_pause_and_at_the_end() {
    let mut r = Rig::new(Mode::Sparring);
    let judge = phone_judge(&mut r);
    r.press(Input::Timekeeper(TkButton::Start));
    r.seconds(1);
    let live = attempt(&r);
    phone_press(&mut r, live, judge, true);
    r.press(Input::Timekeeper(TkButton::Pause));
    r.advance(2000);
    r.flush();
    r.flush();
    let paused = attempt(&r);
    phone_press(&mut r, paused, judge, false);
    r.press(Input::Timekeeper(TkButton::Start));
    r.seconds(1);
    let resumed = attempt(&r);
    phone_press(&mut r, live, judge, false);
    phone_press(&mut r, paused, judge, false);
    phone_press(&mut r, resumed, judge, true);
    assert_eq!(r.mat.frame().unwrap().red.points[0], 2);
    r.seconds(118);
    assert!(r.mat.frame().unwrap().flags.in_break);
    let rest = attempt(&r);
    phone_press(&mut r, rest, judge, false);
    r.seconds(60);
    r.press(Input::Timekeeper(TkButton::Start));
    r.seconds(1);
    let next = attempt(&r);
    phone_press(&mut r, resumed, judge, false);
    phone_press(&mut r, rest, judge, false);
    phone_press(&mut r, next, judge, true);
    assert_eq!(r.mat.frame().unwrap().red.points[0], 3);
    r.seconds(119);
    assert_eq!(r.mat.frame().unwrap().timer, ClockTime::ZERO);
    assert_eq!(r.mat.frame().unwrap().red.points[0], 3);
    let expired = attempt(&r);
    phone_press(&mut r, expired, judge, false);
    r.advance(2000);
    r.flush();
    r.flush();
    let ended = attempt(&r);
    phone_press(&mut r, ended, judge, false);
}

#[test]
fn phone_tul_changes_attempt_on_second_pass_even_without_capture() {
    let mut r = Rig::new(Mode::Tul);
    let judge = phone_judge(&mut r);
    let first = attempt(&r);
    phone_press(&mut r, first, judge, true);
    r.press(Input::Timekeeper(TkButton::Start));
    assert_eq!(attempt(&r), first);
    r.press(Input::Timekeeper(TkButton::Start));
    phone_press(&mut r, first, judge, false);
    let second = attempt(&r);
    phone_press(&mut r, second, judge, true);
    assert_eq!(r.mat.frame().unwrap().red.points[0], 98);
}

#[test]
fn phone_capture_freezes_until_new_tul_and_locks_at_result() {
    let mut r = Rig::new(Mode::Tul);
    let judge = phone_judge(&mut r);
    r.press(Input::Timekeeper(TkButton::Start));
    let first = attempt(&r);
    phone_press(&mut r, first, judge, true);
    r.mat.handle(MatCommand::CaptureTul, r.now()).unwrap();
    let saved = attempt(&r);
    phone_press(&mut r, saved, judge, false);
    r.press(Input::Timekeeper(TkButton::Start));
    let second = attempt(&r);
    phone_press(&mut r, saved, judge, false);
    phone_press(&mut r, first, judge, false);
    phone_press(&mut r, second, judge, true);
    r.mat.handle(MatCommand::CaptureTul, r.now()).unwrap();
    let end = attempt(&r);
    phone_press(&mut r, end, judge, false);
}

fn first_technical_rig() -> Rig {
    let mut r = Rig::new(Mode::Sparring);
    let judge = phone_judge(&mut r);
    let idle = attempt(&r);
    phone_press(&mut r, idle, judge, false);
    for seconds in [180, 120, 60] {
        r.press(Input::Timekeeper(TkButton::Start));
        r.engine
            .advance(Ticks(r.engine.now().0 + seconds * TICKS_PER_SECOND));
        r.send();
    }
    assert_eq!(r.engine.phase(), Phase::Awaiting(Awaiting::FirstTechnical));
    let waiting = attempt(&r);
    phone_press(&mut r, waiting, judge, false);
    r.press(Input::Timekeeper(TkButton::Start));
    r.advance(2000);
    r.flush();
    r.flush();
    let frame = r.mat.frame().unwrap();
    assert_eq!(frame.round_kind, RoundKind::FirstTechnical);
    assert_eq!(frame.timer, ClockTime::ZERO);
    let active = attempt(&r);
    phone_press(&mut r, waiting, judge, false);
    r.mat
        .handle(
            MatCommand::SetJudgeSource {
                judge: JudgeId::ALL[1],
                source: champ_mat::JudgeSource::Phone,
            },
            r.now(),
        )
        .unwrap();
    phone_press(&mut r, active, judge, true);
    assert_eq!(r.mat.frame().unwrap().red.points[0], 1);
    r
}

#[test]
fn phone_first_technical_has_no_countdown() {
    let mut r = first_technical_rig();
    let active = r.mat.operator_view().judge_attempts[1].unwrap();
    r.seconds(2);
    phone_press(&mut r, active, JudgeId::ALL[1], true);
    assert!(
        !r.mat.operator_view().judge_locked,
        "two votes two seconds apart must not decide the bout"
    );
    assert_eq!(r.mat.frame().unwrap().red.points[..2], [0, 1]);
    assert!(!r.mat.operator_view().judge_locked);
    r.advance(1000);
    r.mat.pump(r.now());
    assert_eq!(r.mat.frame().unwrap().red.points[..2], [0, 0]);
}

#[test]
fn first_technical_two_phone_judges_keep_the_decision() {
    let mut r = first_technical_rig();
    let active = r.mat.operator_view().judge_attempts[1].unwrap();
    phone_press(&mut r, active, JudgeId::ALL[1], true);
    assert!(r.mat.operator_view().judge_locked);
    r.seconds(2);
    assert_eq!(r.mat.frame().unwrap().red.points[..2], [1, 1]);
    assert!(matches!(
        r.mat.operator_view().primary_action,
        champ_mat::views::PrimaryAction::ConfirmWinner {
            winner: Side::Red,
            by: WinBy::FirstTechnical,
            ..
        }
    ));
}

fn third_judge_scores(r: &mut Rig) {
    r.judge(
        3,
        JudgeButton::Point {
            side: Side::Red,
            value: 1,
        },
    );
}

#[test]
fn first_technical_mixed_winner_survives_the_physical_cells_timeout() {
    let mut r = first_technical_rig();
    third_judge_scores(&mut r);
    assert!(r.mat.operator_view().judge_locked);
    r.seconds(2);
    assert_eq!(r.engine.state().red.points, [0; 5]);
    assert_eq!(r.mat.frame().unwrap().red.points, [1, 0, 1, 0, 0]);
    assert!(matches!(
        r.mat.operator_view().primary_action,
        champ_mat::views::PrimaryAction::ConfirmWinner {
            winner: Side::Red,
            by: WinBy::FirstTechnical,
            ..
        }
    ));
    // A real clear leaves the untimed round; it must still get through.
    r.engine = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    r.send();
    assert_eq!(r.mat.frame().unwrap().round_kind, RoundKind::Regular);
    assert_eq!(r.mat.frame().unwrap().red.points, [0; 5]);
}

#[test]
fn first_technical_lone_phone_vote_expires_offline_before_the_reconnecting_vote() {
    let mut r = first_technical_rig();
    let before = attempt(&r);
    r.tx.send(Read::Disconnect).unwrap();
    let start = Instant::now();
    while r.mat.operator_view().device.link != Some(LinkLine::Searching) {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    r.mat.pump(r.now());
    assert!(r.mat.operator_view().judge_locked);
    r.advance(2000);
    third_judge_scores(&mut r);
    assert_eq!(
        r.mat.operator_view().device.link,
        Some(LinkLine::Connected {
            port: "COM9".into()
        })
    );
    assert_ne!(before, attempt(&r));
    assert_eq!(r.mat.frame().unwrap().red.points, [0, 0, 1, 0, 0]);
    assert!(!r.mat.operator_view().judge_locked);
}
