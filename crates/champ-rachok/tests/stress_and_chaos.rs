//! Deep stress, chaos, and fuzz-style tests for `champ-rachok`:
//! - All Rachok signal types (Sparring, Extra, First Technical 9/0 toggle, Team Sparring,
//!   Tul, Team Tul, Traditional Sparring, Sound codes 0x00..=0xFF, PcRequest B2 B3,
//!   TulCounters BC..BC, Power-on resets, Unknown noise).
//! - Arbitrary byte-stream chunking invariance (1-byte, 2-byte, 7-byte, pseudo-random splits).
//! - Pathological EventQueue floods (Sound/Link/Traditional-zero/Tul-stage storms) proving
//!   O(N) non-stalling behavior and bounded memory.
//! - Multi-port flapping, stranger-port noise rejection, broken-pipe reconnects, injected reader
//!   panics, and high-rate concurrent producer/consumer with zero data loss and zero deadlocks.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use champ_bout::{
    BoutSetup, BoutState, ClockTime, DeviceCommand, DeviceEvent, DeviceRaw, JudgingDevice,
    LinkEvent, Mode, SoundCue, ROUND_PRESETS,
};
use champ_rachok::queue::HARD_OVERFLOW_CAP;
use champ_rachok::{
    EventQueue, Frame, Parser, Port, Ports, RachokDevice, SideCells, StateFrame, Tracker,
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
    fn byte(&mut self) -> u8 {
        (self.next() & 0xFF) as u8
    }
}

fn send_state(f: &StateFrame) -> Vec<u8> {
    let raw = f.encode();
    let mut v = Vec::with_capacity(55);
    v.extend_from_slice(&raw);
    v.extend_from_slice(&raw);
    v.push(0xB3);
    v.extend_from_slice(&[0xFF; 6]);
    v
}

fn send_short(frame: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(frame.len() + 31);
    v.extend_from_slice(frame);
    v.extend_from_slice(frame);
    v.resize(frame.len() + 31, 0xFF);
    v
}

fn merge_unknown(frames: Vec<Frame>) -> Vec<Frame> {
    let mut merged: Vec<Frame> = Vec::new();
    for f in frames {
        match (merged.last_mut(), f) {
            (Some(Frame::Unknown(run)), Frame::Unknown(more)) => run.extend(more),
            (_, f) => merged.push(f),
        }
    }
    merged
}

fn make_frame(
    minutes: u8,
    seconds: u8,
    round: u8,
    red: [u8; 5],
    blue: [u8; 5],
    flags: u8,
) -> StateFrame {
    StateFrame {
        minutes,
        seconds,
        a: SideCells {
            cells: red,
            remarks: 0,
            warnings: 0,
        },
        b: SideCells {
            cells: blue,
            remarks: 0,
            warnings: 0,
        },
        round,
        votes: [0, 0, 0],
        flags,
    }
}

