//! The recordings through parser, tracker and rules layer. Every expected value is what the device
//! showed in that recording; a failure is a finding about the tracker or the rules, never about frames.
mod common;

use champ_bout::guesses::DEVICE_POINT_STORAGE;
use champ_bout::{
    derive, derive_team_match, derive_tul, BoutSetup, BoutState, ClockTime, DeviceEvent, DeviceRaw,
    Journal, JournalRecord, LinkEvent, Mode, Outcome, Prompt, RoundKind, Side, SoundCue,
    UnixMillis, Verdict, Votes, WinBy, ROUND_PRESETS, TEAM_ROUND_PRESETS,
};
use champ_rachok::{
    EventQueue, Frame, Parser, SideCells, SilenceWatch, StateFrame, Tracker, LINE_QUIET_MS,
    READ_TIMEOUT_MS, SILENCE_LOST_MS,
};
use champ_store::bout_journal::{read, JournalWriter};
use common::{device_frames, load, replay};

const WHOLE: (u32, u32) = (0, u32::MAX);

fn sparring() -> BoutSetup {
    BoutSetup::sparring(ROUND_PRESETS[0])
}

fn v(red: u8, draw: u8, blue: u8) -> Votes {
    Votes { red, draw, blue }
}

#[test]
fn start_power_on_is_one_state_and_no_restart() {
    let r = replay("01-start", WHOLE.0, WHOLE.1);
    assert_eq!(r.states.len(), 1);
    assert_eq!((r.states[0].timer.minutes, r.states[0].round), (2, 2));
    assert!(!r
        .events
        .iter()
        .any(|e| matches!(e, DeviceEvent::Link(LinkEvent::Restarted))));
}

#[test]
fn modes_cycle_without_a_restart_and_without_stale_votes() {
    let r = replay("02-modes", WHOLE.0, WHOLE.1);
    let seen: Vec<_> = r.states.iter().map(|s| s.mode).collect();
    for mode in [
        Mode::Tul,
        Mode::TeamTul,
        Mode::TraditionalSparring,
        Mode::TeamSparring,
        Mode::Sparring,
    ] {
        assert!(seen.contains(&mode));
    }
    assert!(!r
        .events
        .iter()
        .any(|e| matches!(e, DeviceEvent::Link(LinkEvent::Restarted))));
    assert!(r
        .states
        .iter()
        .filter(|s| matches!(s.mode, Mode::Sparring | Mode::TeamSparring))
        .all(|s| s.votes == v(0, 0, 0)));
}

#[test]
fn sparring_three_warnings() {
    // 03-sparring-5, votes at once, D4 only by Stop
    let r = replay("03-sparring-5", 26_000, 72_000);
    let d = derive(&sparring(), DEVICE_POINT_STORAGE, &r.states);
    assert!(matches!(
        d.verdict,
        Verdict::Winner(Outcome {
            winner: Side::Blue,
            ..
        })
    ));
    assert_eq!((d.warnings, d.device_votes), ([3, 0], v(0, 0, 4)));
    assert_eq!(*r.sounds.last().unwrap(), SoundCue::Stop);
    // Three warnings on empty cards are below zero on every card, ответ заказчика in 09-judging-rules
    // item 12. Nothing else is asked of the operator: the device has stopped and its votes agree.
    assert_eq!(d.prompts.len(), 4, "{:?}", d.prompts);
    assert!(d.prompts.iter().all(|p| matches!(
        p,
        Prompt::TrueScoreBelowZero {
            side: Side::Red,
            true_points: -3,
            ..
        }
    )));
    let at_three = r.states.iter().find(|s| s.red.warnings == 3).unwrap();
    assert_eq!(at_three.votes, v(0, 0, 4));
    assert!(
        at_three.timer.total_seconds() > 92,
        "the clock keeps running"
    );
}

