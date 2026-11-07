//! Power cuts in the recordings. One was made on purpose: 04-tul-2 switched the box off in the first
//! tul's stage (106.023, then silence) and on again at 131.023; the operator's journal notes it. Any
//! other `Restarted` in a replay is a finding about the tracker.
mod common;

use champ_bout::{DeviceEvent, LinkEvent};
use common::replay;

/// Each from an idle or a known start. 04-tul-1 opens on a bout ended before the recording (1:32 with
/// votes 0-0-4, its `D4` not in it); its first clear is at 25.373.
const WINDOWS: [(&str, u32); 11] = [
    ("01-start", 0),
    ("02-modes", 0),
    ("03-sparring-1", 0),
    ("03-sparring-2", 0),
    ("03-sparring-3", 0),
    ("03-sparring-4", 0),
    ("03-sparring-5", 0),
    ("04-tul-1", 25_000),
    ("04-tul-2", 0),
    ("05-trad", 0),
    ("06-team", 0),
];

const POWER_ON_IN_04_TUL_2_MS: u32 = 131_023;

fn restarts(name: &str, from_ms: u32, to_ms: u32) -> usize {
    replay(name, from_ms, to_ms)
        .events
        .iter()
        .filter(|e| **e == DeviceEvent::Link(LinkEvent::Restarted))
        .count()
}

#[test]
fn the_one_power_cut_recorded_is_the_one_restart() {
    for (name, from_ms) in WINDOWS {
        let expected = usize::from(name == "04-tul-2");
        assert_eq!(restarts(name, from_ms, u32::MAX), expected, "{name}");
    }
    let at = POWER_ON_IN_04_TUL_2_MS;
    assert_eq!(restarts("04-tul-2", 0, at), 0);
    assert_eq!(restarts("04-tul-2", 0, at + 1), 1, "at the power-on frame");
}
