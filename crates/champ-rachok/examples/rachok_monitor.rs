//! Bring-up tool for the judging box: finds it the way the program does, prints everything it says
//! with the time since the last byte on the line, and can save the raw bytes as a recording.
//!
//! `--send-setup` and `--send-restore` write to the box for the capture check (Task 13). They exist
//! here only; the library has no path to them. Names in a setup are invented, never read from a file.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use champ_bout::guesses::DEVICE_APPLIES_RESTORE;
use champ_bout::{
    BoutSetup, BoutState, DeviceEvent, JudgingDevice, LinkEvent, Mode, ROUND_PRESETS,
};
use champ_rachok::{
    encode_restore, setup_frame, LinkStatus, Port, Ports, RachokDevice, SerialPorts, SideCells,
    StateFrame,
};

const HELP: &str = "\
rachok_monitor - watch what the judging box sends

  cargo run -p champ-rachok --example rachok_monitor -- [options]

  --save FILE        write the received bytes to FILE (a recording)
  --seconds N        stop after N seconds (default: until you press Ctrl+C)
  --send-setup MODE  send a test bout setup once the box is talking
                     MODE: sparring, team, tul, team-tul or trad
  --send-restore N   send a restore frame once the box is talking,
                     with the first red score set to N (0 to 175)
  --send-*           both write to the box and may change what the board shows
  --help             show this text

Each line: time since start, time since last byte from the box, what it said.
Press Ctrl+C to stop. To save under legacy/original, run from the main checkout.
";

const NO_BOX: &str = "\
No box found yet. Please check:
  1. The box is switched on.
  2. The USB cable is plugged in at both ends.
  3. The old program is closed (it keeps the port busy).
  4. The box shows up in Device Manager under \"Ports (COM & LPT)\".
Then run this again. It keeps looking, so you can also plug the box in now.";

const SILENT_BOX: &str = "\
The port is open but the box says nothing. Please check that the box is switched on
and the board is showing its start screen, then try another USB socket.";

/// Fixture format of `tests/fixtures`: this tag, then per chunk a direction byte (0 from the box,
/// 1 to the box), milliseconds since the start (u32), length (u16) and the bytes.
const RECORDING_TAG: &[u8; 8] = b"RACHOKF1";
const FIRST_RED_SCORE_MAX: u8 = 0xAF;

#[derive(Debug, PartialEq)]
struct Args {
    save: Option<PathBuf>,
    seconds: Option<u64>,
    send_setup: Option<Mode>,
    send_restore: Option<u8>,
}

