//! End-to-end TCP HTTP + SSE integration tests for `champ-phone`.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use champ_bout::{DeviceKind, Input, JudgeButton, JudgeId, Side, TkButton};
use champ_mat::{JudgeSource, MatCommand};
use champ_phone::{PhoneServer, PhoneSnapshot};

fn http_call(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let payload = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(req.as_bytes()).unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    let (head, body) = resp.split_once("\r\n\r\n").unwrap();
    let status: u16 = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status, body.to_string())
}

fn test_server() -> (PhoneServer, Arc<Mutex<Vec<MatCommand>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let sink_sent = sent.clone();
    let assets = Arc::new(|path: &str| {
        (path == "judge.html").then(|| {
            (
                b"<html>ChampTKD Judge</html>".to_vec(),
                "text/html; charset=utf-8",
            )
        })
    });
    let commands = Arc::new(move |cmd: MatCommand| {
        sink_sent.lock().unwrap().push(cmd);
        Ok(())
    });
    let server = PhoneServer::start(
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        vec!["127.0.0.1".into()],
        assets,
        commands,
    )
    .unwrap();
    (server, sent)
}

#[test]
fn serves_pwa_and_qr_status() {
    let (server, _) = test_server();
    let status = server.status();
    assert!(status.running);
    assert_eq!(status.pin.len(), 4);
    assert!(status.qr_svg.starts_with("<svg "));

    let (code, body) = http_call(server.port(), "GET", "/", None);
    assert_eq!(code, 200);
    assert!(body.contains("ChampTKD Judge"));
}

#[test]
fn join_idempotent_press_seat_isolation_and_hybrid_auto_override() {
    let (server, sent) = test_server();
    server.publish_snapshot(PhoneSnapshot {
        attempt: Some(11),
        mat: Some(2),
        tournament: "Open Cup".into(),
        device_kind: Some(DeviceKind::Hardware),
        ..Default::default()
    });
    let pin = server.pin();

    // Bad PIN rejected
    let bad_pin = if pin == "0000" { "0001" } else { "0000" };
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/join",
        Some(&format!(
            r#"{{"pin":"{bad_pin}","role":{{"kind":"judge","judge":3}}}}"#
        )),
    );
    assert_eq!(code, 403);

    // Valid join for Judge 3 in Hardware mode auto-enables Hybrid override for Judge 3!
    let join_body =
        format!(r#"{{"pin":"{pin}","role":{{"kind":"judge","judge":3}},"label":"iPhone"}}"#);
    let (code, reply) = http_call(server.port(), "POST", "/api/join", Some(&join_body));
    assert_eq!(code, 200);
    let parsed: serde_json::Value = serde_json::from_str(&reply).unwrap();
    let token = parsed["token"].as_str().unwrap().to_string();

    {
        let cmds = sent.lock().unwrap();
        assert_eq!(cmds.len(), 1);
        assert!(matches!(
            cmds[0],
            MatCommand::SetJudgeSource {
                judge,
                source: JudgeSource::Phone
            } if judge == JudgeId::new(3).unwrap()
        ));
    }

    // Second phone trying to steal Judge 3 is rejected with 409 Conflict
    let (code, _) = http_call(server.port(), "POST", "/api/join", Some(&join_body));
    assert_eq!(code, 409);

    // Judge 3 cannot spoof Judge 1's input
    let spoof = serde_json::json!({
        "token": token,
        "seq": 1,
        "attempt": 11,
        "input": Input::Judge {
            judge: JudgeId::new(1).unwrap(),
            button: JudgeButton::Point { side: Side::Red, value: 2 },
        }
    });
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&spoof.to_string()),
    );
    assert_eq!(code, 403);

    // Judge 3 sends seq=1 -> accepted once; sending seq=1 again is idempotent duplicate!
    let valid = serde_json::json!({
        "token": token,
        "seq": 1,
        "attempt": 11,
        "input": Input::Judge {
            judge: JudgeId::new(3).unwrap(),
            button: JudgeButton::Point { side: Side::Blue, value: 3 },
        }
    });
    let (code, body1) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&valid.to_string()),
    );
    assert_eq!(code, 200);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body1).unwrap()["duplicate"],
        false
    );

    let (code, body2) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&valid.to_string()),
    );
    assert_eq!(code, 200);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body2).unwrap()["duplicate"],
        true
    );

    // A duplicated browser tab can reuse a sequence number for a different action.
    // Never return success for a point that was not actually delivered.
    let mut conflicting = valid.clone();
    conflicting["input"]["Judge"]["button"]["Point"]["side"] = "Red".into();
    let (code, body) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&conflicting.to_string()),
    );
    assert_eq!(code, 409);
    assert!(body.contains("press_conflict"));

    server.publish_snapshot(PhoneSnapshot {
        attempt: Some(12),
        ..Default::default()
    });
    let mut delayed = valid.clone();
    delayed["seq"] = 2.into();
    let (code, body) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&delayed.to_string()),
    );
    assert_eq!(code, 409);
    assert!(body.contains("stale_attempt"));
    delayed.as_object_mut().unwrap().remove("attempt");
    assert_eq!(
        http_call(
            server.port(),
            "POST",
            "/api/press",
            Some(&delayed.to_string())
        )
        .0,
        409
    );

    // Only ONE Press command reached the mat!
    let press_count = sent
        .lock()
        .unwrap()
        .iter()
        .filter(|c| matches!(c, MatCommand::PhonePress { .. }))
        .count();
    assert_eq!(press_count, 1);
}

