//! The anonymised hardware recordings against the parser.
mod common;

use champ_rachok::Frame;
use common::{cp1251, device_frames, load, pc_frames};

const ALL: [&str; 11] = [
    "01-start",
    "02-modes",
    "03-sparring-1",
    "03-sparring-2",
    "03-sparring-3",
    "03-sparring-4",
    "03-sparring-5",
    "04-tul-1",
    "04-tul-2",
    "05-trad",
    "06-team",
];

/// (name, B0 frames on the line, sound events, request events, BC blocks), from the decoded logs.
/// A difference is examined, not adjusted: a change here means the parser disagrees with the recording.
const COUNTS: [(&str, usize, usize, usize, usize); 11] = [
    ("01-start", 4, 0, 0, 0),
    ("02-modes", 152, 0, 0, 36),
    ("03-sparring-1", 130, 1, 45, 0),
    ("03-sparring-2", 4154, 3, 81, 0),
    ("03-sparring-3", 2376, 0, 0, 0),
    ("03-sparring-4", 7008, 7, 0, 0),
    ("03-sparring-5", 1783, 2, 1, 0),
    ("04-tul-1", 2250, 4, 0, 888),
    ("04-tul-2", 2455, 12, 0, 1237),
    ("05-trad", 7656, 19, 0, 3845),
    ("06-team", 1923, 15, 2, 231),
];

#[test]
fn parser_counts_match_the_recordings() {
    for (name, b0, sounds, requests, blocks) in COUNTS {
        let frames = device_frames(name);
        let count = |pred: fn(&Frame) -> bool| frames.iter().filter(|f| pred(f)).count();
        assert_eq!(count(|f| matches!(f, Frame::State(_))), b0, "{name} B0");
        assert_eq!(count(|f| matches!(f, Frame::Sound(_))), sounds, "{name} B6");
        assert_eq!(
            count(|f| matches!(f, Frame::PcRequest)),
            requests,
            "{name} B2"
        );
        assert_eq!(
            count(|f| matches!(f, Frame::TulCounters(_))),
            blocks,
            "{name} BC"
        );
    }
}

#[test]
fn recordings_hold_no_unexplained_bytes() {
    for name in ALL {
        let unknown: Vec<_> = device_frames(name)
            .into_iter()
            .filter(|f| matches!(f, Frame::Unknown(_)))
            .collect();
        // A recording may start or end inside a frame.
        assert!(unknown.len() <= 4, "{name}: {unknown:x?}");
    }
}

#[test]
fn pc_frames_hold_only_the_invented_text() {
    let red = cp1251("КРАСНЫЙ ТЕСТ", 20);
    let blue = cp1251("СИНИЙ ТЕСТ", 20);
    for name in ALL {
        for frame in pc_frames(name) {
            if frame[0] == 0xB1 {
                assert_eq!(frame.len(), 50, "{name}");
                assert_eq!(&frame[1..21], &red[..], "{name}");
                assert_eq!(&frame[21..41], &blue[..], "{name}");
            } else {
                assert_eq!(
                    (frame[0], frame.len()),
                    (0xB2, 21),
                    "{name}: only B1 and B2 go to the device"
                );
            }
        }
    }
}

#[test]
fn device_streams_hold_no_words() {
    // Outside whole frames (numbers by layout) nothing may read as cp1251 text: four letters in a row,
    // at least two different. Same-value runs are tul cells and filler in the dump.
    for name in ALL {
        for frame in device_frames(name) {
            if let Frame::Unknown(bytes) = frame {
                assert!(
                    !bytes
                        .windows(4)
                        .any(|w| w.iter().all(|b| (0xC0..0xFF).contains(b)) && w[0] != w[1]),
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn fixture_has_magic_and_ordered_time() {
    for name in ALL {
        let chunks = load(name);
        assert!(!chunks.is_empty());
        assert!(
            chunks.windows(2).all(|w| w[0].at_ms <= w[1].at_ms),
            "{name}"
        );
    }
}