enum Parsed {
    Run(Args),
    Help,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Parsed, String> {
    let mut args = args.into_iter();
    let mut out = Args {
        save: None,
        seconds: None,
        send_setup: None,
        send_restore: None,
    };
    while let Some(flag) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{flag} needs {what}"));
        match flag.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--save" => out.save = Some(PathBuf::from(value("a file name")?)),
            "--seconds" => {
                let text = value("a number")?;
                let n = text.parse().map_err(|_| format!("not a number: {text}"))?;
                out.seconds = Some(n);
            }
            "--send-setup" => out.send_setup = Some(parse_mode(&value("a mode")?)?),
            "--send-restore" => {
                let text = value("a number")?;
                let n: u8 = text.parse().map_err(|_| format!("not a number: {text}"))?;
                if n > FIRST_RED_SCORE_MAX {
                    return Err(format!("{n} is too big, use 0 to {FIRST_RED_SCORE_MAX}"));
                }
                out.send_restore = Some(n);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(Parsed::Run(out))
}

fn parse_mode(text: &str) -> Result<Mode, String> {
    match text {
        "sparring" => Ok(Mode::Sparring),
        "team" => Ok(Mode::TeamSparring),
        "tul" => Ok(Mode::Tul),
        "team-tul" => Ok(Mode::TeamTul),
        "trad" => Ok(Mode::TraditionalSparring),
        _ => Err(format!(
            "unknown mode {text}: use sparring, team, tul, team-tul or trad"
        )),
    }
}

/// A path as people write it: the verbatim prefix that `canonicalize` adds on Windows is dropped.
fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

/// A recording goes outside the repository, or under `legacy/original/`, which is never committed.
/// The folder may not exist yet: the check runs on its nearest existing ancestor, and the rest is
/// made by the caller. Returns the full path to write.
fn check_save_path(path: &Path) -> Result<PathBuf, String> {
    let file = path.file_name().ok_or("--save needs a file name")?;
    let wanted = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let mut existing = wanted;
    let mut missing = Vec::new();
    while !existing.exists() {
        let (Some(name), Some(up)) = (existing.file_name(), existing.parent()) else {
            return Err(format!("the folder {} cannot be used", wanted.display()));
        };
        missing.push(name);
        existing = if up.as_os_str().is_empty() {
            Path::new(".")
        } else {
            up
        };
    }
    let mut folder = existing
        .canonicalize()
        .map_err(|e| format!("the folder {} cannot be used: {e}", existing.display()))?;
    // `..` in the part that does not exist yet cannot be resolved, so it cannot be checked.
    if missing.iter().any(|name| *name == "..") {
        return Err(format!("{} must not contain \"..\"", wanted.display()));
    }
    folder.extend(missing.iter().rev());
    let root = folder.ancestors().find(|dir| dir.join(".git").exists());
    if let Some(root) = root {
        let allowed = root.join("legacy").join("original");
        if !folder.starts_with(&allowed) {
            return Err(format!(
                "{} is inside the project. Recordings may contain real names, so save to a folder outside the project, or under {}",
                shown(&folder),
                shown(&allowed)
            ));
        }
    }
    Ok(folder.join(file))
}

struct Tap {
    began: Instant,
    last_byte: Option<Instant>,
    save: Option<File>,
    outbox: VecDeque<Vec<u8>>,
    /// Printed once each.
    told: Vec<String>,
}

type SharedTap = Arc<Mutex<Tap>>;

fn tap(shared: &SharedTap) -> MutexGuard<'_, Tap> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Tap {
    fn record(&mut self, to_box: bool, bytes: &[u8]) {
        let Some(file) = &mut self.save else {
            return;
        };
        let at = u32::try_from(self.began.elapsed().as_millis()).unwrap_or(u32::MAX);
        for part in bytes.chunks(usize::from(u16::MAX)) {
            let mut chunk = vec![u8::from(to_box)];
            chunk.extend(at.to_le_bytes());
            chunk.extend((part.len() as u16).to_le_bytes());
            chunk.extend(part);
            // Written at once, so that a Ctrl+C loses nothing.
            if let Err(e) = file.write_all(&chunk) {
                eprintln!("Cannot write the recording: {e}. Saving stopped.");
                self.save = None;
                return;
            }
        }
    }

    /// Prints `text` the first time only.
    fn tell(&mut self, text: String) {
        if !self.told.contains(&text) {
            println!("{text}");
            self.told.push(text);
        }
    }
}

/// The real ports, seen by the device as usual, with a tap on every byte.
struct TapPorts {
    inner: SerialPorts,
    tap: SharedTap,
}

impl Ports for TapPorts {
    fn candidates(&self) -> Vec<String> {
        let names = self.inner.candidates();
        for name in &names {
            tap(&self.tap).tell(format!("Found a port that looks like the box: {name}"));
        }
        names
    }

    fn open(&self, name: &str) -> io::Result<Box<dyn Port>> {
        match self.inner.open(name) {
            Ok(port) => {
                tap(&self.tap).tell(format!("Opened {name} (14400 baud, 8N1)"));
                Ok(Box::new(TapPort {
                    inner: port,
                    tap: self.tap.clone(),
                }))
            }
            Err(e) => {
                tap(&self.tap).tell(format!(
                    "Cannot open {name}: {e}. Is another program using it?"
                ));
                Err(e)
            }
        }
    }
}

struct TapPort {
    inner: Box<dyn Port>,
    tap: SharedTap,
}

impl Port for TapPort {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let Some(bytes) = tap(&self.tap).outbox.front().cloned() else {
                break;
            };
            if bytes.first() == Some(&0xB2) {
                let state = if DEVICE_APPLIES_RESTORE {
                    "now true"
                } else {
                    "still false"
                };
                println!(
                    "Sending B2 restore; DEVICE_APPLIES_RESTORE is {state}, this is the check"
                );
            }
            // Taken off the list only once it is on the line.
            if let Err(e) = self.inner.write_all(&bytes) {
                println!(
                    "Writing {} bytes to the box failed: {e}. They stay queued for the next connection.",
                    bytes.len()
                );
                return Err(e);
            }
            let mut tap = tap(&self.tap);
            tap.outbox.pop_front();
            tap.record(true, &bytes);
            println!("Sent {} bytes to the box", bytes.len());
        }
        let n = self.inner.read(buf)?;
        if n > 0 {
            let mut tap = tap(&self.tap);
            tap.last_byte = Some(Instant::now());
            tap.record(false, &buf[..n]);
        }
        Ok(n)
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.inner.write_all(bytes)
    }
}

fn describe(event: &DeviceEvent) -> String {
    match event {
        DeviceEvent::State(s) => describe_state(s),
        DeviceEvent::Sound(cue) => format!("SOUND {cue:?}"),
        DeviceEvent::Raw(raw) => format!("RAW   {raw:?}"),
        DeviceEvent::Link(link) => format!("LINK  {link:?}"),
    }
}

