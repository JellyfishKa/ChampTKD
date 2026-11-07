//! The recordings through the tracker into a journal file and back.
mod common;

use champ_bout::{BoutSetup, DeviceEvent, Journal, JournalRecord, Mode, UnixMillis, ROUND_PRESETS};
use champ_rachok::{Parser, Tracker};
use champ_store::bout_journal::{read, JournalWriter};
use common::load;

fn events(name: &str, tracker: &mut Tracker) -> Vec<(u32, DeviceEvent)> {
    let mut parser = Parser::new();
    let mut out = Vec::new();
    for chunk in load(name).iter().filter(|c| !c.to_device) {
        let mut frames = Vec::new();
        parser.feed(&chunk.bytes, &mut frames);
        for frame in &frames {
            let mut now = Vec::new();
            tracker.on_frame(frame, u64::from(chunk.at_ms), &mut now);
            out.extend(now.into_iter().map(|e| (chunk.at_ms, e)));
        }
    }
    out
}

#[test]
fn tul_recording_survives_the_journal_file() {
    let mut tracker = Tracker::new();
    tracker.expect_mode(Mode::Tul);
    let events = events("04-tul-2", &mut tracker);

    let mut journal = Journal::new();
    journal.record_setup(
        UnixMillis(0),
        BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul),
    );
    for (at, event) in &events {
        let at = UnixMillis(i64::from(*at));
        match event {
            DeviceEvent::State(state) => {
                journal.record_snapshot(at, state.clone());
            }
            DeviceEvent::Sound(cue) => {
                journal.record_sound(at, *cue);
            }
            DeviceEvent::Raw(raw) => {
                journal.record_device_raw(at, raw.clone());
            }
            DeviceEvent::Link(link) => {
                journal.record_link(at, link.clone());
            }
        }
    }
    assert!(journal
        .records()
        .iter()
        .any(|r| matches!(r.body, champ_bout::RecordBody::DeviceRaw(_))));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tul.jnl");
    let mut writer = JournalWriter::create(&path).unwrap();
    for record in journal.records() {
        writer.append(record).unwrap();
    }
    let report = read(&path).unwrap();
    assert!(!report.torn_tail);
    let stored: Vec<JournalRecord> = report.records;
    assert_eq!(stored, journal.records());
    let replayed = Journal::replay(stored).unwrap();
    assert_eq!(replayed.derived_tul(), journal.derived_tul());
    assert!(replayed.derived_tul().is_some());
}
