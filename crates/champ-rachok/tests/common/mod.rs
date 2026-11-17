//! Loads the anonymised recordings in `tests/fixtures`.
#![allow(dead_code)]

use champ_bout::guesses::SIDE_A_IS_RED;
use champ_bout::{BoutState, DeviceEvent, Mode, SideState, SoundCue};
use champ_rachok::{Frame, Parser, SideCells, StateFrame, Tracker};

const MAGIC: &[u8; 8] = b"RACHOKF1";

/// One USB packet of a recording.
pub struct Chunk {
    pub at_ms: u32,
    pub to_device: bool,
    pub bytes: Vec<u8>,
}

pub fn load(name: &str) -> Vec<Chunk> {
    let path = format!("{}/tests/fixtures/{name}.bin", env!("CARGO_MANIFEST_DIR"));
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    assert_eq!(&data[..8], MAGIC, "{name}: not a fixture");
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

/// Every frame the parser finds in the device-to-PC bytes, fed packet by packet.
pub fn device_frames(name: &str) -> Vec<Frame> {
    let mut parser = Parser::new();
    let mut out = Vec::new();
    for chunk in load(name).iter().filter(|c| !c.to_device) {
        parser.feed(&chunk.bytes, &mut out);
    }
    out
}

/// The PC-to-device bytes cut into frames: `B1` is 50 bytes, `B2` is 21.
pub fn pc_frames(name: &str) -> Vec<Vec<u8>> {
    let bytes: Vec<u8> = load(name)
        .into_iter()
        .filter(|c| c.to_device)
        .flat_map(|c| c.bytes)
        .collect();
    let mut frames = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let len = match bytes[at] {
            0xB1 => 50,
            _ => 21,
        };
        let end = (at + len).min(bytes.len());
        frames.push(bytes[at..end].to_vec());
        at = end;
    }
    frames
}

/// What a stretch of a recording came to.
pub struct Replay {
    pub states: Vec<BoutState>,
    pub sounds: Vec<SoundCue>,
    pub events: Vec<DeviceEvent>,
}

/// Device-to-PC chunks in the window, through Parser and Tracker with the recorded stamps; a final
/// tick two seconds later, so that a stopped timer reads stopped.
pub fn replay(name: &str, from_ms: u32, to_ms: u32) -> Replay {
    let mut parser = Parser::new();
    let mut tracker = Tracker::new();
    let mut events = Vec::new();
    let mut frames = Vec::new();
    let mut last_at = u64::from(from_ms);
    for chunk in load(name)
        .iter()
        .filter(|c| !c.to_device && (from_ms..to_ms).contains(&c.at_ms))
    {
        last_at = u64::from(chunk.at_ms);
        parser.feed(&chunk.bytes, &mut frames);
        for frame in frames.drain(..) {
            tracker.on_frame(&frame, last_at, &mut events);
        }
    }
    tracker.tick(last_at + 2_000, &mut events);
    collect(events)
}

/// Sorts events into the three lists of a `Replay`.
pub fn collect(events: Vec<DeviceEvent>) -> Replay {
    let states = events
        .iter()
        .filter_map(|e| match e {
            DeviceEvent::State(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    let sounds = events
        .iter()
        .filter_map(|e| match e {
            DeviceEvent::Sound(c) => Some(*c),
            _ => None,
        })
        .collect();
    Replay {
        states,
        sounds,
        events,
    }
}

/// The mode byte a tul-like board sends in its round field; other boards send their number.
fn round_byte(state: &BoutState) -> u8 {
    match state.mode {
        Mode::Tul => 0x37,
        Mode::TeamTul => 0x38,
        Mode::TraditionalSparring => 0x39,
        Mode::Sparring | Mode::TeamSparring => state.round,
    }
}

/// An engine state as the device's `B0` frame. The two blinking bits are the caller's: they stay where
/// they were when a timer stops (05-trad, 03-sparring-5), and the state does not say that.
pub fn encode_like_the_device(state: &BoutState, main_bit: bool, extra_bit: bool) -> [u8; 24] {
    let side = |s: &SideState| SideCells {
        cells: s.points,
        remarks: s.remarks,
        warnings: s.warnings,
    };
    let (a, b) = if SIDE_A_IS_RED {
        (side(&state.red), side(&state.blue))
    } else {
        (side(&state.blue), side(&state.red))
    };
    StateFrame {
        minutes: state.timer.minutes,
        seconds: state.timer.seconds,
        a,
        b,
        round: round_byte(state),
        votes: [state.votes.red, state.votes.draw, state.votes.blue],
        flags: u8::from(state.flags.in_break) | u8::from(main_bit) << 1 | u8::from(extra_bit) << 2,
    }
    .encode()
}

/// `B6 n B3`, its adjacent copy, and the firmware dump after it, here as filler.
pub fn encode_sound_like_the_device(cue: SoundCue) -> Vec<u8> {
    let frame = [0xB6, cue.device_code(), 0xB3];
    let mut bytes = [frame, frame].concat();
    bytes.resize(bytes.len() + 28, 0xFF);
    bytes
}

/// cp1251 for Cyrillic capitals and space, padded with zeros.
pub fn cp1251(text: &str, len: usize) -> Vec<u8> {
    let mut out: Vec<u8> = text
        .chars()
        .map(|c| match c {
            ' ' => b' ',
            'А'..='я' => 0xC0 + (c as u32 - 'А' as u32) as u8,
            _ => panic!("not in the table: {c}"),
        })
        .collect();
    out.resize(len, 0);
    out
}
