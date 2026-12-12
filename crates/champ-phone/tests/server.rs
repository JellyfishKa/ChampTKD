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
        mat: Some(2),
        tournament: "Open Cup".into(),
        device_kind: Some(DeviceKind::Hardware),
        ..Default::default()
    });
    let pin = server.pin();

    // Bad PIN rejected
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/join",
        Some(r#"{"pin":"0000","role":{"kind":"judge","judge":3}}"#),
    );
    if pin != "0000" {
        assert_eq!(code, 403);
    }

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

    // Only ONE Press command reached the mat!
    let press_count = sent
        .lock()
        .unwrap()
        .iter()
        .filter(|c| matches!(c, MatCommand::Press(_)))
        .count();
    assert_eq!(press_count, 1);
}

#[test]
fn timekeeper_works_without_rachok_and_call_sheet_is_read_only() {
    let (server, sent) = test_server();
    server.publish_snapshot(PhoneSnapshot {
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
        Some(MatCommand::Press(Input::Timekeeper(TkButton::Start)))
    ));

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
        "key": "#1:Иванов И.",
        "status": "absent"
    });
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/attendance",
        Some(&j_mark.to_string()),
    );
    assert_eq!(code, 403);

    // CallSheet marks athlete present
    let cs_mark = serde_json::json!({
        "token": cs_token,
        "key": "#1:Иванов И.",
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
        mat: Some(1),
        tournament: "Cup".into(),
        ..Default::default()
    });
    let st = server.status();
    assert_eq!(
        st.attendance.get("#1:Иванов И.").copied(),
        Some(champ_phone::AttendanceStatus::Present)
    );

    // Clearing attendance with status: null removes it
    let cs_clear = serde_json::json!({
        "token": cs_token,
        "key": "#1:Иванов И.",
        "status": null
    });
    let (code, _) = http_call(
        server.port(),
        "POST",
        "/api/attendance",
        Some(&cs_clear.to_string()),
    );
    assert_eq!(code, 200);
    assert!(!server.status().attendance.contains_key("#1:Иванов И."));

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
