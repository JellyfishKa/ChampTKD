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
use champ_phone::{PhoneRole, PhoneServer, PhoneSnapshot};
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
fn mat_bracket_browser_is_role_scoped_and_tracks_late_assignments() {
    let mut suffix = [0; 8];
    getrandom::fill(&mut suffix).unwrap();
    let dir = Scratch(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("phone-brackets-{:x}", u64::from_ne_bytes(suffix))),
    );
    std::fs::create_dir_all(&dir.0).unwrap();
    let path = dir.0.join("fixture.champ");
    let mut store = create_training_tournament(&path, Lang::En, 7).unwrap();
    let ids = store.list_divisions().unwrap();
    let incoming: Vec<_> = ids
        .iter()
        .take(3)
        .map(|id| {
            let (division, bracket, scores) = store.load_division(*id).unwrap();
            (division, bracket, scores, (0, String::new()))
        })
        .collect();
    store
        .receive_assignments(2, &[], &incoming[0..1], &[], &[], (&[], &[], &[]), &[])
        .unwrap();
    store
        .receive_assignments(1, &[], &incoming[1..2], &[], &[], (&[], &[], &[]), &[])
        .unwrap();
    let mut mat = MatSession::open_on_mat(
        store,
        dir.0.join("journal"),
        DeviceSlot::Hardware(Box::new(FixtureBox::default())),
        Box::new(|_| panic!("no physical device")),
        UnixMillis(10),
        Some(2),
    )
    .unwrap();
    let server = PhoneServer::start(
        (Ipv4Addr::LOCALHOST, 0).into(),
        Ipv4Addr::LOCALHOST.into(),
        vec![],
        Arc::new(|_| None),
        Arc::new(|_| Ok(())),
    )
    .unwrap();
    let port = server.port();
    let book = champ_phone::state::AttendanceBook::tournament(&path, Some(2));
    server.attach_attendance(book.clone());
    let events = Arc::new(AtomicI64::new(0));
    let changes = events.clone();
    server.on_attendance(move || {
        changes.fetch_add(1, Ordering::SeqCst);
    });
    let publish = |mat: &MatSession| {
        let mut snapshot = PhoneSnapshot::default();
        snapshot.observe_bout(&mat.operator_view());
        server.publish_snapshot(snapshot);
    };
    publish(&mat);
    let join = |pin: String, role: Value| post(port, "join", &json!({"pin":pin,"role":role}), 200);
    let marshal = join(server.pin(), json!({"kind":"callSheet"}));
    assert!(marshal["state"]["bracketRevision"].is_number());
    assert!(marshal["state"].get("matBrackets").is_none());
    let browse = |token: &Value, id: &str, code: u16| {
        post(
            port,
            "mat-bracket",
            &json!({"token":token, "division":id}),
            code,
        )
    };
    let token = &marshal["token"];
    let first = browse(token, "2", 200);
    assert_eq!(first["choices"].as_array().unwrap().len(), 1);
    assert_eq!(first["division"], "1");
    assert_eq!(first["athletes"].as_array().unwrap().len(), 8);
    for other in [
        join(server.status().viewer_pin, json!({"kind":"viewer"})),
        join(server.pin(), json!({"kind":"timekeeper"})),
    ] {
        assert!(other["state"].get("bracketRevision").is_none());
        assert!(browse(&other["token"], "1", 403).get("choices").is_none());
    }
    browse(&json!("no-session"), "1", 401);
    // Apply incoming changes without replacing the mat or phone session.
    let mut store = champ_store::Store::open(&path).unwrap();
    store
        .receive_assignments(2, &[], &incoming[2..3], &[], &[], (&[], &[], &[]), &[])
        .unwrap();
    mat.handle(MatCommand::Refresh, UnixMillis(50)).unwrap();
    publish(&mat);
    let third = browse(token, "3", 200);
    assert_eq!(third["choices"].as_array().unwrap().len(), 2);
    assert_eq!(third["division"], "3");
    assert_eq!(third["athletes"].as_array().unwrap().len(), 6);
    assert_eq!(third["bracket"]["rounds"].as_array().unwrap().len(), 3);
    // A marshal can mark a division other than the one the operator is judging.
    let key = third["athletes"][0]["key"].as_str().unwrap();
    let active = post(
        port,
        "join",
        &json!({"pin":server.pin(),"role":{"kind":"callSheet"},"existingToken":token}),
        200,
    );
    let roster = &active["state"]["bracketRevision"];
    assert_ne!(*roster, marshal["state"]["bracketRevision"]);
    let stale_first = json!({"token":token, "key":key, "status":"absent", "revision":0, "bracketRevision":marshal["state"]["bracketRevision"]});
    assert_eq!(
        post(port, "attendance", &stale_first, 409)["error"],
        "attendance_changed"
    );
    let mark = |status: &str, revision: u64, expected| {
        post(
            port,
            "attendance",
            &json!({"token":token, "key":key, "status":status, "revision":revision, "bracketRevision":roster}),
            expected,
        )
    };
    let reconnect = || {
        post(
            port,
            "join",
            &json!({"pin":server.pin(),"role":{"kind":"callSheet"},"existingToken":token}),
            200,
        )
    };
    mark("called", 0, 200);
    mark("called", 0, 200);
    assert_eq!(events.load(Ordering::SeqCst), 1);
    let after = reconnect();
    assert_eq!(after["state"]["attendance"][key], "called");
    let revision = after["state"]["attendanceRevisions"][key].as_u64().unwrap();
    let another = join(server.pin(), json!({"kind":"callSheet"}));
    assert_ne!(another["token"], marshal["token"]);
    assert_eq!(another["state"]["attendanceRevisions"][key], revision);
    let observer = join(server.status().viewer_pin, json!({"kind":"viewer"}));
    assert!(observer["state"]["attendance"].get(key).is_none());
    assert!(observer["state"].get("attendanceRevisions").is_none());
    post(
        port,
        "attendance",
        &json!({"token":observer["token"], "key":key, "status":"absent", "revision":revision}),
        403,
    );
    assert!(matches!(
        server.change_attendance(key, Some(champ_phone::AttendanceStatus::Present), revision),
        champ_phone::state::PressCheck::Accepted { .. }
    ));
    assert_eq!(browse(token, "3", 200)["attendance"][key], "present");
    let delayed = json!({"token":another["token"], "key":key, "status":"absent", "revision":revision,"bracketRevision":roster});
    assert_eq!(
        post(port, "attendance", &delayed, 409)["error"],
        "attendance_changed"
    );
    assert_eq!(
        browse(&another["token"], "3", 200)["attendance"][key],
        "present"
    );
    assert_eq!(mark("absent", revision, 409)["error"], "attendance_changed");
    let current = reconnect()["state"]["attendanceRevisions"][key]
        .as_u64()
        .unwrap();
    assert!(server.clear_attendance(key, current));
    assert!(reconnect()["state"]["attendance"].get(key).is_none());
    assert_eq!(mark("called", 0, 409)["error"], "attendance_changed");
    let reset = reconnect()["state"]["attendanceRevisions"][key]
        .as_u64()
        .unwrap();
    mark("absent", reset, 200);
    let reloaded = champ_store::attendance::load(&path, Some(2)).unwrap();
    assert_eq!(reloaded.len(), 1);
    assert_eq!(
        reloaded[0].status,
        Some(champ_phone::AttendanceStatus::Absent)
    );
    assert!(champ_store::attendance::load(&path, Some(1))
        .unwrap()
        .is_empty());
    store
        .receive_assignments(2, &[ids[2]], &[], &[], &[], (&[], &[], &[]), &[])
        .unwrap();
    // The old mat cannot commit between SQL queue removal and its screen refresh.
    assert!(!server.clear_attendance(key, reloaded[0].revision));
    mat.handle(MatCommand::Refresh, UnixMillis(70)).unwrap();
    publish(&mat);
    assert_eq!(browse(token, "3", 200)["division"], "1");
    assert!(reconnect()["state"]["attendance"].get(key).is_none());
    assert_eq!(mark("called", reset, 403)["error"], "unknown_athlete");
    server.kick_role(PhoneRole::CallSheet);
    browse(token, "3", 401);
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
    let hold = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hold_next = hold.clone();
    let (arrived, authorized) = std::sync::mpsc::channel();
    let (resume, next) = std::sync::mpsc::channel();
    let next = Mutex::new(next);
    let server = PhoneServer::start(
        (Ipv4Addr::LOCALHOST, 0).into(),
        Ipv4Addr::LOCALHOST.into(),
        vec!["127.0.0.1".into()],
        Arc::new(|_| None),
        Arc::new(move |cmd| {
            if matches!(cmd, MatCommand::PhonePress { .. })
                && hold_next.swap(false, Ordering::SeqCst)
            {
                arrived.send(()).unwrap();
                next.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(8))
                    .unwrap();
            }
            sink.lock()
                .unwrap()
                .handle(cmd, UnixMillis(clock.fetch_add(50, Ordering::Relaxed)))
                .map_err(|e| e.to_string())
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
                "stale_attempt"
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
        assert_eq!(publish().as_ref(), Some(&bout_id));
        let current = |judge: JudgeId| {
            let reply = post(
                port,
                "join",
                &json!({
                    "pin":server.pin(),"role":{"kind":"judge","judge":judge},
                    "existingToken":tokens[judge.index()]
                }),
                200,
            );
            assert!(reply["state"].get("judgeAttempts").is_none());
            reply["state"]["attempt"].as_u64().unwrap()
        };
        let before = current(replaced);
        {
            let mut session = mat.lock().unwrap();
            for source in [
                champ_mat::JudgeSource::Default,
                champ_mat::JudgeSource::Phone,
            ] {
                session
                    .handle(
                        MatCommand::SetJudgeSource {
                            judge: replaced,
                            source,
                        },
                        now(),
                    )
                    .unwrap();
            }
        }
        // The worker is authoritative before the HTTP snapshot catches up.
        let late = press(&tokens[round], replaced, before, 91, Side::Blue);
        assert_eq!(post(port, "press", &late, 409)["error"], "stale_attempt");
        assert_eq!(publish().as_ref(), Some(&bout_id));
        assert_eq!(post(port, "press", &late, 409)["error"], "stale_attempt");
        let attempts = JudgeId::ALL.map(current);
        assert_ne!(attempts[round], before);
        for (seat, active) in attempts.iter().enumerate() {
            if seat != round {
                assert_eq!(*active, attempt, "another judge lost their live attempt");
            }
        }
        previous = Some(attempts[0]);
        post(
            port,
            "press",
            &press(&old, replaced, attempt, 1, Side::Red),
            401,
        );
        // A sparring button from a stale UI must not consume the first tul sequence.
        let wrong_mode = json!({
            "token": tokens[round], "attempt":attempts[round], "seq":1,
            "input":Input::Judge{judge:replaced,button:JudgeButton::Point{side:Side::Blue,value:1}}
        });
        assert_eq!(post(port, "press", &wrong_mode, 409)["error"], "wrong_mode");
        let status = server.status();
        let seat = status
            .seats
            .iter()
            .find(|seat| seat.role == PhoneRole::Judge { judge: replaced })
            .unwrap();
        assert_eq!(seat.accepted_presses, 0);
        // Only the pre-publish tap and the wrong mode reached the mat.
        // The second stale request was blocked at the HTTP boundary.
        assert_eq!(seat.refused_requests, 2);
        assert!(seat.last_press_ms.is_none());
        let performer = if round % 2 == 0 {
            Side::Red
        } else {
            Side::Blue
        };
        std::thread::scope(|scope| {
            for (seat, token) in tokens.iter().enumerate() {
                scope.spawn(move || {
                    for seq in 1..=3 {
                        let tap = press(token, JudgeId::ALL[seat], attempts[seat], seq, performer);
                        post(port, "press", &tap, 200);
                        assert_eq!(post(port, "press", &tap, 200)["duplicate"], true);
                    }
                });
            }
        });
        let status = server.status();
        let seat = status
            .seats
            .iter()
            .find(|seat| seat.role == PhoneRole::Judge { judge: replaced })
            .unwrap();
        assert_eq!(seat.accepted_presses, 3, "HTTP duplicates are not new taps");
        assert_eq!(seat.refused_requests, 2);
        assert!(seat.last_press_ms.is_some());
        if round < 3 {
            // Hold a valid request between HTTP authorization and the mat worker.
            // Scores now differ, so releasing the seat must preserve the phone card.
            hold.store(true, Ordering::SeqCst);
            let delayed = press(&tokens[round], replaced, attempts[round], 92, performer);
            let expected = if round == 2 { 200 } else { 409 };
            std::thread::scope(|scope| {
                let result = scope.spawn(|| post(port, "press", &delayed, expected));
                authorized.recv_timeout(Duration::from_secs(5)).unwrap();
                if round == 0 {
                    server.kick_role(PhoneRole::Judge { judge: replaced });
                } else if round == 1 {
                    post(port, "leave", &json!({"token":tokens[round]}), 200);
                }
                if round == 2 {
                    // A Wi-Fi reconnect with the same token keeps the original queue.
                    assert_eq!(join(replaced, Some(&tokens[round])), tokens[round]);
                } else {
                    tokens[round] = join(replaced, None);
                }
                resume.send(()).unwrap();
                let reply = result.join().unwrap();
                if round == 2 {
                    assert_eq!(reply["duplicate"], false);
                    assert_eq!(post(port, "press", &delayed, 200)["duplicate"], true);
                } else {
                    assert_eq!(reply["error"], "seat_released");
                }
            });
        }
        let mut session = mat.lock().unwrap();
        hardware.frame(1);
        session.pump(now());
        let frame = session.frame().unwrap();
        let (deducted, untouched) = if performer == Side::Red {
            (&frame.red, &frame.blue)
        } else {
            (&frame.blue, &frame.red)
        };
        let mut expected = [94; 5];
        if round == 2 {
            expected[round] = 92;
        }
        assert_eq!(deducted.points, expected);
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
                &press(&tokens[0], JudgeId::ALL[0], attempts[0], 4, performer),
                409,
            )["error"],
            "tul_finished"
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
                    target: None,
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