#[test]
fn timekeeper_works_without_rachok_and_call_sheet_is_read_only() {
    let (server, sent) = test_server();
    server.publish_snapshot(PhoneSnapshot {
        attempt: Some(11),
        mat: Some(1),
        tournament: "Cup".into(),
        device_kind: Some(DeviceKind::Manual),
        ..Default::default()
    });
    let pin = server.pin();

    let (code, tk_reply) = http_call(
        server.port(),
        "POST",
        "/api/join",
        Some(&format!(
            r#"{{"pin":"{pin}","role":{{"kind":"timekeeper"}}}}"#
        )),
    );
    assert_eq!(code, 200);
    let tk_token = serde_json::from_str::<serde_json::Value>(&tk_reply).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    let start_cmd = serde_json::json!({
        "token": tk_token,
        "seq": 1,
        "attempt": 11,
        "input": Input::Timekeeper(TkButton::Start),
    });
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&start_cmd.to_string()),
    );
    assert_eq!(code, 200);
    assert!(matches!(
        sent.lock().unwrap().last(),
        Some(MatCommand::PhonePress {
            attempt: 11,
            seat: Some(_),
            input: Input::Timekeeper(TkButton::Start)
        })
    ));

    // A lost reply can reach the phone after the operator has disabled the timer.
    // Only the exact committed action can still be acknowledged.
    server.set_allow_timekeeper(false);
    let press = |body: &serde_json::Value| {
        http_call(server.port(), "POST", "/api/press", Some(&body.to_string()))
    };
    let (code, body) = press(&start_cmd);
    assert_eq!(code, 200);
    assert!(body.contains(r#""duplicate":true"#));
    let mut next = start_cmd.clone();
    next["seq"] = 2.into();
    assert_eq!(press(&next).0, 403);
    server.set_allow_timekeeper(true);
    server.publish_snapshot(PhoneSnapshot {
        attempt: Some(12),
        device_kind: Some(DeviceKind::Hardware),
        ..Default::default()
    });
    assert_eq!(press(&start_cmd).0, 200);
    next["attempt"] = 12.into();
    assert_eq!(press(&next).0, 403);
    assert_eq!(sent.lock().unwrap().len(), 1);

    // CallSheet phone joins freely and can read state, but cannot press.
    let (code, cs_reply) = http_call(
        server.port(),
        "POST",
        "/api/join",
        Some(&format!(
            r#"{{"pin":"{pin}","role":{{"kind":"callSheet"}}}}"#
        )),
    );
    assert_eq!(code, 200);
    let cs_token = serde_json::from_str::<serde_json::Value>(&cs_reply).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (code, _) = http_call(
        server.port(),
        "GET",
        &format!("/api/state?token={cs_token}"),
        None,
    );
    assert_eq!(code, 200);
    let bad_press = serde_json::json!({
        "token": cs_token,
        "seq": 1,
        "attempt": 11,
        "input": Input::Timekeeper(TkButton::Stop),
    });
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&bad_press.to_string()),
    );
    assert_eq!(code, 401); // CallSheet viewers are not in active control seats
}