#[test]
fn sparring_extra_round_and_first_technical() {
    // 03-sparring-4
    let r = replay("03-sparring-4", WHOLE.0, WHOLE.1);
    let kinds: Vec<_> = r.states.iter().map(|s| s.round_kind).collect();
    let extra = kinds.iter().position(|k| *k == RoundKind::Extra).unwrap();
    let first = kinds
        .iter()
        .position(|k| *k == RoundKind::FirstTechnical)
        .unwrap();
    assert!(extra < first);
    assert_eq!(
        r.states[extra].timer,
        ClockTime {
            minutes: 1,
            seconds: 0
        }
    );
    assert_eq!(r.states[extra].round, 2);
    let d = derive(&sparring(), DEVICE_POINT_STORAGE, &r.states);
    assert_eq!(
        d.verdict,
        Verdict::Winner(Outcome {
            winner: Side::Blue,
            by: WinBy::FirstTechnical
        })
    );
    assert_eq!(d.device_votes, v(0, 2, 2));
    assert_eq!(
        r.sounds.iter().filter(|c| **c == SoundCue::Silence).count(),
        6
    );
    assert_eq!(r.sounds.last(), Some(&SoundCue::Stop));
    // A lone press clears itself and ends nothing.
    assert!(r
        .states
        .iter()
        .any(|s| s.round_kind == RoundKind::FirstTechnical && s.votes == v(1, 3, 0)));
}

#[test]
fn four_handsets_middle_absent_decides_on_judges_one_to_four() {
    // Judge numbers follow assignment order; the fifth cell is not a judge in sparring.
    let mut s = BoutState::blank(Mode::Sparring);
    s.timer = ClockTime::ZERO;
    s.round = 1;
    s.red.points = [3, 3, 0, 3, 0];
    s.blue.points = [1, 1, 0, 1, 0];
    s.votes = v(3, 1, 0);
    let d = derive(&sparring(), DEVICE_POINT_STORAGE, &[s]);
    assert_eq!(d.votes, v(3, 1, 0));
    assert!(matches!(
        d.verdict,
        Verdict::Winner(Outcome {
            winner: Side::Red,
            ..
        })
    ));
}

#[test]
fn sparring_ends_and_breaks() {
    // 03-sparring-2
    let r = replay("03-sparring-2", WHOLE.0, WHOLE.1);
    assert!(r
        .states
        .iter()
        .any(|s| s.flags.in_break && s.timer == ClockTime::ZERO && s.round == 1));
    assert!(
        r.states
            .iter()
            .all(|s| s.red.points[4] == 0 && s.blue.points[4] == 0),
        "cell 5 is never a vote"
    );
    let last = r.states.last().unwrap();
    assert_eq!(
        (
            last.round,
            last.red.points[0],
            last.red.remarks,
            last.red.warnings
        ),
        (2, 6, 1, 1)
    );
}

#[test]
fn stress_keeps_the_last_frame() {
    // 03-sparring-3
    let r = replay("03-sparring-3", WHOLE.0, WHOLE.1);
    assert!(
        r.states
            .windows(2)
            .any(|w| w[1].red.points[0] >= w[0].red.points[0] + 2),
        "several points in one frame"
    );
    assert!(r.states.iter().map(|s| s.red.points[0]).max().unwrap() > 16);
}

#[test]
fn tul_first_tul_judge_five_from_the_journal() {
    // 04-tul-1
    let r = replay("04-tul-1", 25_000, u32::MAX);
    let tul = BoutSetup::sparring(ROUND_PRESETS[0])
        .with_mode(Mode::Tul)
        .with_tuls(2);
    let m = derive_tul(&tul, &r.states);
    assert_eq!(m.attempts[0].sums[0], [100, 100, 100, 100, 200]);
    assert_eq!(m.attempts[0].sums[1], [100, 100, 100, 100, 200]);
    assert_eq!(m.attempts[0].votes, v(0, 5, 0));
    assert!(m.another_tul_due);
}

#[test]
fn tul_restarted_stages_and_a_second_attempt() {
    // 04-tul-2
    let r = replay("04-tul-2", 137_000, 167_000);
    let tul = BoutSetup::sparring(ROUND_PRESETS[0])
        .with_mode(Mode::Tul)
        .with_tuls(2);
    let m = derive_tul(&tul, &r.states);
    assert_eq!(m.attempts[0].sums[0], [200; 5]);
    assert_eq!(m.attempts[1].sums[0], [200, 200, 190, 200, 200]);
    assert_eq!(m.attempts[1].sums[1], [200, 200, 190, 200, 200]);
    assert_eq!(m.attempts[1].votes, v(0, 5, 0));
    assert!(m.prompts.is_empty(), "{:?}", m.prompts);
}