/// 1. EventQueue must remain fast (O(N), no O(N^2) stall) and strictly memory-bounded even under
///    20,000 non-droppable Sound / Traditional-zero / alternating-Tul events.
#[test]
fn event_queue_flood_non_droppable_stays_bounded_and_fast() {
    let started = Instant::now();

    // Case A: 20,000 Sound events without consumer draining.
    let q_sound = EventQueue::new(64);
    for _ in 0..20_000 {
        q_sound.push(DeviceEvent::Sound(SoundCue::Silence));
    }
    let drained: Vec<_> = std::iter::from_fn(|| q_sound.pop()).collect();
    assert!(
        drained.len() <= HARD_OVERFLOW_CAP + 2,
        "sound flood exceeded hard cap: {}",
        drained.len()
    );
    assert!(drained
        .iter()
        .any(|e| matches!(e, DeviceEvent::Raw(DeviceRaw::EventsDropped { count }) if *count > 0)));

    // Case B: 20,000 TraditionalSparring zero-boards (historically non-droppable + O(N^2) scan).
    let q_trad = EventQueue::new(64);
    let mut zero = BoutState::blank(Mode::TraditionalSparring);
    zero.timer = ClockTime::ZERO;
    for _ in 0..20_000 {
        q_trad.push(DeviceEvent::State(zero.clone()));
    }
    // Push a final sparring state at the end and verify it is preserved.
    let mut final_st = BoutState::blank(Mode::Sparring);
    final_st.red.points = [9, 8, 7, 6, 0];
    q_trad.push(DeviceEvent::State(final_st.clone()));
    let drained_trad: Vec<_> = std::iter::from_fn(|| q_trad.pop()).collect();
    assert!(drained_trad.len() <= HARD_OVERFLOW_CAP + 2);
    assert!(drained_trad.contains(&DeviceEvent::State(final_st)));

    // Case C: 20,000 alternating Tul stages (stage 1 / stage 2) — every state was non-droppable!
    let q_tul = EventQueue::new(64);
    for i in 0..20_000u32 {
        let mut st = BoutState::blank(Mode::Tul);
        st.round = 1;
        st.timer.seconds = if i % 2 == 0 { 1 } else { 2 };
        st.red.points = [95; 5];
        q_tul.push(DeviceEvent::State(st));
    }
    let drained_tul: Vec<_> = std::iter::from_fn(|| q_tul.pop()).collect();
    assert!(drained_tul.len() <= HARD_OVERFLOW_CAP + 2);

    assert!(
        started.elapsed() < Duration::from_secs(5),
        "EventQueue flood stalled: took {:?}",
        started.elapsed()
    );
}

/// 2. Parser + Tracker must never panic on 256 KB of chaotic bytes, all 256 Sound codes,
///    all 256 round bytes, extreme field values (255), or non-monotonic timestamps.
#[test]
fn parser_and_tracker_survive_arbitrary_chaos_bytes_and_frames() {
    let mut rng = XorShift64(0xDEAD_BEEF_CAFE_BABEu64);
    let mut parser = Parser::new();
    let mut tracker = Tracker::new();
    let mut frames = Vec::new();
    let mut events = Vec::new();

    // Feed 256 KB of pseudo-random noise with injected start bytes and periodic line_quiet.
    let mut noise = vec![0u8; 256 * 1024];
    for b in &mut noise {
        *b = rng.byte();
    }
    let mut offset = 0;
    let mut t_ms = 0u64;
    while offset < noise.len() {
        let step = ((rng.next() % 17) as usize + 1).min(noise.len() - offset);
        parser.feed(&noise[offset..offset + step], &mut frames);
        offset += step;
        if rng.next().is_multiple_of(100) {
            parser.line_quiet(&mut frames);
        }
        for f in frames.drain(..) {
            // Deliberately test non-monotonic timestamps as well.
            t_ms = if rng.next().is_multiple_of(20) {
                t_ms.saturating_sub(500)
            } else {
                t_ms.saturating_add(15)
            };
            tracker.on_frame(&f, t_ms, &mut events);
        }
        if rng.next().is_multiple_of(50) {
            tracker.tick(t_ms, &mut events);
        }
        events.clear();
    }
    parser.line_quiet(&mut frames);
    frames.clear();

    // Test every single Sound code 0x00..=0xFF.
    for code in 0u8..=255 {
        tracker.on_frame(&Frame::Sound(code), t_ms, &mut events);
        t_ms = t_ms.saturating_add(5);
    }

    // Test every single round byte 0x00..=0xFF with extreme 255 values and u64::MAX timestamp.
    for round in 0u8..=255 {
        let extreme = StateFrame {
            minutes: 255,
            seconds: 255,
            a: SideCells {
                cells: [255; 5],
                remarks: 255,
                warnings: 255,
            },
            b: SideCells {
                cells: [255; 5],
                remarks: 255,
                warnings: 255,
            },
            round,
            votes: [255; 3],
            flags: 0xFF,
        };
        let encoded = extreme.encode();
        assert_eq!(StateFrame::parse(&encoded), Some(extreme));
        tracker.on_frame(&Frame::State(extreme), u64::MAX - 10, &mut events);
        tracker.tick(u64::MAX, &mut events);
        events.clear();
    }

    // After all that chaos, a clean Sparring frame must still parse and publish cleanly!
    let clean = make_frame(1, 30, 1, [5, 6, 7, 8, 0], [1, 2, 3, 4, 0], 0x02);
    let raw = send_state(&clean);
    parser.feed(&raw, &mut frames);
    assert!(frames.contains(&Frame::State(clean)));
    for f in frames.drain(..) {
        tracker.on_frame(&f, 10_000, &mut events);
    }
    let last = tracker.state().expect("tracker must recover after chaos");
    assert_eq!(last.red.points[..4], [5, 6, 7, 8]);
    assert_eq!(last.blue.points[..4], [1, 2, 3, 4]);
}