fn describe_state(s: &BoutState) -> String {
    let mut flags = String::new();
    for (on, name) in [
        (s.flags.main_timer_running, " running"),
        (s.flags.extra_timer_running, " extra-timer"),
        (s.flags.in_break, " break"),
    ] {
        if on {
            flags.push_str(name);
        }
    }
    format!(
        "STATE {:?} {}:{:02} round {} red {:?} r{} w{} blue {:?} r{} w{} votes {}/{}/{}{flags}",
        s.mode,
        s.timer.minutes,
        s.timer.seconds,
        s.round,
        s.red.points,
        s.red.remarks,
        s.red.warnings,
        s.blue.points,
        s.blue.remarks,
        s.blue.warnings,
        s.votes.red,
        s.votes.draw,
        s.votes.blue,
    )
}

/// An invented setup: no name here comes from any file.
fn test_setup(mode: Mode) -> BoutSetup {
    let mut setup = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(mode);
    setup.red.name = "Test Red".into();
    setup.red.club = "Club A".into();
    setup.blue.name = "Test Blue".into();
    setup.blue.club = "Club B".into();
    setup.category = "63".into();
    setup.bout_number = 7;
    setup
}

/// A board at 1:30 in round 1 with only the first red score set.
fn test_restore(first_red_score: u8) -> Option<[u8; 21]> {
    let empty = SideCells {
        cells: [0; 5],
        remarks: 0,
        warnings: 0,
    };
    let mut a = empty;
    a.cells[0] = first_red_score;
    encode_restore(&StateFrame {
        minutes: 1,
        seconds: 30,
        a,
        b: empty,
        round: 1,
        votes: [0; 3],
        flags: 0,
    })
}

fn other_ports() -> String {
    match serialport::available_ports() {
        Ok(ports) if !ports.is_empty() => {
            let names: Vec<_> = ports.iter().map(|p| p.port_name.as_str()).collect();
            format!("Serial ports on this computer: {}", names.join(", "))
        }
        _ => "There are no serial ports on this computer at all.".to_string(),
    }
}

