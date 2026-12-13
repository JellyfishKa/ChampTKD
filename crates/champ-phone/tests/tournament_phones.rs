//! Full six-entrant tul bracket over localhost. One real mat session, scripted
//! hardware frames, five independent phone seats and disposable synthetic data.
use champ_bout::{
    BoutState, Capabilities, ClockTime, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo,
    DeviceKind, Input, JudgeButton, JudgeId, JudgingDevice, Mode, Side, TulButton, UnixMillis,
    WinBy,
};
use champ_mat::{
    create_training_tournament, DeviceSlot, HardwareDevice, Lang, LinkLine, MatCommand, MatSession,
};
use champ_phone::{PhoneServer, PhoneSnapshot};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Default)]
struct FixtureBox(Arc<Mutex<VecDeque<DeviceEvent>>>);
impl FixtureBox {
    fn frame(&self, stage: u8) {
        let mut frame = BoutState::blank(Mode::Tul);
        if stage > 0 {
            frame.round = 1;
            frame.timer = ClockTime {
                minutes: 0,
                seconds: stage,
            };
            frame.flags.main_timer_running = stage < 3;
            frame.red.points = [100; 5];
            frame.blue.points = [100; 5];
        }
        self.0.lock().unwrap().push_back(DeviceEvent::State(frame));
    }
}
impl JudgingDevice for FixtureBox {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Hardware,
            description: "Simulated Rachok".into(),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accepts_setup: true,
            accepts_restore: false,
        }
    }
    fn command(&mut self, _: DeviceCommand) -> Result<(), DeviceError> {
        Ok(())
    }
    fn poll(&mut self) -> Option<DeviceEvent> {
        self.0.lock().unwrap().pop_front()
    }
}
impl HardwareDevice for FixtureBox {
    fn link_line(&self) -> LinkLine {
        LinkLine::Connected {
            port: "TEST".into(),
        }
    }
}

fn post(port: u16, endpoint: &str, payload: &Value, expected: u16) -> Value {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(12)))
        .unwrap();
    let body = payload.to_string();
    write!(stream,"POST /api/{endpoint} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (headers, body) = response.split_once("\r\n\r\n").unwrap();
    let actual = headers
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let value: Value = serde_json::from_str(body).unwrap();
    assert_eq!(actual, expected, "{endpoint}: {}", value["error"]);
    value
}

fn press(token: &str, judge: JudgeId, attempt: u64, seq: u64, performer: Side) -> Value {
    json!({"token":token,"attempt":attempt,"seq":seq,"input": Input::Judge{judge,button:JudgeButton::Tul{performer,button:TulButton::B1}}})
}