/// 3. Chunking invariance across ALL Rachok signal types combined in one stream.
#[test]
fn parser_chunk_invariance_under_all_signal_types() {
    let mut stream = Vec::new();
    // Noise prefix
    stream.extend_from_slice(&[0x12, 0x34, 0x56]);
    // Sparring regular
    stream.extend_from_slice(&send_state(&make_frame(
        1,
        59,
        1,
        [2, 1, 3, 2, 0],
        [0, 1, 0, 1, 0],
        0x02,
    )));
    // Sound: Silence (start) + Stop
    stream.extend_from_slice(&send_short(&[0xB6, 0x00, 0xB3]));
    stream.extend_from_slice(&send_short(&[0xB6, 0xD4, 0xB3]));
    // PcRequest
    stream.extend_from_slice(&send_short(&[0xB2, 0xB3]));
    // First technical toggle 9 -> 0
    stream.extend_from_slice(&send_state(&make_frame(0, 0, 9, [0; 5], [0; 5], 0x00)));
    stream.extend_from_slice(&send_state(&make_frame(
        0,
        0,
        0,
        [1, 1, 0, 0, 0],
        [0; 5],
        0x02,
    )));
    // Team sparring fight 3 with tally in cell 4
    stream.extend_from_slice(&send_state(&make_frame(
        1,
        10,
        3,
        [4, 5, 4, 5, 2],
        [3, 3, 4, 2, 1],
        0x02,
    )));
    // Tul stage 1 + TulCounters BC..BC + TulC sound
    stream.extend_from_slice(&send_state(&make_frame(
        0,
        1,
        0x37,
        [96, 94, 98, 92, 96],
        [90, 92, 94, 90, 92],
        0x00,
    )));
    let mut counters = vec![0xBC];
    counters.extend((0u8..60).map(|i| i.wrapping_mul(3)));
    counters.push(0xBC);
    stream.extend_from_slice(&counters);
    stream.extend_from_slice(&send_short(&[0xB6, 0xDC, 0xB3]));
    // TeamTul + TraditionalSparring
    stream.extend_from_slice(&send_state(&make_frame(0, 2, 0x38, [95; 5], [91; 5], 0x00)));
    stream.extend_from_slice(&send_state(&make_frame(0, 0, 0x39, [0; 5], [0; 5], 0x00)));
    stream.extend_from_slice(&send_state(&make_frame(
        1,
        5,
        0x39,
        [98, 96, 98, 94, 96],
        [92, 94, 92, 90, 92],
        0x02,
    )));

    let run_with_chunks = |chunk_sizes: &[usize]| {
        let mut p = Parser::new();
        let mut out = Vec::new();
        let mut at = 0;
        let mut idx = 0;
        while at < stream.len() {
            let step = chunk_sizes[idx % chunk_sizes.len()].min(stream.len() - at);
            p.feed(&stream[at..at + step], &mut out);
            at += step;
            idx += 1;
        }
        p.line_quiet(&mut out);
        merge_unknown(out)
    };

    let whole = run_with_chunks(&[stream.len()]);
    assert_eq!(run_with_chunks(&[1]), whole, "1-byte chunking mismatch");
    assert_eq!(run_with_chunks(&[2]), whole, "2-byte chunking mismatch");
    assert_eq!(run_with_chunks(&[7]), whole, "7-byte chunking mismatch");
    assert_eq!(
        run_with_chunks(&[1, 3, 2, 11, 5, 1, 19]),
        whole,
        "irregular chunking mismatch"
    );
}