#[test]
fn traditional_one_out_of_time_then_both() {
    // 05-trad
    let trad = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring);
    let red_out = replay("05-trad", 0, 7_500);
    assert_eq!(derive_tul(&trad, &red_out.states).winner, Some(Side::Blue));
    assert_eq!(red_out.states.last().unwrap().votes, v(0, 0, 5));
    assert_eq!(red_out.sounds.last(), Some(&SoundCue::TulB));
    let blue_out = replay("05-trad", 95_000, 102_500);
    assert_eq!(derive_tul(&trad, &blue_out.states).winner, Some(Side::Red));
    let both = replay("05-trad", 330_000, 339_000);
    let m = derive_tul(&trad, &both.states);
    assert_eq!(m.winner, None);
    assert!(m.another_tul_due);
    assert_eq!(both.states.last().unwrap().votes, v(0, 5, 0));
    assert_eq!(
        both.states.last().unwrap().timer,
        ClockTime {
            minutes: 0,
            seconds: 75
        }
    );
}

#[test]
fn traditional_blip_on_judge_five_does_not_decide() {
    // 05-trad 8.178
    let r = replay("05-trad", 0, 9_000);
    assert_eq!(r.states.last().unwrap().blue.points[4], 100);
}

#[test]
fn team_tul_cards_come_from_the_stage_not_the_result() {
    // 06-team 306 to 320.6
    let team_tul = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamTul);
    let r = replay("06-team", 306_000, 320_600);
    let m = derive_tul(&team_tul, &r.states);
    assert_eq!(m.attempts[0].sums[0], [100, 94, 100, 100, 100]);
    assert_eq!(m.attempts[0].sums[1], [100; 5]);
    assert_eq!(m.attempts[0].votes, v(0, 4, 1));
    assert_eq!(m.winner, None, "one vote is not a win");
    assert!(
        m.prompts.is_empty(),
        "the result frame's total is not compared: {:?}",
        m.prompts
    );
}

#[test]
fn team_match_counts_votes_and_ignores_the_devices_fifteen() {
    // 06-team 92 to 251.5
    let team = BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring);
    let r = replay("06-team", 92_000, 251_500);
    let m = derive_team_match(&team, DEVICE_POINT_STORAGE, &r.states);
    assert_eq!(m.fight_votes, vec![v(2, 2, 0), v(0, 2, 2)]);
    assert_eq!((m.tally.red, m.tally.blue), (2, 2));
    assert_eq!(m.winner, None);
    assert!(m.prompts.iter().any(|p| matches!(
        p,
        Prompt::TeamTallyDiffersFromDevice { device, .. } if device.red == 0x0F && device.blue == 0x0F
    )));
    let tally_red: Vec<_> = r
        .states
        .iter()
        .filter_map(|s| s.team.map(|t| t.red))
        .collect();
    assert!(
        tally_red.windows(2).all(|w| !(w[0] == 2 && w[1] == 0)),
        "the transient 00 is held"
    );
}

// ---- What the frames do that the engine does not, pinned so that a change is seen ----

#[test]
fn stale_votes_on_a_start_frame_reach_the_state_for_one_frame() {
    // The device's own votes of the frame after B6 00: five draws for about 80 ms, then four.
    for (name, from, stale_until, live_until) in [
        ("06-team", 40_000, 41_200, 41_300),
        ("03-sparring-1", 65_000, 66_360, 66_440),
    ] {
        let stale = replay(name, from, stale_until);
        assert_eq!(stale.states.last().unwrap().votes, v(0, 5, 0), "{name}");
        let live = replay(name, from, live_until);
        assert_eq!(live.states.last().unwrap().votes, v(0, 4, 0), "{name}");
    }
}

#[test]
fn traditional_reads_idle_until_the_first_tick_after_its_start() {
    // 05-trad 22.526 DA, 23.677 the first frame that moves. Nothing tells a start before it.
    let before = replay("05-trad", 20_700, 23_670);
    assert_eq!(before.sounds, vec![SoundCue::TulA, SoundCue::TulA]);
    let last = before.states.last().unwrap();
    assert_eq!((last.votes, last.timer), (v(0, 0, 0), ClockTime::ZERO));
    assert!(before.states.iter().all(|s| !s.flags.main_timer_running));
    let after = replay("05-trad", 20_700, 23_700);
    let moved = after.states.iter().find(|s| s.timer.seconds == 1).unwrap();
    assert_eq!(moved.votes, v(0, 5, 0));
    assert!(moved.flags.main_timer_running);
}