#[test]
fn attendance_requires_call_sheet_role_and_survives_snapshot_publish_and_pin_regen() {
    let (server, _) = test_server();
    let pin = server.pin();

    // Judge 1 joins
    let (code, j_reply) = http_call(
        server.port(),
        "POST",
        "/api/join",
        Some(&format!(
            r#"{{"pin":"{pin}","role":{{"kind":"judge","judge":1}}}}"#
        )),
    );
    assert_eq!(code, 200);
    let j_token = serde_json::from_str::<serde_json::Value>(&j_reply).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // CallSheet joins
    let (code, cs_reply) = http_call(
        server.port(),
        "POST",
        "/api/join",
        Some(&format!(
            r#"{{"pin":"{pin}","role":{{"kind":"callSheet"}}}}"#
        )),
    );
    assert_eq!(code, 200);
    let cs_token = serde_json::from_str::<serde_json::Value>(&cs_reply).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // Judge cannot mark attendance (403 read_only_role)
    let j_mark = serde_json::json!({
        "token": j_token,
        "key": "1:1",
        "status": "absent"
    });
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/attendance",
        Some(&j_mark.to_string()),
    );
    assert_eq!(code, 403);

    let athlete = champ_phone::PhoneAthleteInfo {
        key: "1:1".into(),
        name: "Example".into(),
        club: String::new(),
        region: String::new(),
        coach: String::new(),
        draw_number: Some(1),
        team: false,
    };
    server.publish_snapshot(PhoneSnapshot {
        athletes: vec![athlete.clone()],
        ..Default::default()
    });
    // CallSheet marks athlete present
    let cs_mark = serde_json::json!({
        "token": cs_token,
        "key": "1:1",
        "status": "present"
    });
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/attendance",
        Some(&cs_mark.to_string()),
    );
    assert_eq!(code, 200);

    // Snapshot republish preserves attendance
    server.publish_snapshot(PhoneSnapshot {
        attempt: Some(11),
        mat: Some(1),
        tournament: "Cup".into(),
        athletes: vec![athlete],
        ..Default::default()
    });
    let st = server.status();
    assert_eq!(
        st.attendance.get("1:1").copied(),
        Some(champ_phone::AttendanceStatus::Present)
    );

    // Clearing attendance with status: null removes it
    let cs_clear = serde_json::json!({
        "token": cs_token,
        "key": "1:1",
        "status": null
    });
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/attendance",
        Some(&cs_clear.to_string()),
    );
    assert_eq!(code, 200);
    assert!(!server.status().attendance.contains_key("1:1"));

    // Reconnecting with valid existingToken works even after PIN regeneration!
    let _new_pin = server.regenerate_pin().unwrap();
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/join",
        Some(&format!(
            r#"{{"pin":"{pin}","role":{{"kind":"judge","judge":1}},"existingToken":"{j_token}"}}"#
        )),
    );
    assert_eq!(code, 200);
}

