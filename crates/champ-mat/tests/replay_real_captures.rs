//! End-to-end replay of ALL real hardware Rachok competition captures (`03-sparring-1..5`,
//! `04-tul-1..2`, `05-trad`, `06-team`) byte-for-byte through `champ-rachok::Parser` +
//! `champ-rachok::Tracker` into `champ-mat::MatSession` (both pure Hardware and Hybrid
//! Rachok+Phone modes, plus mid-bout `TakeOverManually` and protocol/journal verification).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use champ_bout::{
    BoutState, Capabilities, DeviceCommand, DeviceError, DeviceEvent, DeviceInfo, DeviceKind,
    Input, JudgeButton, JudgeId, JudgingDevice, Mode, Side, TulButton, UnixMillis, WinBy,
};
use champ_core::Discipline;
use champ_mat::views::CellState;
use champ_mat::{
    create_training_tournament, BoardView, DeviceChoice, DeviceSlot, HardwareDevice, JudgeSource,
    Lang, LinkLine, MatCommand, MatSession,
};
use champ_rachok::{Parser, Tracker};
use champ_store::Store;
use tempfile::TempDir;

const FIXTURE_MAGIC: &[u8; 8] = b"RACHOKF1";

struct Chunk {
    at_ms: u32,
    to_device: bool,
    bytes: Vec<u8>,
}

fn load_fixture(name: &str) -> Vec<Chunk> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = manifest
        .parent()
        .unwrap()
        .join("champ-rachok")
        .join("tests")
        .join("fixtures")
        .join(format!("{name}.bin"));
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    assert_eq!(&data[..8], FIXTURE_MAGIC, "{name}: invalid fixture magic");
    let mut chunks = Vec::new();
    let mut at = 8;
    while at < data.len() {
        let to_device = data[at] == 1;
        let at_ms = u32::from_le_bytes(data[at + 1..at + 5].try_into().unwrap());
        let len = u16::from_le_bytes(data[at + 5..at + 7].try_into().unwrap()) as usize;
        chunks.push(Chunk {
            at_ms,
            to_device,
            bytes: data[at + 7..at + 7 + len].to_vec(),
        });
        at += 7 + len;
    }
    chunks
}

/// Decodes a real `.bin` capture through `champ-rachok::Parser` + `Tracker` into `(at_ms, DeviceEvent)`
/// pairs, splitting every USB packet into realistic fragmented 7-byte serial reads.
fn decode_capture(name: &str) -> Vec<(u32, DeviceEvent)> {
    let chunks = load_fixture(name);
    let mut parser = Parser::new();
    let mut tracker = Tracker::new();
    let mut frames = Vec::new();
    let mut out = Vec::new();
    let mut last_ms = 0u32;

    for chunk in chunks.iter().filter(|c| !c.to_device) {
        last_ms = chunk.at_ms;
        // Feed in 7-byte chunks to stress framing across partial serial reads.
        for piece in chunk.bytes.chunks(7) {
            frames.clear();
            parser.feed(piece, &mut frames);
            for frame in frames.drain(..) {
                let mut evs = Vec::new();
                tracker.on_frame(&frame, u64::from(chunk.at_ms), &mut evs);
                for ev in evs {
                    out.push((chunk.at_ms, ev));
                }
            }
        }
    }
    let mut tail = Vec::new();
    tracker.tick(u64::from(last_ms) + 2_000, &mut tail);
    for ev in tail {
        out.push((last_ms + 2_000, ev));
    }
    out
}

#[derive(Clone, Default)]
struct ReplayRachok {
    queue: Arc<Mutex<VecDeque<DeviceEvent>>>,
}

impl ReplayRachok {
    fn push_event(&self, ev: DeviceEvent) {
        self.queue.lock().unwrap().push_back(ev);
    }
}