#[test]
fn a_break_reads_running_throughout() {
    // 03-sparring-2 198.4 to 204.8; bit 1 stops after 1.3 s and the frames with it.
    let r = replay("03-sparring-2", 198_000, 204_800);
    let in_break: Vec<_> = r.states.iter().filter(|s| s.flags.in_break).collect();
    assert!(!in_break.is_empty());
    assert!(in_break.iter().all(|s| s.flags.main_timer_running));
}

#[test]
fn the_tied_wait_reads_the_extra_timer_as_the_device_sends_it() {
    // 03-sparring-4: bit 2 blinks from 117.3 to the Start at 141.9.
    let quiet = replay("03-sparring-4", 109_000, 117_200);
    assert!(quiet.states.iter().all(|s| !s.flags.extra_timer_running));
    let blinking = replay("03-sparring-4", 109_000, 141_800);
    assert!(blinking.states.iter().any(|s| s.flags.extra_timer_running));
    assert!(blinking
        .states
        .iter()
        .all(|s| s.round_kind == RoundKind::Regular));
}

#[test]
fn a_finished_team_match_reads_in_a_break_and_running_until_the_clear() {
    // 06-team 250.520 D4, 252.056 the clear.
    let stopped = replay("06-team", 92_000, 252_000);
    assert_eq!(stopped.sounds.last(), Some(&SoundCue::Stop));
    let last = stopped.states.last().unwrap();
    assert!(last.flags.in_break && last.flags.main_timer_running);
    let cleared = replay("06-team", 92_000, 252_100);
    let last = cleared.states.last().unwrap();
    assert!(!last.flags.in_break && !last.flags.main_timer_running);
    assert_eq!(last.votes, v(0, 0, 0));
}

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

