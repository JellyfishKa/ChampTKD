//! Power cuts in the recordings, each replayed whole from its start. Any `Restarted` not listed here
//! is a finding about the tracker.
mod common;

use champ_bout::{DeviceEvent, LinkEvent};
use common::replay;

const FIXTURES: [&str; 11] = [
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

/// Where a power-on frame reads as a reset, and why.
const RESTARTS: [(&str, u32); 2] = [
    // A real cut, made on purpose: the box was switched off in the first tul's stage (106.023, then
    // silence) and on again here; the operator's journal notes it.
    ("04-tul-2", 131_023),
    // A known false prompt: the recording opens on a bout ended before it (1:32, votes 0-0-4), whose
    // `D4` it does not hold, so its clear here reads as a cut. It costs a press, never a result.
    ("04-tul-1", 25_373),
];

fn restarts(name: &str, to_ms: u32) -> usize {
    replay(name, 0, to_ms)
        .events
        .iter()
        .filter(|e| **e == DeviceEvent::Link(LinkEvent::Restarted))
        .count()
}

#[test]
fn the_recordings_restart_where_listed_and_nowhere_else() {
    for name in FIXTURES {
        let listed = RESTARTS.iter().filter(|(n, _)| *n == name).count();
        assert_eq!(restarts(name, u32::MAX), listed, "{name}");
    }
    for (name, at) in RESTARTS {
        assert_eq!(restarts(name, at), 0, "{name} before {at}");
        assert_eq!(restarts(name, at + 1), 1, "{name} at {at}");
    }
}