enum ChaosStep {
    Bytes(Vec<u8>),
    BreakPipe,
    Panic,
}

struct ChaosPort {
    steps: VecDeque<ChaosStep>,
    written: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Port for ChaosPort {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(step) = self.steps.front_mut() else {
            std::thread::sleep(Duration::from_millis(10));
            return Ok(0);
        };
        match step {
            ChaosStep::Bytes(bytes) => {
                let n = bytes.len().min(buf.len()).min(3); // deliberately tiny 3-byte reads
                buf[..n].copy_from_slice(&bytes[..n]);
                bytes.drain(..n);
                if bytes.is_empty() {
                    self.steps.pop_front();
                }
                Ok(n)
            }
            ChaosStep::BreakPipe => {
                self.steps.pop_front();
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "usb unplugged"))
            }
            ChaosStep::Panic => {
                self.steps.pop_front();
                panic!("simulated serial driver panic");
            }
        }
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.written.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }
}

struct ChaosPorts {
    /// Per port name, a queue of scripts (one script per `open()` call).
    scripts: Mutex<Vec<(String, VecDeque<VecDeque<ChaosStep>>)>>,
    written: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Ports for ChaosPorts {
    fn candidates(&self) -> Vec<String> {
        self.scripts
            .lock()
            .unwrap()
            .iter()
            .map(|(n, _)| n.clone())
            .collect()
    }

    fn open(&self, name: &str) -> io::Result<Box<dyn Port>> {
        let mut guard = self.scripts.lock().unwrap();
        let (_, queue) = guard
            .iter_mut()
            .find(|(n, _)| n == name)
            .ok_or(io::ErrorKind::NotFound)?;
        let steps = queue.pop_front().ok_or(io::ErrorKind::NotFound)?;
        Ok(Box::new(ChaosPort {
            steps,
            written: self.written.clone(),
        }))
    }
}

/// 4. Multi-port discovery with noisy stranger port + BrokenPipe + reader Panic + full recovery.
#[test]
fn link_multi_port_flapping_and_panic_recovery_loses_no_final_state() {
    let written = Arc::new(Mutex::new(Vec::new()));

    // Stranger port sends garbage + single B2 B3 separated by noise (must NEVER win!).
    let stranger_script = VecDeque::from(vec![ChaosStep::Bytes(vec![
        0x41, 0x42, 0xB2, 0xB3, 0x99, 0x88, 0xB2, 0xB3, 0x77,
    ])]);

    let f1 = make_frame(1, 50, 1, [3, 2, 3, 2, 0], [1, 1, 1, 1, 0], 0x02);
    let f2 = make_frame(1, 20, 1, [8, 7, 9, 8, 0], [2, 3, 2, 3, 0], 0x00);
    let f3 = make_frame(0, 10, 2, [15, 14, 16, 15, 0], [6, 5, 6, 5, 0], 0x02);

    let open1 = VecDeque::from(vec![
        ChaosStep::Bytes(send_state(&f1)),
        ChaosStep::BreakPipe,
    ]);
    let open2 = VecDeque::from(vec![ChaosStep::Bytes(send_state(&f2)), ChaosStep::Panic]);
    let open3 = VecDeque::from(vec![ChaosStep::Bytes(send_state(&f3))]);

    let ports = Box::new(ChaosPorts {
        scripts: Mutex::new(vec![
            ("COM_STRANGER".into(), VecDeque::from(vec![stranger_script])),
            (
                "COM_RACHOK".into(),
                VecDeque::from(vec![open1, open2, open3]),
            ),
        ]),
        written,
    });

    let mut device = RachokDevice::start_with(ports, None);
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut connected_descriptions = Vec::new();
    let mut lost_count = 0usize;
    let mut reached_final = false;

    while Instant::now() < deadline {
        if let Some(ev) = device.poll() {
            match ev {
                DeviceEvent::Link(LinkEvent::Connected(info)) => {
                    connected_descriptions.push(info.description);
                }
                DeviceEvent::Link(LinkEvent::Lost) => {
                    lost_count += 1;
                }
                DeviceEvent::State(st) if st.red.points[..4] == [15, 14, 16, 15] => {
                    reached_final = true;
                    break;
                }
                _ => {}
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    assert!(
        reached_final,
        "never recovered to final frame f3 after break + panic"
    );
    assert!(
        lost_count >= 2,
        "expected >= 2 LinkEvent::Lost (broken pipe + panic), got {lost_count}"
    );
    assert!(
        connected_descriptions
            .iter()
            .all(|d| d.contains("COM_RACHOK") && !d.contains("COM_STRANGER")),
        "stranger port must never win: {connected_descriptions:?}"
    );
    // Drop must join cleanly without hanging.
    let drop_start = Instant::now();
    drop(device);
    assert!(
        drop_start.elapsed() < Duration::from_secs(2),
        "RachokDevice::drop hung"
    );
}

/// 5. High-rate concurrent producer (2,000 frames) + consumer polling + concurrent commands/queries.
#[test]
fn high_rate_concurrent_producer_consumer_no_deadlock_no_data_loss() {
    let mut bulk = Vec::with_capacity(2_000 * 55);
    for i in 1u16..=2_000 {
        let pts = (i % 100) as u8;
        let secs = (i % 60) as u8;
        let f = make_frame(
            1,
            secs,
            1,
            [pts, pts.wrapping_add(1), pts, pts, 0],
            [0, 0, 0, 0, 0],
            if i % 2 == 0 { 0x02 } else { 0x00 },
        );
        bulk.extend_from_slice(&send_state(&f));
    }
    // Final sentinel frame that MUST arrive intact.
    let sentinel = make_frame(0, 0, 2, [42, 43, 44, 45, 0], [11, 12, 13, 14, 0], 0x00);
    bulk.extend_from_slice(&send_state(&sentinel));

    struct FastBurstPort(Vec<u8>, usize);
    impl Port for FastBurstPort {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.1 >= self.0.len() {
                std::thread::sleep(Duration::from_millis(5));
                return Ok(0);
            }
            let n = (self.0.len() - self.1).min(buf.len()).min(256);
            buf[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
            self.1 += n;
            Ok(n)
        }
        fn write_all(&mut self, _bytes: &[u8]) -> io::Result<()> {
            Ok(())
        }
    }
    struct FastBurstPorts(Mutex<Option<Vec<u8>>>);
    impl Ports for FastBurstPorts {
        fn candidates(&self) -> Vec<String> {
            vec!["COM_FAST".into()]
        }
        fn open(&self, _: &str) -> io::Result<Box<dyn Port>> {
            let bytes = self
                .0
                .lock()
                .unwrap()
                .take()
                .ok_or(io::ErrorKind::NotFound)?;
            Ok(Box::new(FastBurstPort(bytes, 0)))
        }
    }

    let mut device =
        RachokDevice::start_with(Box::new(FastBurstPorts(Mutex::new(Some(bulk)))), None);
    let stop = Arc::new(AtomicBool::new(false));

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_sentinel = false;
    let mut setup_attempts = 0usize;
    while Instant::now() < deadline {
        // Interleave command() + link_status() + latency() while draining frames.
        if setup_attempts < 20 {
            let _ = device.command(DeviceCommand::SetupBout(BoutSetup::sparring(
                ROUND_PRESETS[0],
            )));
            let _ = device.link_status();
            let _ = device.latency();
            setup_attempts += 1;
        }
        if let Some(ev) = device.poll() {
            if let DeviceEvent::State(st) = ev {
                if st.red.points[..4] == [42, 43, 44, 45] && st.blue.points[..4] == [11, 12, 13, 14]
                {
                    saw_sentinel = true;
                    break;
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    stop.store(true, Ordering::Relaxed);
    assert!(
        saw_sentinel,
        "high-rate burst lost or stalled before sentinel frame"
    );
    assert!(device.latency().samples > 0);
}