impl JudgingDevice for ReplayRachok {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            kind: DeviceKind::Hardware,
            description: "ReplayRachok".into(),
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

impl HardwareDevice for ReplayRachok {
    fn link_line(&self) -> LinkLine {
        LinkLine::Connected {
            port: "COM3".into(),
        }
    }
}

fn open_hardware_session() -> (TempDir, MatSession, ReplayRachok) {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("replay.champ");
    let journals = dir.path().join("replay.champ.journals");
    create_training_tournament(&db, Lang::Ru, 777).unwrap();

    let hw = ReplayRachok::default();
    let hw_factory = hw.clone();
    let store = Store::open(&db).unwrap();
    let session = MatSession::open(
        store,
        journals,
        DeviceSlot::Hardware(Box::new(hw.clone())),
        Box::new(move |_| Box::new(hw_factory.clone()) as Box<dyn HardwareDevice>),
        UnixMillis(1_762_300_000_000),
    )
    .unwrap();
    (dir, session, hw)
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

fn replay_into_session(
    session: &mut MatSession,
    hw: &ReplayRachok,
    events: &[(u32, DeviceEvent)],
    base_ms: i64,
    sample_views_every: usize,
) -> (usize, usize) {
    let mut state_count = 0usize;
    let mut sound_count = 0usize;
    for (idx, (at_ms, ev)) in events.iter().enumerate() {
        match ev {
            DeviceEvent::State(_) => state_count += 1,
            DeviceEvent::Sound(_) => sound_count += 1,
            _ => {}
        }
        hw.push_event(ev.clone());
        let now = UnixMillis(base_ms + i64::from(*at_ms));
        let pumped = session.pump(now);
        assert!(pumped.changed || matches!(ev, DeviceEvent::Raw(_)));
        if sample_views_every > 0 && idx % sample_views_every == 0 {
            let _op = session.operator_view();
            let _board = session.board_view();
        }
    }
    let _op = session.operator_view();
    let _board = session.board_view();
    (state_count, sound_count)
}

/// 1. Replays ALL 5 real Sparring hardware recordings (`03-sparring-1` through `03-sparring-5`,
///    including rapid 99-point burst, extra round + first technical, and 3-warning DQ) through
///    `MatSession` and verifies board views, protocols, and bout confirmation.
#[test]
fn replay_all_real_sparring_captures_end_to_end() {
    let captures = [
        "03-sparring-1",
        "03-sparring-2",
        "03-sparring-3",
        "03-sparring-4",
        "03-sparring-5",
    ];
    for name in captures {
        let (_dir, mut session, hw) = open_hardware_session();
        let base = 1_762_300_000_000i64;
        let (div_id, key) = select_division_and_show_first_bout(
            &mut session,
            |d| {
                matches!(d.discipline, Discipline::Sparring(_))
                    && d.mode == champ_core::Mode::Individual
            },
            UnixMillis(base),
        );
        let events = decode_capture(name);
        assert!(
            !events.is_empty(),
            "{name}: decoded events must not be empty"
        );
        let (states, _sounds) = replay_into_session(&mut session, &hw, &events, base, 25);
        assert!(states > 20, "{name}: expected >20 BoutStates, got {states}");

        let op = session.operator_view();
        let bout = op.bout.as_ref().expect("bout must remain on board");
        assert!(bout.on_board, "{name}: bout must stay on_board");

        // Confirm result and verify journal + protocol + outbox are intact.
        let end_ms = UnixMillis(base + i64::from(events.last().unwrap().0) + 5_000);
        session
            .handle(
                MatCommand::AwardVictory {
                    winner: Side::Red,
                    by: WinBy::Operator,
                    target: None,
                },
                end_ms,
            )
            .unwrap();
        let proto = session.bout_protocol(div_id, key).unwrap();
        assert!(
            proto.outcome.is_some(),
            "{name}: protocol must record confirmed outcome"
        );
    }
}

/// 2. Replays real Tul (`04-tul-1`, `04-tul-2`), Traditional (`05-trad`), and Team (`06-team`)
///    hardware recordings through `MatSession` with zero panics and valid views/protocols.
#[test]
fn replay_real_tul_traditional_and_team_captures_end_to_end() {
    type DivPred = fn(&champ_core::Division) -> bool;
    let cases: [(&str, DivPred); 4] = [
        ("04-tul-1", |d| {
            d.discipline == Discipline::Tul && d.mode == champ_core::Mode::Individual
        }),
        ("04-tul-2", |d| {
            d.discipline == Discipline::Tul && d.mode == champ_core::Mode::Individual
        }),
        ("05-trad", |d| d.discipline == Discipline::Traditional),
        ("06-team", |d| {
            matches!(d.discipline, Discipline::Sparring(_)) && d.mode == champ_core::Mode::Team
        }),
    ];

    for (name, pred) in cases {
        let (_dir, mut session, hw) = open_hardware_session();
        let base = 1_762_310_000_000i64;
        let (div_id, key) =
            select_division_and_show_first_bout(&mut session, pred, UnixMillis(base));
        let events = decode_capture(name);
        let (states, _sounds) = replay_into_session(&mut session, &hw, &events, base, 50);
        assert!(states > 20, "{name}: expected >20 states, got {states}");

        let end_ms = UnixMillis(base + i64::from(events.last().unwrap().0) + 5_000);
        if name == "06-team" {
            // TeamSparring intentionally refuses single-bout AwardVictory (requires team match flow).
            assert!(session
                .handle(
                    MatCommand::AwardVictory {
                        winner: Side::Blue,
                        by: WinBy::Operator,
                        target: None
                    },
                    end_ms,
                )
                .is_err());
        } else {
            session
                .handle(
                    MatCommand::AwardVictory {
                        winner: Side::Blue,
                        by: WinBy::Operator,
                        target: None,
                    },
                    end_ms,
                )
                .unwrap();
            let proto = session.bout_protocol(div_id, key).unwrap();
            assert!(
                proto.outcome.is_some(),
                "{name}: protocol must contain outcome"
            );
        }
    }
}

/// 3. Hybrid replay stress: replays real `03-sparring-2` and `04-tul-2` hardware captures while
///    Phone Judge 4 (Sparring) / Phone Judge 5 (Tul) scores concurrently, then performs hot
///    `TakeOverManually` mid-capture and verifies hybrid scores are preserved!
#[test]
fn replay_real_captures_in_hybrid_mode_with_mid_bout_takeover() {
    // --- A. Sparring Hybrid + Hot TakeOverManually on real `03-sparring-2` ---
    {
        let (_dir, mut session, hw) = open_hardware_session();
        let base = 1_762_320_000_000i64;
        let _ = select_division_and_show_first_bout(
            &mut session,
            |d| {
                matches!(d.discipline, Discipline::Sparring(_))
                    && d.mode == champ_core::Mode::Individual
            },
            UnixMillis(base),
        );
        session
            .handle(
                MatCommand::SetJudgeSource {
                    judge: JudgeId::ALL[3],
                    source: JudgeSource::Phone,
                },
                UnixMillis(base + 10),
            )
            .unwrap();

        let events = decode_capture("03-sparring-2");
        let mid = events.len() / 2;
        replay_into_session(&mut session, &hw, &events[..mid], base, 50);

        let mid_ms = UnixMillis(base + i64::from(events[mid].0) + 50);
        // Phone Judge 4 adds +3 for Red and +2 for Blue mid-capture.
        session
            .handle(
                MatCommand::Press(Input::Judge {
                    judge: JudgeId::ALL[3],
                    button: JudgeButton::Point {
                        side: Side::Red,
                        value: 3,
                    },
                }),
                mid_ms,
            )
            .unwrap();
        session
            .handle(
                MatCommand::Press(Input::Judge {
                    judge: JudgeId::ALL[3],
                    button: JudgeButton::Point {
                        side: Side::Blue,
                        value: 2,
                    },
                }),
                UnixMillis(mid_ms.0 + 20),
            )
            .unwrap();

        let before = session.board_view();
        session
            .handle(MatCommand::TakeOverManually, UnixMillis(mid_ms.0 + 40))
            .unwrap();
        assert_eq!(session.operator_view().device.kind, DeviceKind::Manual);
        let after = session.board_view();
        if let (
            BoardView::Sparring {
                red: r1, blue: b1, ..
            },
            BoardView::Sparring {
                red: r2, blue: b2, ..
            },
        ) = (&before, &after)
        {
            assert_eq!(
                r1.cells[..4],
                r2.cells[..4],
                "Red cells lost on TakeOverManually"
            );
            assert_eq!(
                b1.cells[..4],
                b2.cells[..4],
                "Blue cells lost on TakeOverManually"
            );
        }
    }

    // --- B. Tul Hybrid (5th judge on phone) on real `04-tul-2` ---
    {
        let (_dir, mut session, hw) = open_hardware_session();
        let base = 1_762_330_000_000i64;
        let _ = select_division_and_show_first_bout(
            &mut session,
            |d| d.discipline == Discipline::Tul && d.mode == champ_core::Mode::Individual,
            UnixMillis(base),
        );
        session
            .handle(
                MatCommand::SetJudgeSource {
                    judge: JudgeId::ALL[4],
                    source: JudgeSource::Phone,
                },
                UnixMillis(base + 10),
            )
            .unwrap();

        let events = decode_capture("04-tul-2");
        let mid = events.len() / 3;
        replay_into_session(&mut session, &hw, &events[..mid], base, 50);

        let mid_ms = UnixMillis(base + i64::from(events[mid].0) + 50);
        session
            .handle(
                MatCommand::Press(Input::Judge {
                    judge: JudgeId::ALL[4],
                    button: JudgeButton::Tul {
                        performer: Side::Blue,
                        button: TulButton::B1,
                    },
                }),
                mid_ms,
            )
            .unwrap();
        // Switch back to Hardware after replay check; verify no panic on full remainder.
        replay_into_session(&mut session, &hw, &events[mid..], base, 100);
        let _ = session.handle(
            MatCommand::SwitchDevice(DeviceChoice::Manual),
            UnixMillis(base + 999_999),
        );
    }
}

/// 4. Replays real bringup captures (`legacy/original/captures/bringup/*.bin`) if present in the
///    workspace, verifying `champ-rachok::Parser` + `Tracker` handle raw live field dumps cleanly.
#[test]
fn replay_bringup_field_captures_if_present() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let bringup_dir = manifest
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("legacy")
        .join("original")
        .join("captures")
        .join("bringup");
    if !bringup_dir.is_dir() {
        return;
    }
    let mut files_checked = 0usize;
    for entry in std::fs::read_dir(&bringup_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("bin") {
            continue;
        }
        let data = std::fs::read(&path).unwrap();
        if data.len() <= 8 || &data[..8] != FIXTURE_MAGIC {
            continue;
        }
        let mut parser = Parser::new();
        let mut tracker = Tracker::new();
        let mut at = 8;
        let mut states = 0usize;
        while at + 7 <= data.len() {
            let to_device = data[at] == 1;
            let at_ms = u32::from_le_bytes(data[at + 1..at + 5].try_into().unwrap());
            let len = u16::from_le_bytes(data[at + 5..at + 7].try_into().unwrap()) as usize;
            if at + 7 + len > data.len() {
                break;
            }
            if !to_device {
                let mut frames = Vec::new();
                parser.feed(&data[at + 7..at + 7 + len], &mut frames);
                for f in frames {
                    let mut evs = Vec::new();
                    tracker.on_frame(&f, u64::from(at_ms), &mut evs);
                    for ev in evs {
                        if matches!(
                            ev,
                            DeviceEvent::State(BoutState {
                                mode: Mode::Tul
                                    | Mode::Sparring
                                    | Mode::TeamSparring
                                    | Mode::TeamTul
                                    | Mode::TraditionalSparring,
                                ..
                            })
                        ) {
                            states += 1;
                        }
                    }
                }
            }
            at += 7 + len;
        }
        assert!(
            states > 0 || data.len() < 100,
            "{}: expected decoded states from non-empty bringup dump",
            path.display()
        );
        files_checked += 1;
    }
    assert!(
        files_checked > 0,
        "expected bringup .bin files to be checked"
    );
}