#[test]
fn worker_timeout_keeps_the_sequence_without_claiming_acceptance_or_failure() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let calls = Arc::new(AtomicUsize::new(0));
    let sink = calls.clone();
    let server = PhoneServer::start(
        SocketAddr::new(ip, 0),
        ip,
        vec![ip.to_string()],
        Arc::new(|_| None),
        Arc::new(move |_| {
            if sink.fetch_add(1, Ordering::SeqCst) == 0 {
                Err("press_uncertain".into())
            } else {
                Err("internal message with private data".into())
            }
        }),
    )
    .unwrap();
    server.publish_snapshot(PhoneSnapshot {
        device_kind: Some(DeviceKind::Manual),
        attempt: Some(11),
        ..Default::default()
    });
    let body = serde_json::json!({"pin":server.pin(),"role":{"kind":"judge","judge":3}});
    let (status, reply) = http_call(server.port(), "POST", "/api/join", Some(&body.to_string()));
    assert_eq!(status, 200);
    let joined: serde_json::Value = serde_json::from_str(&reply).unwrap();
    let mut tap = serde_json::json!({
        "token": joined["token"], "seq": 7, "attempt": 11,
        "input": Input::Judge { judge: JudgeId::ALL[2], button: JudgeButton::Point { side: Side::Red, value: 1 } },
    });
    for _ in 0..2 {
        let (status, body) = http_call(server.port(), "POST", "/api/press", Some(&tap.to_string()));
        assert_eq!(status, 409);
        assert!(body.contains("press_uncertain"));
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let seat = &server.status().seats[0];
    assert_eq!(
        (
            seat.accepted_presses,
            seat.refused_requests,
            seat.unconfirmed_presses
        ),
        (0, 0, 1)
    );
    assert!(seat.last_press_ms.is_none());
    tap["seq"] = 8.into();
    let (status, body) = http_call(server.port(), "POST", "/api/press", Some(&tap.to_string()));
    assert_eq!(status, 409);
    assert!(body.contains("mat_refused"));
    assert!(!body.contains("private"));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn refused_hybrid_source_releases_the_judge_seat() {
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let server = PhoneServer::start(
        SocketAddr::new(ip, 0),
        ip,
        vec![ip.to_string()],
        Arc::new(|_| None),
        Arc::new(|_| Err("source change refused".into())),
    )
    .unwrap();
    server.publish_snapshot(PhoneSnapshot {
        device_kind: Some(DeviceKind::Hardware),
        ..Default::default()
    });
    let body = serde_json::json!({"pin": server.pin(), "role": {"kind":"judge","judge":3}});
    let (status, error) = http_call(server.port(), "POST", "/api/join", Some(&body.to_string()));
    assert_eq!(status, 409);
    assert!(error.contains("source_refused"));
    assert!(server.status().seats.is_empty());
}

#[test]
fn attendance_scope_restart_and_coach_permissions() {
    use champ_phone::state::{AttendanceBook, PhoneAthleteInfo, PhoneRole, PressCheck, Registry};
    let now = std::time::Instant::now();
    let mut reg = Registry::new().unwrap();
    let staff = reg.pin.clone();
    let viewer = reg.viewer_pin.clone();
    assert_ne!(staff, viewer);
    let entrant = |id: usize| PhoneAthleteInfo {
        key: format!("{id}:7"),
        name: "Same Name".into(),
        club: String::new(),
        region: String::new(),
        coach: String::new(),
        draw_number: Some(7),
        team: false,
    };
    reg.snapshot.athletes = (1..=513).map(entrant).collect();
    let (writer, _) = reg
        .join(&staff, PhoneRole::CallSheet, None, None, now)
        .unwrap();
    for a in 1..=513 {
        assert!(matches!(
            reg.set_attendance(
                &writer,
                entrant(a).key,
                Some(champ_phone::AttendanceStatus::Present),
                now
            ),
            PressCheck::Accepted { .. }
        ));
    }
    assert_eq!(reg.snapshot.attendance.len(), 513);
    assert!(reg.snapshot.attendance.contains_key("1:7"));

    let book = AttendanceBook::default();
    let (server, _) = test_server();
    server.attach_attendance(book.clone());
    let publish = |server: &PhoneServer, id| {
        server.publish_snapshot(PhoneSnapshot {
            athletes: vec![entrant(id)],
            ..Default::default()
        })
    };
    publish(&server, 1);
    let join = |pin: &str, role: &str, token: &str| {
        let body = serde_json::json!({"pin":pin,"role":{"kind":role},"existingToken":token});
        let (code, response) =
            http_call(server.port(), "POST", "/api/join", Some(&body.to_string()));
        let parsed: serde_json::Value = serde_json::from_str(&response).unwrap();
        (
            code,
            parsed["token"].as_str().unwrap_or_default().to_owned(),
        )
    };
    let viewer_pin = server.status().viewer_pin;
    let (code, coach) = join(&viewer_pin, "viewer", "");
    assert_eq!(code, 200);
    assert_eq!(join(&viewer_pin, "callSheet", &coach).0, 403);
    let (code, staff) = join(&server.pin(), "callSheet", "");
    assert_eq!(code, 200);
    let mark = |token: &str| {
        let body = serde_json::json!({"token":token,"key":"1:7","status":"present"});
        http_call(
            server.port(),
            "POST",
            "/api/attendance",
            Some(&body.to_string()),
        )
        .0
    };
    assert_eq!(mark(&coach), 403);
    assert_eq!(mark(&staff), 200);
    let previous = server.status().attendance_details[0].revision;
    assert_eq!(mark(&staff), 200);
    let stamp = server.status().attendance_details[0].revision;
    assert_ne!(stamp, previous);
    assert!(!server.clear_attendance("1:7", previous));
    publish(&server, 2);
    assert!(server.status().attendance.is_empty());
    assert_eq!(mark(&staff), 403);
    assert!(!server.clear_attendance("1:7", stamp));
    publish(&server, 1);
    assert!(server.status().attendance.contains_key("1:7"));
    drop(server);
    let (fresh, _) = test_server();
    fresh.attach_attendance(book);
    publish(&fresh, 1);
    assert!(!fresh.clear_attendance("1:7", stamp - 1));
    assert!(fresh.clear_attendance("1:7", stamp));
    publish(&fresh, 1);
    assert!(fresh.status().attendance.is_empty());
}

#[test]
fn retry_after_65_commands_and_rollback_are_scoped_to_attempt() {
    use champ_phone::state::{PhoneRole, PressCheck, Registry};
    let now = std::time::Instant::now();
    let mut reg = Registry::new().unwrap();
    let judge = JudgeId::new(1).unwrap();
    let role = PhoneRole::Judge { judge };
    let (token, _) = reg.join(&reg.pin.clone(), role, None, None, now).unwrap();
    let input = Input::Judge {
        judge,
        button: JudgeButton::Point {
            side: Side::Red,
            value: 1,
        },
    };
    reg.snapshot.attempt = Some(11);
    for seq in 1..=65 {
        assert_eq!(
            reg.authorize_press(&token, 11, seq, &input, now),
            PressCheck::Accepted { role }
        );
        reg.finish_press(&token, 11, seq, true);
    }
    assert_eq!(
        reg.authorize_press(&token, 11, 1, &input, now),
        PressCheck::Duplicate
    );
    reg.snapshot.attempt = Some(12);
    assert_eq!(
        reg.authorize_press(&token, 11, 1, &input, now),
        PressCheck::Duplicate
    );
    assert_eq!(
        reg.authorize_press(&token, 11, 66, &input, now),
        PressCheck::StaleAttempt
    );
    assert_eq!(
        reg.authorize_press(&token, 12, 1, &input, now),
        PressCheck::Accepted { role }
    );
    assert_eq!(
        reg.authorize_press(&token, 12, 1, &input, now),
        PressCheck::Forbidden("press_pending")
    );
    reg.snapshot.attempt = Some(13);
    assert_eq!(
        reg.authorize_press(&token, 12, 1, &input, now),
        PressCheck::Forbidden("press_pending")
    );
    reg.snapshot.attempt = Some(12);
    reg.finish_press(&token, 12, 1, false);
    assert_eq!(
        reg.authorize_press(&token, 12, 1, &input, now),
        PressCheck::Accepted { role }
    );
    reg.snapshot.attempt = Some(11);
    assert_eq!(
        reg.authorize_press(&token, 11, 1, &input, now),
        PressCheck::Duplicate
    );
}

#[test]
fn retry_after_attempt_rotation_returns_duplicate_not_stale_attempt() {
    let (server, sent) = test_server();
    server.publish_snapshot(PhoneSnapshot {
        attempt: Some(11),
        mat: Some(1),
        tournament: "Cup".into(),
        device_kind: Some(DeviceKind::Manual),
        ..Default::default()
    });
    let pin = server.pin();
    let (code, join_reply) = http_call(
        server.port(),
        "POST",
        "/api/join",
        Some(&format!(
            r#"{{"pin":"{pin}","role":{{"kind":"judge","judge":2}}}}"#
        )),
    );
    assert_eq!(code, 200);
    let token = serde_json::from_str::<serde_json::Value>(&join_reply).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    let press_body = |attempt: u64, seq: u64| {
        serde_json::json!({
            "token": token,
            "attempt": attempt,
            "seq": seq,
            "input": Input::Judge {
                judge: JudgeId::new(2).unwrap(),
                button: JudgeButton::Point { side: Side::Red, value: 2 },
            }
        })
        .to_string()
    };

    let (code, body) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&press_body(11, 1)),
    );
    assert_eq!(code, 200);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["duplicate"],
        false
    );

    // Rotate attempt forward (and even clear attempt) before the phone's retry arrives.
    server.publish_snapshot(PhoneSnapshot {
        attempt: Some(12),
        mat: Some(1),
        tournament: "Cup".into(),
        device_kind: Some(DeviceKind::Manual),
        ..Default::default()
    });
    let (code, retry_body) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&press_body(11, 1)),
    );
    assert_eq!(code, 200);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&retry_body).unwrap()["duplicate"],
        true
    );

    // Unseen seq for the rotated attempt is still rejected as stale_attempt.
    let (code, stale_body) = http_call(
        server.port(),
        "POST",
        "/api/press",
        Some(&press_body(11, 2)),
    );
    assert_eq!(code, 409);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&stale_body).unwrap()["error"],
        "stale_attempt"
    );

    let press_count = sent
        .lock()
        .unwrap()
        .iter()
        .filter(|c| matches!(c, MatCommand::PhonePress { .. }))
        .count();
    assert_eq!(press_count, 1);
}