#[test]
fn five_phones_rejoin_across_a_full_tul_bracket_and_rachok_frames() {
    let mut suffix = [0; 8];
    getrandom::fill(&mut suffix).unwrap();
    let name = format!("champ-phone-cup-{:x}", u64::from_ne_bytes(suffix));
    let mut path = std::env::temp_dir().join(&name);
    if let Err(e) = std::fs::create_dir(&path) {
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
        path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(name);
        std::fs::create_dir(&path).unwrap();
    }
    let dir = Scratch(path);
    let store = create_training_tournament(&dir.0.join("fixture.champ"), Lang::En, 7).unwrap();
    let division = store.list_divisions().unwrap()[2];
    let hardware = FixtureBox::default();
    let tick = Arc::new(AtomicI64::new(1_770_000_000_000));
    let now = || UnixMillis(tick.fetch_add(50, Ordering::Relaxed));
    let mat = Arc::new(Mutex::new(
        MatSession::open(
            store,
            dir.0.join("journal"),
            DeviceSlot::Hardware(Box::new(hardware.clone())),
            Box::new(|_| panic!("unexpected device switch")),
            now(),
        )
        .unwrap(),
    ));
    let sink = mat.clone();
    let clock = tick.clone();
    let server = PhoneServer::start(
        (Ipv4Addr::LOCALHOST, 0).into(),
        Ipv4Addr::LOCALHOST.into(),
        vec!["127.0.0.1".into()],
        Arc::new(|_| None),
        Arc::new(move |cmd| {
            sink.lock()
                .unwrap()
                .handle(cmd, UnixMillis(clock.fetch_add(50, Ordering::Relaxed)))
                .map_err(|e| format!("{e:?}"))
        }),
    )
    .unwrap();
    let port = server.port();
    let publish = || {
        let mut snapshot = PhoneSnapshot {
            mat: Some(2),
            tournament: "Fixture".into(),
            device_kind: Some(DeviceKind::Hardware),
            ..Default::default()
        };
        snapshot.observe_bout(&mat.lock().unwrap().operator_view());
        let id = snapshot.bout_id.clone();
        server.publish_snapshot(snapshot);
        id
    };
    assert!(publish().is_none());
    let join = |judge: JudgeId, old: Option<&str>| {
        let reply = post(
            port,
            "join",
            &json!({"pin":server.pin(),"role":{"kind":"judge","judge":judge},"existingToken":old}),
            200,
        );
        reply["token"].as_str().unwrap().to_owned()
    };
    let mut tokens = JudgeId::ALL.map(|judge| join(judge, None));
    let mut previous = None;
    let mut bout_ids = std::collections::BTreeSet::new();
    let mut played = 0;
    for round in 0..5usize {
        let attempt = {
            let mut session = mat.lock().unwrap();
            let key = session
                .store()
                .load_division(division)
                .unwrap()
                .1
                .unwrap()
                .pending_bouts()[0];
            session
                .handle(
                    MatCommand::SelectBout {
                        division,
                        key,
                        confirmed: false,
                    },
                    now(),
                )
                .unwrap();
            session.handle(MatCommand::ShowOnBoard, now()).unwrap();
            hardware.frame(0);
            hardware.frame(1);
            session.pump(now());
            session.operator_view().phone_attempt.unwrap()
        };
        assert_ne!(previous, Some(attempt));
        if let Some(old) = previous {
            // HTTP still has the previous board. The worker must reject a delayed tap.
            assert_eq!(
                post(
                    port,
                    "press",
                    &press(&tokens[0], JudgeId::ALL[0], old, 100, Side::Blue),
                    409
                )["error"],
                "mat_refused"
            );
        }
        let bout_id = publish().unwrap();
        assert!(bout_ids.insert(bout_id.clone()));
        if let Some(old) = previous {
            assert_eq!(
                post(
                    port,
                    "press",
                    &press(&tokens[0], JudgeId::ALL[0], old, 100, Side::Blue),
                    409
                )["error"],
                "stale_attempt"
            );
        }
        previous = Some(attempt);
        server.set_locked(true);
        for (seat, token) in tokens.iter().enumerate() {
            assert_eq!(&join(JudgeId::ALL[seat], Some(token)), token);
        }
        server.set_locked(false);
        let replaced = JudgeId::ALL[round];
        let old = tokens[round].clone();
        post(port, "leave", &json!({"token":old}), 200);
        tokens[round] = join(replaced, None);
        assert_ne!(old, tokens[round]);
        post(
            port,
            "press",
            &press(&old, replaced, attempt, 1, Side::Red),
            401,
        );
        // A sparring button from a stale UI must not consume the first tul sequence.
        let wrong_mode = json!({
            "token": tokens[round], "attempt":attempt, "seq":1,
            "input":Input::Judge{judge:replaced,button:JudgeButton::Point{side:Side::Blue,value:1}}
        });
        assert_eq!(
            post(port, "press", &wrong_mode, 409)["error"],
            "mat_refused"
        );
        let performer = if round % 2 == 0 {
            Side::Red
        } else {
            Side::Blue
        };
        std::thread::scope(|scope| {
            for (seat, token) in tokens.iter().enumerate() {
                scope.spawn(move || {
                    for seq in 1..=3 {
                        let tap = press(token, JudgeId::ALL[seat], attempt, seq, performer);
                        post(port, "press", &tap, 200);
                        assert_eq!(post(port, "press", &tap, 200)["duplicate"], true);
                    }
                });
            }
        });
        let mut session = mat.lock().unwrap();
        hardware.frame(1);
        session.pump(now());
        let frame = session.frame().unwrap();
        let (deducted, untouched) = if performer == Side::Red {
            (&frame.red, &frame.blue)
        } else {
            (&frame.blue, &frame.red)
        };
        assert_eq!(deducted.points, [94; 5]);
        assert_eq!(untouched.points, [100; 5]);
        hardware.frame(3);
        session.pump(now());
        let final_frame = session.frame().unwrap().clone();
        drop(session);
        assert_eq!(publish(), Some(bout_id));
        assert_eq!(
            post(
                port,
                "press",
                &press(&tokens[0], JudgeId::ALL[0], attempt, 4, performer),
                409,
            )["error"],
            "mat_refused"
        );
        let mut session = mat.lock().unwrap();
        assert_eq!(session.frame().unwrap(), &final_frame);
        let winner = if performer == Side::Red {
            Side::Blue
        } else {
            Side::Red
        };
        session
            .handle(
                MatCommand::ConfirmResult {
                    winner,
                    by: WinBy::Operator,
                },
                now(),
            )
            .unwrap();
        played += 1;
        assert_eq!(session.store().load_outbox().unwrap().len(), played);
    }
    let session = mat.lock().unwrap();
    let bracket = session.store().load_division(division).unwrap().1.unwrap();
    assert!(bracket.pending_bouts().is_empty());
    assert_eq!(
        bracket
            .bouts
            .values()
            .filter(|bout| bout.winner.is_some())
            .count(),
        5
    );
}
