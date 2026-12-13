//! Security, abuse-resistance, and concurrency load tests for `champ-phone`.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use champ_bout::{Input, JudgeButton, JudgeId, Side};
use champ_mat::MatCommand;
use champ_phone::PhoneServer;

fn start_server() -> (PhoneServer, Arc<Mutex<Vec<MatCommand>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let sink_sent = sent.clone();
    let assets = Arc::new(|path: &str| {
        (path == "judge.html").then(|| (b"<html>ok</html>".to_vec(), "text/html; charset=utf-8"))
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

fn raw_http(port: u16, raw_request: &[u8]) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let _ = stream.write_all(raw_request);
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    let (head, body) = resp.split_once("\r\n\r\n").unwrap_or((&resp, ""));
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, body.to_string())
}

fn json_http(port: u16, method: &str, path: &str, body: &str) -> (u16, String) {
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    raw_http(port, req.as_bytes())
}

#[test]
fn oversized_header_line_and_header_flood_rejected_431() {
    let (server, _) = start_server();

    // 1. 32 KB request line without newline
    let mut huge_line = b"GET /".to_vec();
    huge_line.extend(std::iter::repeat_n(b'a', 32 * 1024));
    huge_line.extend_from_slice(b" HTTP/1.1\r\n\r\n");
    let (code, body) = raw_http(server.port(), &huge_line);
    assert_eq!(code, 431, "huge line must return 431, got {code} {body}");

    // 2. 100 headers flood
    let mut flood = String::from("GET /api/info HTTP/1.1\r\nHost: localhost\r\n");
    for i in 0..100 {
        flood.push_str(&format!("X-Flood-{i}: value\r\n"));
    }
    flood.push_str("\r\n");
    let (code, _) = raw_http(server.port(), flood.as_bytes());
    assert_eq!(code, 431, "header count flood must return 431");

    // Server must still serve normal requests cleanly afterwards!
    let (ok_code, _) = json_http(server.port(), "GET", "/api/info", "");
    assert_eq!(ok_code, 200);
}

#[test]
fn oversized_body_rejected_413_without_allocating() {
    let (server, _) = start_server();
    let req = b"POST /api/join HTTP/1.1\r\nHost: localhost\r\nContent-Length: 500000000\r\n\r\n";
    let (code, body) = raw_http(server.port(), req);
    assert_eq!(
        code, 413,
        "500 MB content-length must return 413, got {body}"
    );
}

#[test]
fn pin_bruteforce_locks_out_ip_with_429() {
    let (server, _) = start_server();
    let real_pin = server.pin();
    let wrong_pin = if real_pin == "0000" { "9999" } else { "0000" };
    let wrong_body = format!(r#"{{"pin":"{wrong_pin}","role":{{"kind":"judge","judge":1}}}}"#);

    for attempt in 0..5 {
        let (code, _) = json_http(server.port(), "POST", "/api/join", &wrong_body);
        assert_eq!(code, 403, "attempt {attempt} should be 403 bad_pin");
    }

    // 6th attempt must be immediately blocked with 429 even with the real PIN!
    let real_body = format!(r#"{{"pin":"{real_pin}","role":{{"kind":"judge","judge":1}}}}"#);
    let (code, body) = json_http(server.port(), "POST", "/api/join", &real_body);
    assert_eq!(code, 429, "locked IP must get 429, got {code} {body}");
    assert!(body.contains("too_many_attempts"));
}

#[test]
fn path_traversal_and_encoded_dots_rejected_400() {
    let (server, _) = start_server();
    for bad in [
        "/../Cargo.toml",
        "/%2e%2e/Cargo.toml",
        "/assets/%5c..%5csecret",
        &format!("/{}", "a".repeat(300)),
    ] {
        let (code, _) = json_http(server.port(), "GET", bad, "");
        assert_eq!(code, 400, "path {bad} must return 400");
    }
}

#[test]
fn sse_rejects_invalid_token_401_and_callsheet_ignores_forged_token() {
    let (server, _) = start_server();
    let pin = server.pin();

    // Invalid SSE token must get 401 immediately (not 200 event-stream).
    let (code, _) = json_http(server.port(), "GET", "/api/events?token=forged", "");
    assert_eq!(code, 401);

    // CallSheet join with client-forged giant existingToken must receive a fresh 48-hex server token.
    let giant = "A".repeat(4_000);
    let body =
        format!(r#"{{"pin":"{pin}","role":{{"kind":"callSheet"}},"existingToken":"{giant}"}}"#);
    let (code, reply) = json_http(server.port(), "POST", "/api/join", &body);
    assert_eq!(code, 200);
    let parsed: serde_json::Value = serde_json::from_str(&reply).unwrap();
    let token = parsed["token"].as_str().unwrap();
    assert_eq!(
        token.len(),
        48,
        "server must issue 48-hex token, not trust client string"
    );
    assert_ne!(token, giant);
}

#[test]
fn concurrent_five_judges_press_storm_with_retries_and_idempotency() {
    let (server, sent) = start_server();
    let pin = server.pin();
    let port = server.port();

    server.publish_snapshot(champ_phone::PhoneSnapshot {
        attempt: Some(11),
        ..Default::default()
    });
    // Join all 5 judges.
    let mut tokens = Vec::new();
    for j in 1u8..=5 {
        let body = format!(r#"{{"pin":"{pin}","role":{{"kind":"judge","judge":{j}}}}}"#);
        let (code, reply) = json_http(port, "POST", "/api/join", &body);
        assert_eq!(code, 200, "judge {j} join failed: {reply}");
        let tok = serde_json::from_str::<serde_json::Value>(&reply).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();
        tokens.push((j, tok));
    }

    // Spawn 5 threads (one per judge); each sends 30 presses AND retries each seq twice!
    let mut handles = Vec::new();
    for (j, tok) in tokens {
        handles.push(thread::spawn(move || {
            for seq in 1u64..=30 {
                let payload = serde_json::json!({
                    "token": tok,
                    "seq": seq,
                    "attempt": 11,
                    "input": Input::Judge {
                        judge: JudgeId::new(j).unwrap(),
                        button: JudgeButton::Point { side: Side::Red, value: 1 },
                    }
                })
                .to_string();
                let (c1, _) = json_http(port, "POST", "/api/press", &payload);
                assert_eq!(c1, 200);
                // Simulated flaky Wi-Fi retry with identical seq:
                let (c2, b2) = json_http(port, "POST", "/api/press", &payload);
                assert_eq!(c2, 200);
                assert_eq!(
                    serde_json::from_str::<serde_json::Value>(&b2).unwrap()["duplicate"],
                    true
                );
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    // Exactly 5 * 30 = 150 unique Press commands must have reached the mat!
    let press_count = sent
        .lock()
        .unwrap()
        .iter()
        .filter(|c| matches!(c, MatCommand::PhonePress { .. }))
        .count();
    assert_eq!(press_count, 150);
}