#[test]
fn coach_viewer_limit_does_not_block_official_call_sheet_and_call_sheet_never_expires() {
    use champ_phone::state::{PhoneAthleteInfo, PhoneRole, PressCheck, Registry};

    let (server, _) = test_server();
    let status = server.status();
    let staff_pin = status.pin;
    let viewer_pin = status.viewer_pin;

    for i in 0..64 {
        if i > 0 && i % 8 == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
        let body = serde_json::json!({"pin": viewer_pin, "role": {"kind": "viewer"}}).to_string();
        let (code, _) = http_call(server.port(), "POST", "/api/join", Some(&body));
        assert_eq!(code, 200, "viewer {i} should join");
    }

    // 65th coach viewer is rejected with viewer_limit_reached.
    let extra_viewer =
        serde_json::json!({"pin": viewer_pin, "role": {"kind": "viewer"}}).to_string();
    let (code, err_body) = http_call(server.port(), "POST", "/api/join", Some(&extra_viewer));
    assert_eq!(code, 409);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&err_body).unwrap()["error"],
        "viewer_limit_reached"
    );

    // Official CallSheet still joins even when 64 coach viewers are connected.
    let call_sheet_join =
        serde_json::json!({"pin": staff_pin, "role": {"kind": "callSheet"}}).to_string();
    let (code, cs_body) = http_call(server.port(), "POST", "/api/join", Some(&call_sheet_join));
    assert_eq!(code, 200);
    let cs_token = serde_json::from_str::<serde_json::Value>(&cs_body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!cs_token.is_empty());
    assert_eq!(server.status().call_sheet_viewers, 65);

    // Also verify 120s pruning expires idle Viewer sessions while preserving CallSheet sessions.
    let start = std::time::Instant::now();
    let mut reg = Registry::new().unwrap();
    let r_staff = reg.pin.clone();
    let r_viewer = reg.viewer_pin.clone();
    reg.snapshot.athletes = vec![PhoneAthleteInfo {
        key: "1:1".into(),
        name: "Athlete".into(),
        club: String::new(),
        region: String::new(),
        coach: String::new(),
        draw_number: Some(1),
        team: false,
    }];
    let (cs_tok, _) = reg
        .join(&r_staff, PhoneRole::CallSheet, None, None, start)
        .unwrap();
    for _ in 0..64 {
        reg.join(&r_viewer, PhoneRole::Viewer, None, None, start)
            .unwrap();
    }
    assert_eq!(reg.call_viewer_count(start), 65);
    let after_expiry = start + Duration::from_secs(125);
    assert!(matches!(
        reg.set_attendance(
            &cs_tok,
            "1:1".into(),
            Some(champ_phone::AttendanceStatus::Present),
            after_expiry
        ),
        PressCheck::Accepted {
            role: PhoneRole::CallSheet
        }
    ));
    // All 64 idle viewers were pruned, so a new viewer can join again.
    assert!(reg
        .join(&r_viewer, PhoneRole::Viewer, None, None, after_expiry)
        .is_ok());
    assert_eq!(reg.call_viewer_count(after_expiry), 2);
}
