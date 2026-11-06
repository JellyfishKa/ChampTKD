//! Loads the anonymised recordings in `tests/fixtures`.
#![allow(dead_code)]

use champ_rachok::{Frame, Parser};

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