fn run(args: Args) -> Result<(), String> {
    let save = match &args.save {
        None => None,
        Some(path) => {
            let path = check_save_path(path)?;
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)
                    .map_err(|e| format!("cannot create {}: {e}", shown(folder)))?;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|e| format!("cannot create {}: {e}", shown(&path)))?;
            file.write_all(RECORDING_TAG)
                .map_err(|e| format!("cannot write {}: {e}", shown(&path)))?;
            println!("Saving the bytes to {}", shown(&path));
            Some(file)
        }
    };
    let began = Instant::now();
    let shared: SharedTap = Arc::new(Mutex::new(Tap {
        began,
        last_byte: None,
        save,
        outbox: VecDeque::new(),
        told: Vec::new(),
    }));
    let restore = match args.send_restore {
        None => None,
        Some(n) => Some(test_restore(n).ok_or("that value cannot be sent")?),
    };
    let mut to_send: Vec<Vec<u8>> = args
        .send_setup
        .map(|mode| setup_frame(&test_setup(mode)).to_vec())
        .into_iter()
        .chain(restore.map(|r| r.to_vec()))
        .collect();

    println!("Looking for the box. Press Ctrl+C to stop.");
    let mut device = RachokDevice::start_with(
        Box::new(TapPorts {
            inner: SerialPorts,
            tap: shared.clone(),
        }),
        None,
    );
    let mut last_latency = Instant::now();
    loop {
        let elapsed = began.elapsed();
        if args
            .seconds
            .is_some_and(|s| elapsed >= Duration::from_secs(s))
        {
            break;
        }
        while let Some(event) = device.poll() {
            // Both times are taken now, as the event is read, not when it has been formatted.
            let now = Instant::now();
            let since_byte = tap(&shared).last_byte.map_or("   -   ".to_string(), |t| {
                format!("{:6.3}s", now.saturating_duration_since(t).as_secs_f64())
            });
            println!(
                "{:8.3}s +{since_byte}  {}",
                now.duration_since(began).as_secs_f64(),
                describe(&event)
            );
            if matches!(event, DeviceEvent::Link(LinkEvent::Connected(_))) {
                tap(&shared).outbox.extend(to_send.drain(..));
            }
        }
        match device.link_status() {
            LinkStatus::Searching if elapsed > Duration::from_secs(6) => {
                let mut tap = tap(&shared);
                tap.tell(NO_BOX.to_string());
                tap.tell(other_ports());
            }
            LinkStatus::PortOpenSilent { .. } if elapsed > Duration::from_secs(10) => {
                tap(&shared).tell(SILENT_BOX.to_string());
            }
            _ => {}
        }
        if last_latency.elapsed() >= Duration::from_secs(1) {
            last_latency = Instant::now();
            print_latency(&device);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    print_latency(&device);
    Ok(())
}

/// Read to poll, over everything since the start.
fn print_latency(device: &RachokDevice) {
    let l = device.latency();
    if l.samples > 0 {
        println!(
            "latency, read to poll, since start, ms: median {} / 99% {} / worst {} ({} events).              Includes this tool's 5 ms poll and console output; excludes the FTDI timer.",
            l.p50_ms, l.p99_ms, l.max_ms, l.samples
        );
    }
}

fn main() {
    match parse_args(std::env::args().skip(1)) {
        Ok(Parsed::Help) => print!("{HELP}"),
        Ok(Parsed::Run(args)) => {
            if let Err(message) = run(args) {
                eprintln!("{message}");
                std::process::exit(1);
            }
        }
        Err(message) => {
            eprintln!("{message}\n\n{HELP}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Parsed, String> {
        parse_args(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn flags_are_read_and_bad_ones_are_named() {
        let Ok(Parsed::Run(a)) =
            args(&["--save", "x.bin", "--seconds", "5", "--send-setup", "tul"])
        else {
            panic!("parse");
        };
        assert_eq!(a.save, Some(PathBuf::from("x.bin")));
        assert_eq!((a.seconds, a.send_setup), (Some(5), Some(Mode::Tul)));
        assert!(matches!(args(&["--help"]), Ok(Parsed::Help)));
        assert!(args(&["--save"]).is_err());
        assert!(args(&["--send-restore", "200"]).is_err());
        assert!(args(&["--send-setup", "judo"]).is_err());
        assert!(args(&["--nope"]).err().unwrap().contains("--nope"));
    }

    #[test]
    fn the_help_text_is_short() {
        assert!(HELP.lines().count() <= 20);
        assert!(HELP.lines().all(|l| l.len() <= 82));
    }

    #[test]
    fn save_is_refused_inside_the_repository_except_under_legacy_original() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("a.bin");
        assert!(check_save_path(&outside).is_ok());

        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let err = check_save_path(&dir.path().join("a.bin")).unwrap_err();
        assert!(err.contains("inside the project"), "{err}");
        let deep = dir.path().join("crates");
        std::fs::create_dir(&deep).unwrap();
        assert!(check_save_path(&deep.join("a.bin")).is_err());

        let kept = dir.path().join("legacy").join("original").join("captures");
        std::fs::create_dir_all(&kept).unwrap();
        assert!(check_save_path(&kept.join("a.bin")).is_ok());
        let sibling = dir.path().join("legacy").join("original-copy");
        std::fs::create_dir_all(&sibling).unwrap();
        assert!(check_save_path(&sibling.join("a.bin")).is_err());
        // A folder that does not exist yet is judged by where it would be.
        let bringup = dir.path().join("legacy/original/captures/bringup");
        let made = check_save_path(&bringup.join("a.bin")).unwrap();
        assert!(made.ends_with(Path::new("bringup").join("a.bin")));
        assert!(!bringup.exists(), "the check itself makes nothing");
        assert!(check_save_path(&dir.path().join("new/a.bin")).is_err());
        assert!(check_save_path(&dir.path().join("legacy/original/../x/a.bin")).is_err());
        let loose = tempfile::tempdir().unwrap();
        assert!(check_save_path(&loose.path().join("new/deep/a.bin")).is_ok());
    }

    #[test]
    fn a_recorded_chunk_has_the_fixture_layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.bin");
        let mut file = File::create(&path).unwrap();
        file.write_all(RECORDING_TAG).unwrap();
        let mut tap = Tap {
            began: Instant::now(),
            last_byte: None,
            save: Some(file),
            outbox: VecDeque::new(),
            told: Vec::new(),
        };
        tap.record(false, &[0xB0, 1, 2]);
        tap.record(true, &[0xB2]);
        drop(tap);
        let data = std::fs::read(&path).unwrap();
        assert_eq!(&data[..8], RECORDING_TAG);
        assert_eq!(data[8], 0);
        assert_eq!(&data[13..15], &[3, 0]);
        assert_eq!(&data[15..18], &[0xB0, 1, 2]);
        assert_eq!((data[18], &data[23..25], data[25]), (1, &[1, 0][..], 0xB2));
        assert_eq!(data.len(), 26);
    }

    #[test]
    fn the_sends_are_whole_frames() {
        assert_eq!(setup_frame(&test_setup(Mode::Tul))[0], 0xB1);
        let restore = test_restore(9).unwrap();
        assert_eq!((restore[0], restore[20], restore[3]), (0xB2, 0xB3, 9));
        assert!(test_restore(0xB3).is_none());
    }
}