const RECORDINGS: [&str; 11] = [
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

/// Where the link rules say `Lost`, reading every recording as the reader thread does.
fn silences(name: &str) -> Vec<u64> {
    let mut parser = Parser::new();
    let mut tracker = Tracker::new();
    let mut watch = SilenceWatch::new(0, &tracker);
    let (mut events, mut frames, mut found) = (Vec::new(), Vec::new(), Vec::new());
    let mut reported = false;
    let mut now = 0;
    for chunk in load(name).iter().filter(|c| !c.to_device) {
        let at = u64::from(chunk.at_ms);
        while now + READ_TIMEOUT_MS < at {
            now += READ_TIMEOUT_MS;
            tracker.tick(now, &mut events);
            if watch.is_silent(now) && !reported {
                reported = true;
                found.push(now);
            }
        }
        now = at;
        parser.feed(&chunk.bytes, &mut frames);
        for frame in frames.drain(..) {
            tracker.on_frame(&frame, at, &mut events);
            if !matches!(frame, Frame::Unknown(_)) {
                watch.on_frame(at, &tracker);
                reported = false;
            }
        }
    }
    found
}

#[test]
fn the_only_lost_link_in_the_recordings_is_the_power_cycle() {
    // The journal of 04-tul-2: the owner switched the box off in the middle of a performance. Frames
    // stop at 122.754 and two power-on frames come at 131.023.
    for name in RECORDINGS {
        let found = silences(name);
        if name == "04-tul-2" {
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(
                (122_754 + SILENCE_LOST_MS..122_754 + SILENCE_LOST_MS + 50).contains(&found[0]),
                "{found:?}"
            );
        } else {
            assert_eq!(found, Vec::<u64>::new(), "{name}");
        }
    }
}

fn merged(frames: Vec<Frame>) -> Vec<Frame> {
    let mut out: Vec<Frame> = Vec::new();
    for frame in frames {
        match (out.last_mut(), frame) {
            (Some(Frame::Unknown(run)), Frame::Unknown(more)) => run.extend(more),
            (_, frame) => out.push(frame),
        }
    }
    out
}

#[test]
fn a_line_pause_never_falls_inside_a_real_send() {
    for name in RECORDINGS {
        let mut parser = Parser::new();
        let mut frames = Vec::new();
        let mut last = None;
        for chunk in load(name).iter().filter(|c| !c.to_device) {
            let at = u64::from(chunk.at_ms);
            if last.is_some_and(|t| at - t >= LINE_QUIET_MS) {
                parser.line_quiet(&mut frames);
            }
            last = Some(at);
            parser.feed(&chunk.bytes, &mut frames);
        }
        assert_eq!(merged(frames), merged(device_frames(name)), "{name}");
    }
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

// Line timing. 14400 8N1 is 1440 bytes a second, 38 ms a `B0` send of 55 bytes.

/// One `B0` send as the line carries it: the frame twice, the end byte, six filler bytes.
fn line_send(f: &StateFrame) -> Vec<u8> {
    let raw = f.encode();
    let mut bytes = raw.to_vec();
    bytes.extend(raw);
    bytes.push(0xB3);
    bytes.extend([0xFF; 6]);
    bytes
}

/// A short send after `prev`: the frame, then 31 bytes of the buffer it overwrote the start of.
fn sound_send(sound: u8, prev: &StateFrame) -> Vec<u8> {
    let frame = [0xB6, sound, 0xB3];
    let mut buffer = prev.encode().to_vec();
    buffer.push(0xB3);
    buffer.extend([0xFF; 6]);
    buffer[..frame.len()].copy_from_slice(&frame);
    let mut bytes = frame.to_vec();
    bytes.extend(&buffer[..31]);
    bytes
}

/// A running sparring board `at_ms` into a bout: the timer falls, a cell changes every frame.
fn frame_at(at_ms: u64) -> StateFrame {
    let empty = SideCells {
        cells: [0; 5],
        remarks: 0,
        warnings: 0,
    };
    let mut a = empty;
    a.cells[0] = (at_ms / 38 % 100) as u8;
    StateFrame {
        minutes: 1,
        seconds: 59 - (at_ms / 1000 % 60) as u8,
        a,
        b: empty,
        round: 1,
        votes: [0; 3],
        flags: (at_ms / 38 % 2) as u8 * 2,
    }
}

/// Parser and tracker over `bytes` stamped `at_ms`, events appended to `out`.
fn feed_line(
    p: &mut Parser,
    t: &mut Tracker,
    bytes: &[u8],
    at_ms: u64,
    out: &mut Vec<DeviceEvent>,
) {
    let mut frames = Vec::new();
    p.feed(bytes, &mut frames);
    for frame in frames {
        t.on_frame(&frame, at_ms, out);
    }
}

#[test]
fn recorded_peak_through_parser_and_tracker_is_cheap() {
    // Whole of 03-sparring-3 in one go, far above line rate. A second of line is 1440 bytes.
    let total: usize = load("03-sparring-3").iter().map(|c| c.bytes.len()).sum();
    let began = std::time::Instant::now();
    let r = replay("03-sparring-3", 0, u32::MAX);
    let per_line_second = began.elapsed().as_secs_f64() / (total as f64 / 1440.0);
    assert!(per_line_second < 0.05, "{per_line_second}");
    assert!(!r.states.is_empty());
}

#[test]
fn line_ceiling_for_a_minute_with_a_slow_consumer_loses_no_sound_or_link() {
    // 26 sends a second, every frame different, one sound a second, a consumer polling at 2 Hz one
    // event at a time, and a queue small enough to overflow: states may go, sounds and links may not.
    let q = EventQueue::new(64);
    let (mut p, mut t, mut out) = (Parser::new(), Tracker::new(), Vec::new());
    let (mut sounds, mut popped) = (0, Vec::new());
    for at_ms in (0..60_000u64).step_by(38) {
        let f = frame_at(at_ms);
        feed_line(&mut p, &mut t, &line_send(&f), at_ms, &mut out);
        if at_ms % 1000 < 38 {
            feed_line(&mut p, &mut t, &sound_send(0xD4, &f), at_ms, &mut out);
            sounds += 1;
        }
        if at_ms % 10_000 < 38 {
            q.push(DeviceEvent::Link(LinkEvent::Lost));
        }
        for e in out.drain(..) {
            q.push(e);
        }
        if at_ms % 500 < 38 {
            popped.extend(q.pop());
        }
    }
    popped.extend(std::iter::from_fn(|| q.pop()));
    let count = |pred: fn(&DeviceEvent) -> bool| popped.iter().filter(|e| pred(e)).count();
    assert_eq!(count(|e| matches!(e, DeviceEvent::Sound(_))), sounds);
    assert_eq!(count(|e| matches!(e, DeviceEvent::Link(_))), 6);
    assert!(
        count(|e| matches!(e, DeviceEvent::Raw(DeviceRaw::EventsDropped { .. }))) > 0,
        "the queue was meant to overflow"
    );
}
