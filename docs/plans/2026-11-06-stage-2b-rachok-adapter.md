# Stage 2b — Rachok Device Adapter Implementation Plan

**Goal:** `champ-rachok`, the one crate that knows the bytes of the «Рачок» line: a frame parser over recorded and live byte streams, a stateful tracker that turns frames into `BoutState` with the same meaning as the stage 2a engine, `B1` sending, a serial reader on its own thread behind the poll-based `JudgingDevice` trait, port discovery and reconnect, power-loss detection with a manual-mode fallback from the journal, anonymised fixtures replayed into the rules layer, and a bring-up checklist for the seven checks only the device can answer.

**Architecture:** Bytes flow one way through pure stages: `Parser` (bytes to `Frame`) then `Tracker` (`Frame` plus a millisecond stamp to `DeviceEvent`). Neither knows a thread, a port or a clock, so both run the same on a fixture and on the line. `link.rs` owns the only thread: it finds and opens the port through the `Ports` trait, feeds the parser, pushes events into a bounded `EventQueue` that never blocks, and writes queued `B1` frames while the device is idle. `RachokDevice` implements `JudgingDevice` over that queue. `serial.rs` is the only file that names the `serialport` crate. Results never come from `champ-rachok`: the rules layer in `champ-bout` reads `BoutState` snapshots, and this stage adds to it what real frames need (`derive_tul`, `Journal::state_before_restart`, `ManualDevice::take_over`, `setup_differences`, an opaque `DeviceRaw` journal record). `champ-bout` stays free of IO and of bytes.

**Tech Stack:** Rust stable (workspace from stage 0), `champ-bout` (path), `serialport = { version = "4", default-features = false }` (4.10.1 at the time of writing, MPL-2.0, allowed by `deny.toml` and `about.toml`; Windows dependencies `windows-sys`, `cfg-if`, `scopeguard`, all MIT or Apache-2.0; pure Rust, builds for both `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`; its `set_timeout` uses `ReadIntervalTimeout = MAXDWORD`, so `read` returns as soon as a byte is there, and the DCB starts with DTR disabled, the state the old program used), `thiserror`, `proptest` (dev), `champ-store` and `tempfile` (dev, journal round trips). No encoding crate: the cp1251 table the frame needs is 14 lines and has to rewrite dangerous bytes anyway. `tokio-serial` is rejected (no async anywhere in this stage); calling Win32 directly is rejected (`#![forbid(unsafe_code)]`).

**Sources and priority:** `docs/legacy/10-rachok-capture.md` is the authority on the device. Then `docs/specs/2026-11-05-champtkd-design.md` sections 4.4, 4.5 and 6, then `docs/legacy/07-firmware-analysis.md` sections 3 to 5, then `docs/legacy/03-judging-hardware.md`. Engine meaning comes from `crates/champ-bout` as committed: `types.rs`, `rules.rs`, `journal.rs`, `guesses.rs`, including the tul, traditional and team corrections from the capture. Those corrections are a prerequisite of Task 4: if `TUL_ADVANCE_BUTTON` still exists in `guesses.rs`, or the judge-5 cell does not yet carry the tally, wait for them. Where a value is unconfirmed, it is a named constant, and the question is listed at the end.

**What the frames add to the capture document.** Read from the decoded frame logs while writing this plan. Every item below shapes a task.

1. `B2` from the old program is not only in traditional sparring: `03-sparring-3` 23.807 has `B1` then `B2` in sparring mode, with the current time.
2. Flag bits 1 and 2 are a half-second phase, not a state. They change only while their timer runs, and then stick at whichever value they had: bit 1 is steadily 1 on many stopped frames, such as the tie frame at `05-trad` 338.527, and steadily 0 in other stops. A single frame's bit says nothing, either way. Running means the bit is toggling or the time is changing across recent frames; the same reasoning holds for bit 2.
3. `F2` leaves stale votes in idle frames: `02-modes` shows 2:00, round 2 with votes 0-5-0. Only a power-on and a clear show 0-0-0.
4. On the line outside a running timer `B0` is often continuous: `03-sparring-4` has 7008 `B0` in 250 s, about 14 sends a second. "Two frames a second" is the running rate, not the ceiling. The ceiling is the line itself, 1440 bytes a second, 26 sends of 55 bytes.
5. Two `B6 00` about 0.1 to 0.2 s apart are two events (`03-sparring-4` 108.919 and 109.015). What makes a `B6` a repeat is byte adjacency, not an equal value.
6. Every tul stage start first shows an all-zero board for about 100 ms (`04-tul-2` 141.885 to 141.997). Tul idle cells are 00 and traditional idle cells 64 (`02-modes` 71.270, 77.572).
7. Traditional: about 0.9 s after each autostop the judge-5 cell of a non-zeroed side blips to `61h` for about 100 ms (`05-trad` 8.178, 102.838, 190.477, 197.787, 252.378). Cause unknown; hardware item H10.
8. Team tul at stage 1: the result frame stays at 0:00, not 0:03, and judges 4 and 5 read `62h` on both sides though nobody pressed (`06-team` 319.764). Cards must come from the last stage frame, never from a result frame. Hardware item H11.
9. Team: at a fight's end the tally cell can drop to 00 for 0.6 s before showing the new value (`06-team` 220.497 to 221.105). Task 5 holds it for the display. `rules::tally_jump` already refuses the false `+4` on the return: a jump counts only at a new high of its fight, so Task 7 adds no second guard.
10. After a clear in team mode the idle frame reads 2:00, round 2 or 1:00, round 2, and the next run still goes at 1:00 (`06-team` 63.439 to 69.582, 252.040). Idle frames cannot prove team or sparring. Task 4 ranks the program's bout above them; hardware item H15. In the program a team clear is a fresh board (owner's answer).
11. `TeamTally.draws` has no cell on the device. `derive_team_match` already compares red and blue only for `TeamTallyDiffersFromDevice`.
12. A tul sum can equal a start byte: 17.6 is `B0h`, 17.8 `B2h`, 18.2 `B6h`, 18.8 `BCh`, all even and reachable by the 0.5 button, and the checksum can be `B0h` too. The recordings did not hit one (the highest in the logs is `BEh`), so the parser test builds them. The old program's parser resets on such a byte; ours must not.
13. In cp1251 `і` is `B3h`, `І` is `B2h`, `ґ` is `B4h`. A competitor's name with `і` would end a naive `B1` early, and a bout number of 179 likewise. Task 9 rewrites them.
14. The device is silent in idle, so "wait for a valid frame" cannot find a freshly powered idle box. Task 10 separates port open from `Connected`.
15. `Journal::last_state` after a power cycle is the blank power-on frame, not the bout. Task 11 reads the last snapshot before `Link(Restarted)`.
16. Traditional: Red first is the rule (owner's answer: «всегда выступать красная команда первой»), and the engine's `TraditionalStage` starts at `RedReady`. `05-trad` 101.831 and 251.370 zero Blue on a fresh board with Red still at 100: that stays a device fact, unexplained. So the tracker and `derive_tul` read both sides from the frames and do not infer who ran.

**The owner's answers of 2026-11-06 that shape this plan** (`docs/legacy/09-judging-rules.md`, items 10 to 20):

- Tul always needs 5 handsets (Task 7b). A phone app may stand in later; that is out of scope.
- Power cut: the scores, penalties, round and kind come back from the journal, and the operator is asked to set the time (Task 11).
- Team: the after-fight display uses `FightResult::judge_differences`, the effective cards of the voting judges, Red minus Blue. The owner said «думаю», so this may be revisited. A team clear is a fresh board.
- Third warning: «тут уже председатель сам останавливает, как только хотя бы 1 из них получил 3 и присуждает победу». The engine's `outcome()` is set at that moment and its phase does not change; the device's clock keeps running until `Stop`, as recorded (`03-sparring-5`). `Prompt::DisqualifyNow` from `rules::derive` is the operator's prompt, on the running frame, with the warning count. Stage 3 shows it plainly: the bout is decided, press Stop. While that loss holds, the winner's penalty over the limit stays refused.
- Typed score in traditional sparring: «Разрешить». The engine decides again after each typed card of a side out of time. `WinnerConfirmed` stays a journal fact while the engine re-decides, so stage 3 must ask for confirmation again after a typed score moves the outcome.

## Global Constraints

- License: Apache-2.0. Every dependency must have an Apache-2.0-compatible license; no GPL, AGPL or LGPL. `serialport` is MPL-2.0: file-level copyleft on its own unmodified files, allowed by `deny.toml`. `THIRD-PARTY-NOTICES.txt` is regenerated in Task 1.
- Platform: Windows 10 and 11, both `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`.
- `#![forbid(unsafe_code)]` in `champ-rachok`.
- `champ-rachok` is the only crate that knows a byte of the protocol (spec 6.1). A test greps the other crates' sources for the protocol's start bytes.
- `champ-bout` stays free of IO, threads and wall clock; additions to it are pure and additive. Its public API gains no byte concept: `DeviceRaw` carries opaque hex strings.
- No personal data in the repository. Fixtures are anonymised or invented only; a test scans them. `legacy/original/` and the raw `.pcapng` recordings are never committed; the extraction tool lives beside them and is ignored with them. Tests and examples use invented names only.
- Nothing may count presses: firmware differs between boxes (1 to 3 `Stop` presses to clear). Every decision reads frames.
- Device behaviour that is not confirmed is a `pub const` in `crates/champ-bout/src/guesses.rs` with its open question. Adapter tuning derived from the recordings (`BLINK_WINDOW_MS` and the like) lives in `tracker.rs` with the recording named in its doc comment.
- The adapter never blocks a bout: a device that ignores `B1` costs a hint on the operator's screen, nothing more. `poll` never blocks. A full queue drops old snapshots and says so, never sounds or link events.
- All repository text (commits, comments, docs, logs, signatures) is written in the owner's name only, with no attribution lines.
- Commands: `cargo test -p champ-rachok -p champ-bout -p champ-store`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check` must pass at the end of every task. Commit per task, staging by explicit path.

## Review Focus

1. A tul sum or a checksum equal to a start byte inside a `B0`: the frame is accepted whole, and an old-style reset on the inner byte would lose it. Test `start_byte_values_inside_a_frame_do_not_break_it`, Task 2.
2. A blinking bit in a single frame never means running, and a stuck bit never means running: `stuck_bit_is_not_running`, Task 4.
3. A tied final round with preset 1:00×2 against a clear to idle on preset 1:00×2: both read 1:00, round 2. Only the first is `Extra`: `extra_round_is_not_an_idle_of_the_same_shape`, Task 5.
4. The team tally drops to zero in a fight's break and comes back: `tally_drop_to_zero_in_a_break_is_held`, Task 5, and the golden `06-team` in Task 7.
5. Second tul in progress, power cut: the first tul's cards, including judge 5, which no total ever shows, come from the journal and seed manual mode: `take_over_in_a_second_tul_keeps_the_first`, Task 11.
6. A power-on frame after a bout with no end is `Restarted`; the same bytes after `D4`, after `F2`, or at program start are not: `reset_is_told_from_a_clear`, Task 11.
7. `і` in a name and bout number 179: `b1_never_holds_a_frame_byte_in_a_field`, Task 9.
8. Silence in idle is not a lost link; silence while the timer runs is: `silence_is_lost_only_while_the_timer_runs`, Task 10.
9. Queue at the line's ceiling with a stalled consumer: sounds and link events survive, the count of dropped snapshots is journaled: `overflow_drops_oldest_states_only`, Task 10.

## File Structure

```
crates/champ-rachok/
  Cargo.toml                 deps: champ-bout, serialport, thiserror; dev: proptest, champ-store, tempfile
  src/lib.rs                 forbid(unsafe_code); pub mod re-exports
  src/frame.rs               StateFrame, Frame, checksum, B0 encode and parse, restore frame encode
  src/parser.rs              Parser: start-byte hunt, repeats, filler, residue, unknown bytes
  src/tracker.rs             Tracker: frames to DeviceEvent; mode, flags, round kind, tul stages, reset
  src/outgoing.rs            cp1251, B1 frame from BoutSetup
  src/queue.rs               EventQueue: bounded, never blocks, drops oldest snapshots
  src/link.rs                Port, Ports traits; the reader thread; discovery; reconnect
  src/serial.rs              SerialPorts: the one user of the serialport crate
  src/device.rs              RachokDevice: JudgingDevice over queue and thread
  examples/rachok_monitor.rs bring-up tool: live frames, latency, optional raw save, test sends
  tests/common/mod.rs        fixture loader and replay helper
  tests/fixtures/*.bin       anonymised recordings
  tests/fixtures.rs          format, counts, anonymity scan
  tests/golden.rs            replay per recording into the rules layer
  tests/conformance.rs       engine states encoded to frames come back the same
  tests/only_module.rs       no other crate names a start byte
crates/champ-bout/src/       additive only: journal.rs, device.rs, rules.rs, setup.rs, manual.rs, guesses.rs, engine.rs
.gitattributes               crates/champ-rachok/tests/fixtures/*.bin binary
Cargo.toml                   workspace member
THIRD-PARTY-NOTICES.txt      regenerated
legacy/original/captures/tools/extract_fixtures.py   local only, git-ignored with its folder
```

---

### Task 1: Crate, serial dependency and frame layout

**Files:**
- Create: `crates/champ-rachok/Cargo.toml`, `crates/champ-rachok/src/lib.rs`, `crates/champ-rachok/src/frame.rs`, `crates/champ-rachok/tests/only_module.rs`
- Modify: `Cargo.toml` (member), `Cargo.lock`, `THIRD-PARTY-NOTICES.txt`, `crates/champ-bout/src/guesses.rs`

**Interfaces:**
- Produces:

```rust
pub const LINE_BAUD: u32 = 14_400;     // 8N1, no flow control
pub const FRAME_END: u8 = 0xB3;
pub const STATE_FRAME_LEN: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideCells { pub cells: [u8; 5], pub remarks: u8, pub warnings: u8 }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateFrame {
    pub minutes: u8, pub seconds: u8, pub a: SideCells, pub b: SideCells,
    pub round: u8, pub votes: [u8; 3], pub flags: u8,
}
impl StateFrame {
    pub fn parse(raw: &[u8]) -> Option<StateFrame>;   // exactly 24 bytes, B0 first, B3 last, checksum holds
    pub fn encode(&self) -> [u8; STATE_FRAME_LEN];
    pub fn is_power_on(&self) -> bool;                // 2:00, round 2, every cell and vote 0, flags 0
}
/// S = sum of bytes 1..=21 mod 256. S == B0 sends B1; else S - B0, and if that is B3 it sends B4.
pub fn checksum(payload: &[u8]) -> u8;
/// `B2`, 19 state bytes (time, cells, penalties, round, red and draw votes), `B3`. Only sent by Task 11's
/// const path and the bring-up tool. `None` if a value equals `B3`, which would end the frame early.
pub fn encode_restore(f: &StateFrame) -> Option<[u8; 21]>;
```

`guesses.rs`, section Open, adds three constants, each naming its capture check:

```rust
/// The device applies a restored state sent to it. Capture check 1. `false` until it is run;
/// `Capabilities::accepts_restore` of the real device reads this and nothing else does.
pub const DEVICE_APPLIES_RESTORE: bool = false;
/// A bout setup sent to an idle device changes its mode and time. Capture check 2.
pub const DEVICE_SETUP_SETS_MODE_AND_TIME: bool = false;
/// `BC` counter group index for judges 1 to 5. Capture check 3. Stored raw, never used for score.
pub const TUL_COUNTER_INDEX_TO_JUDGE: Option<[u8; 5]> = None;
```

- [ ] **Step 1: Write the failing tests** in `frame.rs`:

```rust
#[test] fn checksum_rule_and_its_escapes() {
    assert_eq!(checksum(&[0xB0]), 0xB1);         // S == B0
    assert_eq!(checksum(&[0x63]), 0xB4);         // S - B0 == B3
    assert_eq!(checksum(&[0x60]), 0xB0);         // B0 is a legal checksum
    assert_eq!(checksum(&[0x02, 0x02]), 0x54);   // the power-on frame
}
#[test] fn power_on_frame_bytes() {
    let raw = [0xB0, 2, 0, 0,0,0,0,0, 0,0, 0,0,0,0,0, 0,0, 2, 0,0,0, 0, 0x54, 0xB3];
    let f = StateFrame::parse(&raw).unwrap();
    assert!(f.is_power_on());
    assert_eq!(f.encode(), raw);
}
#[test] fn layout_matches_the_capture() {
    let mut raw = [0u8; 24];
    raw[0] = 0xB0; raw[1] = 1; raw[2] = 28; raw[3] = 6; raw[4] = 3; raw[8] = 1; raw[9] = 1; raw[15] = 1;
    raw[17] = 1; raw[18] = 2; raw[19] = 2; raw[21] = 2;
    raw[22] = checksum(&raw[1..22]); raw[23] = 0xB3;
    let f = StateFrame::parse(&raw).unwrap();
    assert_eq!((f.minutes, f.seconds, f.round, f.flags), (1, 28, 1, 2));
    assert_eq!(f.a.cells, [6, 3, 0, 0, 0]);
    assert_eq!((f.a.remarks, f.a.warnings, f.b.remarks, f.b.warnings), (1, 1, 1, 0));
    assert_eq!(f.votes, [2, 2, 0]);
}
#[test] fn bad_checksum_or_end_is_refused() {
    let mut raw = StateFrame::parse(&power_on()).unwrap().encode();
    raw[22] ^= 1; assert!(StateFrame::parse(&raw).is_none());
    let mut raw = power_on(); raw[23] = 0xFF; assert!(StateFrame::parse(&raw).is_none());
    assert!(StateFrame::parse(&power_on()[..23]).is_none());
}
#[test] fn restore_frame_layout_matches_the_recording() {
    // 03-sparring-3 23.807, values shortened: time, cells, penalties, round, two votes.
    let mut f = StateFrame::parse(&power_on()).unwrap();
    f.minutes = 1; f.seconds = 46; f.a.cells[0] = 20; f.a.cells[1] = 3; f.round = 2;
    let raw = encode_restore(&f).unwrap();
    assert_eq!((raw[0], raw[1], raw[2], raw[3], raw[4], raw[20]), (0xB2, 1, 46, 20, 3, 0xB3));
    assert_eq!(raw[18], 2);
    f.a.cells[4] = 0xB3;
    assert_eq!(encode_restore(&f), None);
}
```

and `tests/only_module.rs`:

```rust
//! Spec 6.1: no other crate knows the bytes.
#[test] fn no_other_crate_names_a_start_byte() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut hits = vec![];
    for dir in ["crates/champ-bout/src", "crates/champ-core/src", "crates/champ-store/src", "apps/desktop/src-tauri/src"] {
        visit(&root.join(dir), &mut |path, text| {
            for needle in ["0xB0", "0xB1", "0xB2", "0xB3", "0xB6", "0xBC"] {
                if text.contains(needle) { hits.push(format!("{}: {needle}", path.display())); }
            }
        });
    }
    assert!(hits.is_empty(), "{hits:#?}");
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-rachok`. Expected: compile errors, items not found.
- [ ] **Step 3: Implement** — crate with `license.workspace = true`, `serialport = { version = "4", default-features = false }`; `frame.rs` as specified; side A is red through `champ_bout::guesses::SIDE_A_IS_RED`, read in the tracker, not here.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-rachok` passes; `cargo deny check licenses` ok; `cargo check -p champ-rachok --target x86_64-pc-windows-msvc` and `--target i686-pc-windows-msvc` both pass; `node scripts/third-party-notices.mjs` regenerates the notices with `serialport` under MPL-2.0.
- [ ] **Step 5: Commit** — `feat(rachok): crate, line constants and state frame layout`

---

### Task 2: Frame parser

**Files:**
- Create: `crates/champ-rachok/src/parser.rs`

**Interfaces:**
- Consumes: `StateFrame`, `checksum` from Task 1.
- Produces:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    State(StateFrame),
    /// One event: a `B6 n B3` and its adjacent copy are one `Sound`.
    Sound(u8),
    /// `B2 B3`, the device asking the PC. Proof of life only; nothing answers it.
    PcRequest,
    /// `BC`, 60 bytes, `BC`.
    TulCounters(Vec<u8>),
    /// Bytes no frame explains. Flushed before the next frame. Never includes filler or residue.
    Unknown(Vec<u8>),
}
#[derive(Debug, Default)]
pub struct Parser { /* buf, pending unknown run, pending short-frame copy, residue budget */ }
impl Parser {
    pub fn new() -> Parser;
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<Frame>);
}
```

The rules, in the order the parser applies them at the head of its buffer:

1. `FF` and a stray `B3` are filler and are dropped.
2. `B0`: the candidate's end must be a real `B3` seen in the stream. The length is a validity check on what the hunt found, never a way to read ahead blindly: a candidate is a frame only if a `B3` stands 23 bytes on and the checksum holds. Otherwise the start byte joins the unknown run and the hunt moves on by **one byte**, so a truncated frame cannot swallow the good one behind it, and start-byte values inside a frame are never start bytes because a valid outer frame consumes them first. Fewer than 24 bytes available: wait.
3. `B6`: `B6 n B3`, `n != B3`. An immediately adjacent identical `B6 n B3` is its copy and is consumed. A later identical one is a new event.
4. `B2`: `B2 B3`, with the same adjacent-copy rule.
5. `BC`: a closing `BC` 61 bytes on. Anything else is not a block.
6. Anything else joins the unknown run.

After a short frame the firmware dumps 31 bytes from its buffer: the frame again, then the rest of the previous `B0` (07 section 4.2). That residue can hold `B2 B3` (a previous checksum of `B2h`) or any tail byte. For the next 28 bytes after a `B6` and 29 after a `B2`, only a checksum-valid `B0` is believed; other bytes are dropped silently, neither frames nor unknown.

- [ ] **Step 1: Write the failing tests** in `parser.rs`:

```rust
fn parse(bytes: &[u8]) -> Vec<Frame> { let mut p = Parser::new(); let mut out = vec![]; p.feed(bytes, &mut out); out }
fn idle() -> StateFrame { /* 2:00, round 2, zeros */ }
/// One `B0` send as the line carries it: frame, repeat, extra B3, FF up to 31 bytes after the frame.
fn send(f: &StateFrame) -> Vec<u8> {
    let raw = f.encode(); let mut v = raw.to_vec(); v.extend(raw); v.push(0xB3); v.extend([0xFF; 6]);
    assert_eq!(v.len(), 55); v
}
/// One short send after `prev`: the frame, then 31 bytes of the buffer it overwrote the start of.
fn short_send(frame: &[u8], prev: &StateFrame) -> Vec<u8> {
    let mut buffer = prev.encode().to_vec(); buffer.push(0xB3); buffer.extend([0xFF; 6]);
    buffer[..frame.len()].copy_from_slice(frame);
    let mut v = frame.to_vec(); v.extend(&buffer[..31]); v
}

#[test] fn one_send_is_two_state_frames_and_nothing_else() {
    assert_eq!(parse(&send(&idle())), vec![Frame::State(idle()), Frame::State(idle())]);
}
#[test] fn sound_and_its_copy_are_one_event() {
    assert_eq!(parse(&short_send(&[0xB6, 0xD4, 0xB3], &idle())), vec![Frame::Sound(0xD4)]);
}
#[test] fn two_sends_of_the_same_sound_are_two_events() {   // 03-sparring-4, 108.919 and 109.015
    let one = short_send(&[0xB6, 0x00, 0xB3], &idle());
    let bytes = [one.clone(), one].concat();
    assert_eq!(parse(&bytes), vec![Frame::Sound(0), Frame::Sound(0)]);
}
#[test] fn request_and_its_copy_are_one() {
    assert_eq!(parse(&short_send(&[0xB2, 0xB3], &idle())), vec![Frame::PcRequest]);
}
#[test] fn residue_with_a_false_request_is_not_a_frame() {
    // A previous frame whose checksum is B2h leaves `B2 B3` in the residue.
    let mut f = idle();
    while f.encode()[22] != 0xB2 { f.a.cells[0] = f.a.cells[0].wrapping_add(1); }
    assert_eq!(parse(&short_send(&[0xB6, 0x00, 0xB3], &f)), vec![Frame::Sound(0)]);
}
#[test] fn counters_block_ends_by_its_own_byte() {
    let mut block = vec![0xBC]; let mut body = vec![0u8; 60]; body[16] = 5; body[18] = 3;
    block.extend(&body); block.push(0xBC);
    assert_eq!(parse(&block), vec![Frame::TulCounters(body)]);
}
#[test] fn start_byte_values_inside_a_frame_do_not_break_it() {
    for value in [0xB0, 0xB2, 0xB3, 0xB6, 0xBC] {          // 17.6, 17.8, 17.9, 18.2, 18.8
        let mut f = idle(); f.seconds = 3; f.round = 0x37; f.a.cells = [value; 5]; f.b.cells[2] = value;
        assert_eq!(parse(&send(&f)), vec![Frame::State(f), Frame::State(f)], "{value:x}");
    }
    let mut f = idle();                                     // a checksum of B0h
    while f.encode()[22] != 0xB0 { f.a.cells[0] = f.a.cells[0].wrapping_add(1); }
    assert_eq!(parse(&f.encode()), vec![Frame::State(f)]);
}
#[test] fn truncated_frame_does_not_eat_the_next() {
    let good = idle().encode();
    let bytes = [&good[..10], &good[..]].concat();
    let frames = parse(&bytes);
    assert_eq!(frames.last(), Some(&Frame::State(idle())));
    assert!(matches!(frames[0], Frame::Unknown(_)));
}
#[test] fn bad_checksum_loses_only_that_copy() {
    let mut bytes = send(&idle()); bytes[22] ^= 1;
    let states = parse(&bytes).iter().filter(|f| matches!(f, Frame::State(_))).count();
    assert_eq!(states, 1);
}
#[test] fn stray_bytes_are_unknown_and_filler_is_not() {
    assert_eq!(parse(&[0xFF, 0xB3, 0xFF]), vec![]);
    let mut bytes = vec![0x11, 0x22]; bytes.extend(idle().encode());
    assert_eq!(parse(&bytes), vec![Frame::Unknown(vec![0x11, 0x22]), Frame::State(idle())]);
}
proptest! {
    #[test] fn random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..4096)) { parse(&bytes); }
    #[test] fn truncated_sends_never_panic(cut in 0usize..55, count in 1usize..8) {
        let mut bytes = vec![]; for _ in 0..count { bytes.extend(send(&idle())); bytes.truncate(bytes.len() - cut); }
        parse(&bytes);
    }
    #[test] fn any_chunking_gives_the_same_frames(
        cuts in proptest::collection::vec(1usize..40, 1..40),
        noise in proptest::collection::vec(any::<u8>(), 0..64),
    ) {
        let bytes = [send(&idle()), noise, short_send(&[0xB6, 0xD4, 0xB3], &idle()), send(&idle())].concat();
        let whole = parse(&bytes);
        let (mut p, mut out, mut at) = (Parser::new(), vec![], 0);
        for cut in cuts.iter().cycle() {
            if at >= bytes.len() { break; }
            let end = (at + cut).min(bytes.len());
            p.feed(&bytes[at..end], &mut out); at = end;
        }
        prop_assert_eq!(merge_unknown(out), merge_unknown(whole));
    }
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-rachok parser` → compile errors.
- [ ] **Step 3: Implement** `parser.rs`. The buffer never grows past 64 bytes of undecided head plus what `feed` was given; an unknown run longer than 256 bytes is flushed as its own `Frame::Unknown`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-rachok parser`; `PROPTEST_CASES=2000 cargo test -p champ-rachok parser`.
- [ ] **Step 5: Commit** — `feat(rachok): frame parser hunting start bytes on the line`

---

### Task 3: Fixtures from the local recordings

**Files:**
- Create: `crates/champ-rachok/tests/common/mod.rs`, `crates/champ-rachok/tests/fixtures.rs`, `crates/champ-rachok/tests/fixtures/*.bin`, `.gitattributes` entry
- Create, local only and never committed: `legacy/original/captures/tools/extract_fixtures.py`

**Interfaces:**
- Consumes: `Parser`, `Frame`.
- Produces: the fixture format and:

```rust
pub struct Chunk { pub at_ms: u32, pub to_device: bool, pub bytes: Vec<u8> }
pub fn load(name: &str) -> Vec<Chunk>;
```

Fixture format: magic `RACHOKF1`, then records of `u8` direction (0 device to PC, 1 PC to device), `u32 LE` milliseconds from the start of the recording, `u16 LE` length, the bytes. One record per USB packet, so the tracker sees the recording's real timing. No absolute time and no capture metadata go in.

The extraction runs by hand on the machine that holds the recordings. Python runs as `"C:\Program Files\PyManager\python.exe"`. The tool lives in `legacy/original/captures/tools/`, which `.gitignore` already excludes, so neither it nor the recordings can enter the repository. It must not print or store `B1` text anywhere but the replacement below:

```python
"""Extracts anonymised byte streams. Usage: extract_fixtures.py CAPTURES_DIR OUT_DIR"""
import struct, subprocess, sys, pathlib

TSHARK = r"C:\Program Files\Wireshark\tshark.exe"
RED = "КРАСНЫЙ ТЕСТ".encode("cp1251").ljust(20, b"\0")
BLUE = "СИНИЙ ТЕСТ".encode("cp1251").ljust(20, b"\0")
NAMES = ["01-start", "02-modes", "03-sparring-1", "03-sparring-2", "03-sparring-3", "03-sparring-4",
         "03-sparring-5", "04-tul-1", "04-tul-2", "05-trad", "06-team"]

def packets(path):
    cmd = [TSHARK, "-r", str(path), "--disable-protocol", "ftdi-ft", "-T", "fields", "-e", "frame.time_relative",
           "-e", "usb.endpoint_address", "-e", "usb.capdata"]
    out = subprocess.run(cmd, capture_output=True, text=True, encoding="ascii", errors="replace").stdout
    for line in out.splitlines():
        parts = line.split("\t")
        if len(parts) >= 3 and parts[2]:
            yield float(parts[0]), int(parts[1], 0), bytes.fromhex(parts[2].replace(":", ""))

def anonymise(data, originals):
    """Same length: every `B1` frame's 40 text bytes become the invented text."""
    data, at = bytearray(data), 0
    while (at := data.find(0xB1, at)) != -1:
        if at + 50 <= len(data) and data[at + 49] == 0xB3:
            originals.append(bytes(data[at + 1:at + 41]))
            data[at + 1:at + 41] = RED + BLUE
            at += 50
        else:
            raise SystemExit("B1 split across USB packets: join them before anonymising")
    return bytes(data)

def main(src, dst):
    for name in NAMES:
        out, originals = bytearray(b"RACHOKF1"), []
        for t, ep, data in packets(pathlib.Path(src) / f"{name}.pcapng"):
            if ep & 0x80:   # FTDI: 2 modem status bytes at the start of every 64-byte packet
                data = b"".join(data[i + 2:i + 64] for i in range(0, len(data), 64))
                direction = 0
            else:
                data, direction = anonymise(data, originals), 1
            if data:
                out += struct.pack("<BIH", direction, int(t * 1000), len(data)) + data
        for text in originals:
            for part in text.split(b"\0"):
                if len(part) >= 4 and part in out:
                    raise SystemExit(f"{name}: original text survives; nothing written")
        (pathlib.Path(dst) / f"{name}.bin").write_bytes(out)

main(sys.argv[1], sys.argv[2])
```

- [ ] **Step 1: Write the failing tests** in `tests/fixtures.rs`, with `common::load`:

```rust
const ALL: [&str; 11] = ["01-start", "02-modes", "03-sparring-1", "03-sparring-2", "03-sparring-3", "03-sparring-4",
                         "03-sparring-5", "04-tul-1", "04-tul-2", "05-trad", "06-team"];

/// (name, B0 frames on the line, sound events, request events, BC blocks), from the decoded logs.
/// A difference is examined, not adjusted: a change here means the parser disagrees with the recording.
const COUNTS: [(&str, usize, usize, usize, usize); 11] = [
    ("01-start", 4, 0, 0, 0), ("02-modes", 152, 0, 0, 36), ("03-sparring-1", 130, 1, 45, 0),
    ("03-sparring-2", 4154, 3, 81, 0), ("03-sparring-3", 2376, 0, 0, 0), ("03-sparring-4", 7008, 7, 0, 0),
    ("03-sparring-5", 1783, 2, 1, 0), ("04-tul-1", 2250, 4, 0, 888), ("04-tul-2", 2455, 12, 0, 1237),
    ("05-trad", 7656, 19, 0, 3845), ("06-team", 1923, 15, 2, 231),
];

#[test] fn parser_counts_match_the_recordings() {
    for (name, b0, sounds, requests, blocks) in COUNTS {
        let frames = device_frames(name);
        let count = |pred: fn(&Frame) -> bool| frames.iter().filter(|f| pred(f)).count();
        assert_eq!(count(|f| matches!(f, Frame::State(_))), b0, "{name} B0");
        assert_eq!(count(|f| matches!(f, Frame::Sound(_))), sounds, "{name} B6");
        assert_eq!(count(|f| matches!(f, Frame::PcRequest)), requests, "{name} B2");
        assert_eq!(count(|f| matches!(f, Frame::TulCounters(_))), blocks, "{name} BC");
    }
}
#[test] fn recordings_hold_no_unexplained_bytes() {
    for name in ALL {
        let unknown: Vec<_> = device_frames(name).into_iter().filter(|f| matches!(f, Frame::Unknown(_))).collect();
        assert!(unknown.len() <= 4, "{name}: {unknown:x?}");   // a recording may start or end inside a frame
    }
}
#[test] fn pc_frames_hold_only_the_invented_text() {
    let red = cp1251("КРАСНЫЙ ТЕСТ", 20); let blue = cp1251("СИНИЙ ТЕСТ", 20);
    for name in ALL {
        for frame in pc_frames(name) {
            if frame[0] == 0xB1 {
                assert_eq!(frame.len(), 50, "{name}");
                assert_eq!(&frame[1..21], &red[..], "{name}");
                assert_eq!(&frame[21..41], &blue[..], "{name}");
            } else {
                assert_eq!((frame[0], frame.len()), (0xB2, 21), "{name}: only B1 and B2 go to the device");
            }
        }
    }
}
#[test] fn device_streams_hold_no_words() {
    // Outside whole frames (numbers by layout) nothing may read as cp1251 text: four letters in a row,
    // at least two different. Same-value runs are tul cells and filler in the dump.
    for name in ALL {
        for frame in device_frames(name) {
            if let Frame::Unknown(bytes) = frame {
                assert!(!bytes.windows(4).any(|w| w.iter().all(|b| (0xC0..0xFF).contains(b)) && w[0] != w[1]), "{name}");
            }
        }
    }
}
#[test] fn fixture_has_magic_and_ordered_time() {
    for name in ALL {
        let chunks = load(name);
        assert!(!chunks.is_empty());
        assert!(chunks.windows(2).all(|w| w[0].at_ms <= w[1].at_ms), "{name}");
    }
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-rachok --test fixtures` → missing files.
- [ ] **Step 3: Implement** — save the tool, run it with `OUT_DIR = crates/champ-rachok/tests/fixtures`, add `crates/champ-rachok/tests/fixtures/*.bin binary` to `.gitattributes` (the root has `* text=auto`). Total about 1.2 MB. Add `common/mod.rs`. If `parser_counts_match_the_recordings` disagrees on a short-frame count, the residue rule of Task 2 is what to examine first: 07 section 4.2 describes the dump from code, and this is its first check against bytes.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-rachok --test fixtures`. Check by hand before staging: `git status` shows only `.bin` files under `tests/fixtures` and no `.pcapng`, no `legacy/original` path.
- [ ] **Step 5: Commit** — `test(rachok): anonymised byte streams from the hardware capture`

---

### Task 4: Tracker: mode, flags, idle and sparring rounds

**Files:**
- Create: `crates/champ-rachok/src/tracker.rs`

**Interfaces:**
- Consumes: `Frame`, `StateFrame`; from `champ-bout`: `BoutState`, `DeviceEvent`, `Mode`, `SoundCue::from_device_code`, `guesses::SIDE_A_IS_RED`.
- Produces:

```rust
/// Bit 1 or bit 2 blinks every half second while its timer runs and sticks when it stops (05-trad,
/// 03-sparring-5). No change for this long means stopped.
pub const BLINK_WINDOW_MS: u64 = 800;

pub struct Tracker { /* last output, latched mode, expected mode, blink memory, round machine, tul memory */ }
impl Tracker {
    pub fn new() -> Tracker;
    /// After a program restart: continue from the journal's last state (spec 4.4).
    pub fn resume(last: BoutState) -> Tracker;
    /// The mode of the selected bout. Frames that prove otherwise win; see the table.
    pub fn expect_mode(&mut self, mode: Mode);
    pub fn on_frame(&mut self, frame: &Frame, at_ms: u64, out: &mut Vec<DeviceEvent>);
    /// Called when nothing arrived, so that a stopped timer is seen without a frame.
    pub fn tick(&mut self, at_ms: u64, out: &mut Vec<DeviceEvent>);
    pub fn state(&self) -> Option<&BoutState>;
    pub fn bout_in_progress(&self) -> bool;
    /// What the device transmits regularly in this state: true while a timer runs.
    pub fn expects_traffic(&self) -> bool;
}
```

Mapping of `StateFrame` to `BoutState`. A state goes out only when it differs from the last one sent, so a blink, a repeat, and idle or continuous frames emit nothing.

| `BoutState` field | From the frame |
|---|---|
| `mode` | `37h`, `38h`, `39h` in the round field: `Tul`, `TeamTul`, `TraditionalSparring`, at once. Round 3 to 6 outside those: `TeamSparring`, proven. Idle frame round 5: `TeamSparring`. Otherwise, between `Sparring` and `TeamSparring` frames prove nothing (`06-team` 63.439): `expect_mode`, then the latch. An idle frame with stale non-zero votes is an `F2` press and clears the latch to `Sparring` unless round 5. First frame with nothing known: `Sparring`. |
| `timer` | Minutes and seconds as sent; traditional keeps seconds past 59 (0:75). |
| `red`, `blue` | Side A is red per `SIDE_A_IS_RED`. In `Sparring` cell 5 is forced to 0: the device shows round votes there in a break (`03-sparring-2` 199.6) and the engine leaves it unused. |
| `round` | The field as sent in sparring modes; attempt number in tul-like modes (Task 6). |
| `round_kind` | Task 5. |
| `votes` | As sent, except idle frames, which go out as 0-0-0: the stale `F2` votes would otherwise read as a compared board. |
| `flags.in_break` | Bit 0, steady. |
| `flags.main_timer_running` | Bit 1 toggled, or the timer value changed, across frames within `BLINK_WINDOW_MS`. Never one frame's value: the bit is a half-second phase and can stay set on stopped frames (`05-trad` 338.527). Tul and team tul stages: Task 6. |
| `flags.extra_timer_running` | Bit 2 toggled across frames within `BLINK_WINDOW_MS`, by the same reasoning. Never one frame's value. |
| `team` | Task 5. |

`Frame::Sound(code)` goes out as `DeviceEvent::Sound` in line order, `Unknown` codes as raw (Task 8). `PcRequest` only marks the link alive.

Idle means: not running, not in a break, timer above 0:00 in sparring modes, all cells and penalties zero. A round starting from idle reads `B6 00`, then round 1 with votes 0-0-0, then 0-4-0 (`03-sparring-5` 42.761 to 42.841). Round 1 on a one-round preset is the same as its idle round, so the start of a round is told by the sound and the blink, not by the number.

- [ ] **Step 1: Write the failing tests** in `tracker.rs`:

```rust
struct Feed { t: Tracker, at: u64, out: Vec<DeviceEvent> }
impl Feed {
    fn new() -> Feed { Feed { t: Tracker::new(), at: 0, out: vec![] } }
    fn frame(&mut self, f: StateFrame, dt: u64) -> &mut Feed { self.at += dt; self.t.on_frame(&Frame::State(f), self.at, &mut self.out); self }
    fn sound(&mut self, code: u8, dt: u64) -> &mut Feed { self.at += dt; self.t.on_frame(&Frame::Sound(code), self.at, &mut self.out); self }
    fn tick(&mut self, dt: u64) -> &mut Feed { self.at += dt; self.t.tick(self.at, &mut self.out); self }
    fn states(&self) -> Vec<&BoutState> { self.out.iter().filter_map(|e| match e { DeviceEvent::State(s) => Some(s), _ => None }).collect() }
    fn last(&self) -> &BoutState { *self.states().last().unwrap() }
}
fn fr(minutes: u8, seconds: u8, round: u8) -> StateFrame { /* zeros otherwise */ }

#[test] fn unchanged_frames_emit_nothing() {
    let mut f = Feed::new();
    for _ in 0..50 { f.frame(fr(2, 0, 2), 20); }
    assert_eq!(f.states().len(), 1);
}
#[test] fn idle_shows_the_engine_start_of_bout() {
    let mut f = Feed::new(); f.frame(fr(2, 0, 2), 0);
    let s = f.last();
    assert_eq!((s.mode, s.timer, s.round), (Mode::Sparring, ClockTime { minutes: 2, seconds: 0 }, 2));
    assert_eq!(s.votes, Votes { red: 0, draw: 0, blue: 0 });
    assert!(!s.flags.main_timer_running);
}
#[test] fn modes_come_from_the_round_field() {
    for (byte, mode) in [(0x37, Mode::Tul), (0x38, Mode::TeamTul), (0x39, Mode::TraditionalSparring)] {
        let mut f = Feed::new(); f.frame(fr(0, 0, byte), 0);
        assert_eq!(f.last().mode, mode);
        assert_ne!(f.last().round, byte, "the attempt number, not the mode code");
    }
    let mut f = Feed::new(); f.frame(fr(1, 0, 5), 0);
    assert_eq!(f.last().mode, Mode::TeamSparring);
}
#[test] fn stale_votes_in_idle_do_not_reach_the_state() {   // 02-modes 84.050
    let mut idle = fr(2, 0, 2); idle.votes = [0, 5, 0];
    let mut f = Feed::new(); f.frame(idle, 0);
    assert_eq!(f.last().votes, Votes { red: 0, draw: 0, blue: 0 });
}
#[test] fn expected_mode_decides_only_what_frames_cannot() {
    let mut f = Feed::new(); f.t.expect_mode(Mode::TeamSparring); f.frame(fr(2, 0, 2), 0);
    assert_eq!(f.last().mode, Mode::TeamSparring);
    let mut f = Feed::new(); f.t.expect_mode(Mode::TeamSparring); f.frame(fr(0, 0, 0x37), 0);
    assert_eq!(f.last().mode, Mode::Tul);
}
#[test] fn stuck_bit_is_not_running() {
    let mut stuck = fr(0, 40, 1); stuck.flags = 0x02;
    let mut f = Feed::new();
    f.frame(stuck, 0).frame(stuck, 500).frame(stuck, 500).tick(1000);
    assert!(!f.last().flags.main_timer_running);
}
#[test] fn one_frame_with_a_bit_set_is_not_running() {       // 05-trad 338.527, a stopped tie frame with flags 02
    let mut tie = fr(0, 75, 0x39); tie.flags = 0x02; tie.votes = [0, 5, 0];
    let mut f = Feed::new(); f.frame(tie, 0);
    assert!(!f.last().flags.main_timer_running);
    let mut extra = fr(1, 20, 1); extra.flags = 0x04;
    let mut f = Feed::new(); f.frame(extra, 0).frame(extra, 500).tick(1000);
    assert!(!f.last().flags.extra_timer_running);
}
#[test] fn blinking_bit_is_running_and_the_blink_emits_nothing() {
    let mut f = Feed::new();
    let (mut on, off) = (fr(1, 50, 1), fr(1, 50, 1)); on.flags = 0x02;
    f.frame(off, 0).frame(on, 500).frame(off, 500);
    assert!(f.last().flags.main_timer_running);
    let count = f.states().len();
    f.frame(on, 500).frame(off, 500);
    assert_eq!(f.states().len(), count);
}
#[test] fn running_ends_within_the_window_without_a_frame() {
    let mut f = Feed::new(); let mut on = fr(1, 50, 1); on.flags = 2;
    f.frame(fr(1, 50, 1), 0).frame(on, 500);
    f.tick(BLINK_WINDOW_MS - 100); assert!(f.last().flags.main_timer_running);
    f.tick(200); assert!(!f.last().flags.main_timer_running);
}
#[test] fn extra_timer_is_bit_two_blinking_with_the_main_timer_still() {
    let mut f = Feed::new(); let (mut on, mut off) = (fr(1, 20, 1), fr(1, 20, 1)); on.flags = 4; off.flags = 0;
    f.frame(off, 0).frame(on, 500).frame(off, 500);
    assert!(f.last().flags.extra_timer_running);
    assert!(!f.last().flags.main_timer_running);
}
#[test] fn sparring_cell_five_never_reaches_the_state() {    // 03-sparring-2 199.6, 204.974
    let mut brk = fr(0, 0, 1); brk.flags = 1; brk.a.cells = [6, 3, 0, 0, 2];
    let mut f = Feed::new(); f.frame(brk, 0);
    assert_eq!(f.last().red.points, [6, 3, 0, 0, 0]);
    assert!(f.last().flags.in_break);
}
#[test] fn seven_new_points_in_one_frame_are_one_state() {   // 03-sparring-3
    let mut next = fr(1, 48, 2); next.a.cells[0] = 7;
    let mut f = Feed::new(); f.frame(fr(1, 48, 2), 0); let before = f.states().len();
    f.frame(next, 32);
    assert_eq!(f.states().len(), before + 1);
    assert_eq!(f.last().red.points[0], 7);
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-rachok tracker` → compile errors.
- [ ] **Step 3: Implement** the mapping table. Task 5 extends the round machine, Task 6 the tul memory.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-rachok tracker`.
- [ ] **Step 5: Commit** — `feat(rachok): tracker maps frames to bout state, mode and flags`

---

### Task 5: Tracker: extra round, first technical, breaks and team

**Files:**
- Modify: `crates/champ-rachok/src/tracker.rs`

**Interfaces:**
- Produces: the private round machine, and:

```rust
/// The tally cell can read 00 for this long at a fight's end before it shows the new value (06-team
/// 220.497 to 221.105).
pub const TALLY_SETTLE_MS: u64 = 1_500;
/// Without a toggle or a Start sound for this long, a steady round 0 is the running first technical.
/// The toggle is about 0.35 s (03-sparring-4).
pub const FIRST_TECHNICAL_SETTLED_MS: u64 = 1_000;
```

The sequence, as recorded in `03-sparring-4`:

| Device shows | Machine |
|---|---|
| Round ends, 0:00, bit 0 set, same round | `in_break`; `Regular` |
| Round ends, 0:00, bit 0 clear, round falls to 1 | tied wait; `Regular`, board zeroes by itself about 4.6 s later |
| From the wait: `B6 00`, or live votes, with 1:00 and round 2 | `Extra` |
| From idle: 1:00, round 2, votes 0-0-0, no sound | idle on a 1:00×2 preset. Same numbers as above: not `Extra` |
| From `Extra`: 0:00, round 9 and 0 alternating | waiting for the first technical; `round_kind` stays `Extra` as in the engine, `round` passes through |
| `B6 00` during the toggle, or a raised cell, or a steady 0 for `FIRST_TECHNICAL_SETTLED_MS` | `FirstTechnical`, `round` 0 |
| A cell shows 1, then 0 about 1 s later, in `FirstTechnical` | passed through as frames; no window logic here |
| A clear to idle | `Regular` again |

A first-technical press clearing itself and two presses within the window are firmware behaviour read from frames; `FIRST_TECHNICAL_WINDOW_TICKS` is never read by the tracker.

Team: `team = Some(TeamTally { red: cell5a, blue: cell5b, draws: 0 })`, `points[4]` equal to it, as in the engine. `draws` has no cell. A drop of a tally cell **to zero** during `in_break` is held at the previous value until the cell shows anything else or `TALLY_SETTLE_MS` passes. A drop to any other value goes through at once: the device's `+15` and `−2` (`11h` to `0Fh`) must stay visible so that `TeamTallyDiffersFromDevice` can report them.

- [ ] **Step 1: Write the failing tests**:

```rust
fn running(mut s: StateFrame, flags: u8) -> StateFrame { s.flags = flags; s }
/// A regular final round on the given round number has just tied.
fn tied_final() -> Feed {
    let mut f = Feed::new(); let mut end = fr(0, 1, 2); end.a.cells[0] = 1; end.b.cells[0] = 1; end.votes = [0, 4, 0];
    f.frame(end, 0).frame(running(end, 2), 500).sound(0, 400);
    let mut wait = fr(0, 0, 1); wait.a.cells[0] = 1; wait.b.cells[0] = 1; wait.votes = [0, 4, 0];
    f.frame(wait, 100); f
}
#[test] fn wait_then_start_is_the_extra_round() {
    let mut f = tied_final();
    assert_eq!(f.last().round_kind, RoundKind::Regular);
    let mut extra = fr(1, 0, 2); extra.votes = [0, 4, 0];
    f.sound(0, 5000).frame(extra, 30);
    assert_eq!(f.last().round_kind, RoundKind::Extra);
    assert_eq!(f.last().round, 2);
}
#[test] fn extra_round_is_not_an_idle_of_the_same_shape() {
    let mut f = Feed::new(); let mut won = fr(0, 0, 1); won.a.cells[0] = 3; won.votes = [1, 3, 0];
    f.frame(won, 0).sound(0xD4, 500);
    f.frame(fr(1, 0, 2), 1000);      // Start cleared to idle on the 1:00×2 preset
    assert_eq!(f.last().round_kind, RoundKind::Regular);
    assert_eq!(f.last().votes, Votes { red: 0, draw: 0, blue: 0 });
}
#[test] fn first_technical_toggles_then_settles() {
    let mut f = tied_final(); let mut extra = fr(1, 0, 2); extra.votes = [0, 4, 0];
    f.sound(0, 1000).frame(extra, 30);
    let mut nine = fr(0, 0, 9); nine.votes = [0, 4, 0]; let mut zero = nine; zero.round = 0;
    f.sound(0, 60000).frame(nine, 100).frame(zero, 350).frame(nine, 350);
    assert_eq!(f.last().round, 9);
    assert_eq!(f.last().round_kind, RoundKind::Extra);
    f.frame(zero, 350).sound(0, 100);
    assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
    assert_eq!(f.last().round, 0);
}
#[test] fn first_technical_is_seen_without_its_sound() {
    let mut f = Feed::new(); let mut zero = fr(0, 0, 0); zero.votes = [0, 4, 0];
    f.frame(zero, 0).frame(zero, 300).frame(zero, FIRST_TECHNICAL_SETTLED_MS);
    assert_eq!(f.last().round_kind, RoundKind::FirstTechnical);
}
#[test] fn team_tally_is_the_judge_five_cell() {
    let mut f = Feed::new(); f.frame(fr(1, 0, 5), 0);
    let mut brk = fr(0, 0, 1); brk.flags = 1; brk.a.cells = [2, 7, 0, 0, 2]; brk.b.cells = [0, 6, 0, 0, 0]; brk.votes = [2, 2, 0];
    f.frame(brk, 1000);
    assert_eq!(f.last().team, Some(TeamTally { red: 2, blue: 0, draws: 0 }));
    assert_eq!(f.last().red.points[4], 2);
    assert_eq!(f.last().red.points[1], 7, "cards stay through the break");
}
#[test] fn tally_drop_to_zero_in_a_break_is_held() {          // 06-team 220.497 to 221.313
    let mut f = Feed::new(); f.frame(fr(1, 0, 5), 0);
    let mut brk = fr(0, 0, 2); brk.flags = 1; brk.a.cells = [2, 3, 0, 0, 4]; f.frame(brk, 100);
    assert_eq!(f.last().team.unwrap().red, 4);
    brk.a.cells[4] = 0; f.frame(brk, 100);
    assert_eq!(f.last().team.unwrap().red, 4);
    brk.a.cells[4] = 6; f.frame(brk, 600);
    assert_eq!(f.last().team.unwrap().red, 6);
}
#[test] fn device_plus_fifteen_goes_through() {               // 06-team 228.399, 250.840
    let mut f = Feed::new(); f.frame(fr(1, 0, 5), 0);
    let mut brk = fr(0, 0, 2); brk.flags = 1; brk.a.cells[4] = 2; f.frame(brk, 100);
    brk.a.cells[4] = 0x11; f.frame(brk, 7000); assert_eq!(f.last().team.unwrap().red, 0x11);
    brk.a.cells[4] = 0x0F; f.frame(brk, 7000); assert_eq!(f.last().team.unwrap().red, 0x0F);
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-rachok tracker` fails on the new tests.
- [ ] **Step 3: Implement** the round machine and the tally.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-rachok tracker`.
- [ ] **Step 5: Commit** — `feat(rachok): extra round, first technical and team tally from frames`

---

### Task 6: Tracker and rules: tul stages and traditional, closing stage 2a's question 11

**Files:**
- Modify: `crates/champ-rachok/src/tracker.rs`, `crates/champ-bout/src/rules.rs`

**Interfaces:**
- Consumes: `decide_tul`, `tul_votes`. A tie-break counts alone (owner's answer; the engine's `tul::prepare_another_tul`).
- Produces in `champ_bout::rules`, pure, snapshots only, next to `derive`:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulCards { pub red: [u8; JUDGE_COUNT], pub blue: [u8; JUDGE_COUNT] }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulAttempt {
    pub number: u8,
    /// Last board of stage 0:01, then of stage 0:02 if there was one.
    pub performances: Vec<TulCards>,
    /// [Red, Blue] per judge over `performances`; judge 5 included.
    pub sums: [[u16; JUDGE_COUNT]; 2],
    pub votes: Votes,
    pub concluded: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TulMeeting { pub attempts: Vec<TulAttempt>, pub winner: Option<Side>, pub another_tul_due: bool, pub prompts: Vec<Prompt> }
/// Stage 2a's `derive` keeps returning `Undecided` for tul-like modes; this is the tul-like path.
pub fn derive_tul(setup: &BoutSetup, states: &[BoutState]) -> TulMeeting;
```

and `Prompt` gains `TulTotalDiffersFromDevice { judge: JudgeId, device: u16, computed: u16 }`.

**How stage 3 gets the first tul's cards (question 11).** The stage is in the seconds field. `0:01` first tul, `0:02` second, `0:03` result, `0:00` cleared. The journal holds every snapshot. The cards of a performance are the **last** snapshot of its attempt whose timer shows that stage, because a restart of the stage (`DD` at the last stage, `04-tul-2` 143.0) goes back to 100 and a stage start shows an all-zero board first; the last one is the true one. The sum per judge is added from those cards, not read from the result frame, because the device's 0:03 total shows judge 5 as 00 (`04-tul-2` 144.972) and team tul's result frame holds cells no one pressed (`06-team` 319.764). The result frame is used for one thing: judges 1 to 4 are compared with the computed sums and a difference raises `TulTotalDiffersFromDevice`. Stage 3 calls `Journal::derived_tul()`, added here next to `derived_team_match`, and never parses frames.

Tracker rules for tul-like modes:

- `round` is the attempt number, 1 after a clear from a decided meeting. On each 0:03 the tracker adds its own stage memory through `decide_tul`: a tie makes the next stage 1 attempt `n + 1`; a winner makes it 1. This is the same call the engine makes.
- `flags.main_timer_running` is true at stages 1 and 2 and false at 0:00 and 0:03, as in the engine; bits 1 and 2 do not blink here.
- Seconds outside 0 to 3 in `Tul` or `TeamTul` (`02-modes` 190.609 shows 0:30, a passing `F` key) are treated as stage 0.
- `TeamTul`: a `DC` sound followed by 0:00 with a non-zero board is the result frame; the timer goes out as 0:03, as the engine shows in every case. The clear that follows is all zero. The press counters never reach a state.
- `TraditionalSparring`: `timer` is count-up seconds; running by the bit toggling or the time changing, as in Task 4; `round` the attempt. `derive_tul` reads a traditional attempt as one board: a side all zero after being non-zero with the other not is a decided loss by time (`05-trad` 7.107 for Red, votes 0-0-5; 101.831 for Blue on a fresh board, votes 5-0-0); both all zero is `another_tul_due` (338.527, votes 0-5-0); otherwise `winner` stays `None` and the result needs the journal's `WinnerConfirmed`, as the engine's restore does. Red first is the rule, but neither the tracker nor `derive_tul` infers who ran: both sides are read from the frames. Times above 75 are not expected and are passed through.

- [ ] **Step 1: Write the failing tests**. In `rules.rs`, invented values shaped like `04-tul-2`:

```rust
fn tul_setup() -> BoutSetup { BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul).with_tuls(2) }
fn board(seconds: u8, attempt: u8, red: [u8; 5], blue: [u8; 5]) -> BoutState {
    let mut s = BoutState::blank(Mode::Tul);
    s.timer = ClockTime { minutes: 0, seconds }; s.round = attempt; s.red.points = red; s.blue.points = blue; s
}
#[test] fn sums_take_judge_five_from_the_stages_not_from_the_total() {
    let states = [
        board(1, 1, [0; 5], [0; 5]),                       // stage start, zero for a moment
        board(1, 1, [100; 5], [100; 5]),
        board(1, 1, [90, 100, 100, 100, 80], [100; 5]),
        board(2, 1, [0; 5], [0; 5]),
        board(2, 1, [100; 5], [100; 5]),
        board(2, 1, [100, 100, 100, 100, 70], [100, 100, 100, 100, 90]),
        board(3, 1, [190, 200, 200, 200, 0], [200, 200, 200, 200, 0]),
    ];
    let m = derive_tul(&tul_setup(), &states);
    let a = &m.attempts[0];
    assert_eq!(a.sums[0], [190, 200, 200, 200, 150]);
    assert_eq!(a.sums[1], [200, 200, 200, 200, 190]);
    assert_eq!(a.votes, Votes { red: 0, draw: 3, blue: 2 });
    assert_eq!(m.winner, Some(Side::Blue));
    assert!(m.prompts.is_empty());
}
#[test] fn a_restarted_stage_counts_its_last_board_only() {
    let states = [board(2, 1, [80; 5], [80; 5]), board(2, 1, [0; 5], [0; 5]), board(2, 1, [100; 5], [100; 5]), board(3, 1, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0])];
    assert_eq!(derive_tul(&tul_setup(), &states).attempts[0].performances[0].red, [100; 5]);
}
#[test] fn tie_asks_for_another_tul_and_the_next_attempt_counts_alone() {
    let tie = [board(1, 1, [100; 5], [100; 5]), board(3, 1, [100, 100, 100, 100, 0], [100, 100, 100, 100, 0])];
    let m = derive_tul(&tul_setup(), &tie);
    assert!(m.another_tul_due); assert_eq!(m.winner, None);
    let mut more = tie.to_vec();
    more.push(board(1, 2, [100; 5], [90, 90, 90, 100, 100]));
    more.push(board(3, 2, [100, 100, 100, 100, 0], [90, 90, 90, 100, 0]));
    let m = derive_tul(&tul_setup(), &more);
    assert_eq!(m.winner, Some(Side::Red));
    assert_eq!(m.attempts.len(), 2);
}
#[test] fn device_total_that_disagrees_is_reported_not_believed() {
    let states = [board(1, 1, [100; 5], [100; 5]), board(3, 1, [98, 100, 100, 100, 0], [100, 100, 100, 100, 0])];
    let m = derive_tul(&tul_setup(), &states);
    assert_eq!(m.attempts[0].sums[0][0], 100);
    assert!(m.prompts.iter().any(|p| matches!(p, Prompt::TulTotalDiffersFromDevice { device: 98, computed: 100, .. })));
}
#[test] fn a_power_on_frame_between_stages_does_not_split_the_attempt() {
    let mut blank = BoutState::blank(Mode::Sparring); blank.timer = ClockTime { minutes: 2, seconds: 0 }; blank.round = 2;
    let states = [board(1, 1, [90; 5], [100; 5]), blank, board(2, 1, [100; 5], [100; 5]), board(3, 1, [190, 190, 190, 190, 0], [200, 200, 200, 200, 0])];
    assert_eq!(derive_tul(&tul_setup(), &states).attempts[0].sums[0], [190; 5]);
}
#[test] fn traditional_out_of_time() {
    let trad = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring);
    let at = |red, blue| { let mut s = board(75, 1, red, blue); s.mode = Mode::TraditionalSparring; s };
    assert_eq!(derive_tul(&trad, &[at([100; 5], [100; 5]), at([0; 5], [100; 5])]).winner, Some(Side::Blue));
    // Blue zeroed with Red untouched on a fresh board: read from the frames (05-trad 101.831).
    assert_eq!(derive_tul(&trad, &[at([100; 5], [100; 5]), at([100; 5], [0; 5])]).winner, Some(Side::Red));
    let both = derive_tul(&trad, &[at([100; 5], [100; 5]), at([0; 5], [0; 5])]);
    assert_eq!(both.winner, None); assert!(both.another_tul_due);
    assert_eq!(derive_tul(&trad, &[at([100; 5], [100; 5])]).winner, None);
}
```

In `tracker.rs`:

```rust
#[test] fn attempt_follows_the_result_of_the_stage_memory() {
    let mut f = Feed::new();
    let hundred = |s: u8| { let mut x = fr(0, s, 0x37); x.a.cells = [100; 5]; x.b.cells = [100; 5]; x.votes = [0, 5, 0]; x };
    f.frame(fr(0, 0, 0x37), 0).frame(hundred(1), 100);
    assert_eq!(f.last().round, 1);
    let mut total = hundred(3); total.a.cells[4] = 0; total.b.cells[4] = 0; f.frame(total, 100);
    f.frame(fr(0, 0, 0x37), 100).frame(hundred(1), 100);
    assert_eq!(f.last().round, 2, "a tie makes the next attempt");
}
#[test] fn stages_run_in_the_engines_meaning() {
    let mut f = Feed::new();
    let mut one = fr(0, 1, 0x37); one.a.cells = [100; 5]; one.b.cells = [100; 5];
    f.frame(one, 0); assert!(f.last().flags.main_timer_running);
    let mut result = one; result.seconds = 3; f.frame(result, 100); assert!(!f.last().flags.main_timer_running);
}
#[test] fn team_tul_result_at_zero_goes_out_at_three() {   // 06-team 319.764
    let mut f = Feed::new();
    let mut one = fr(0, 1, 0x38); one.a.cells = [100, 94, 100, 100, 100]; one.b.cells = [100; 5]; f.frame(one, 0);
    f.sound(0xDC, 100);
    let mut shown = fr(0, 0, 0x38); shown.a.cells = [100, 94, 100, 98, 98]; shown.b.cells = [100, 100, 100, 98, 98];
    f.frame(shown, 100);
    assert_eq!(f.last().timer.seconds, 3);
    f.sound(0xDC, 500).frame(fr(0, 0, 0x38), 100);
    assert_eq!(f.last().timer.seconds, 0);
}
#[test] fn traditional_counts_past_fifty_nine() {
    let mut f = Feed::new(); f.frame(fr(0, 75, 0x39), 0);
    assert_eq!(f.last().timer, ClockTime { minutes: 0, seconds: 75 });
}
#[test] fn press_counters_never_change_a_state() {
    let mut f = Feed::new(); f.frame(fr(0, 1, 0x37), 0); let before = f.states().len();
    f.t.on_frame(&Frame::TulCounters(vec![1; 60]), 100, &mut f.out);
    assert_eq!(f.states().len(), before);
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-rachok tracker`, `cargo test -p champ-bout rules` fail.
- [ ] **Step 3: Implement**. `derive_tul` skips snapshots whose mode differs from `setup.mode`. Attempt boundaries come from `state.round`. `decide_tul` and `tul_votes` are the only comparison. The tracker calls a shared `pub fn tul_attempt_result(performances: &[TulCards]) -> Option<Side>` so both agree. Update the doc comment on `derive` and stage 2a's question 11 reference to point here.
- [ ] **Step 4: Run to verify pass** — both commands, plus `PROPTEST_CASES=2000 cargo test -p champ-bout --test props`.
- [ ] **Step 5: Commit** — `feat(rachok): tul stages from frames and derive_tul over the journal`

---

### Task 7: Golden replay per recording, and engine conformance

**Files:**
- Create: `crates/champ-rachok/tests/golden.rs`, `crates/champ-rachok/tests/conformance.rs`
- Modify: `crates/champ-rachok/tests/common/mod.rs`

**Interfaces:**
- Consumes: everything above; `rules::derive`, `derive_team_match`, `derive_tul`, `guesses::DEVICE_POINT_STORAGE`.
- Produces in `common`:

```rust
pub struct Replay { pub states: Vec<BoutState>, pub sounds: Vec<SoundCue>, pub events: Vec<DeviceEvent> }
/// Device-to-PC chunks in the window, through Parser and Tracker with the recorded stamps; a final
/// tick two seconds later, so that a stopped timer reads stopped.
pub fn replay(name: &str, from_ms: u32, to_ms: u32) -> Replay;
```

`derive_team_match` needs no change: `TeamTallyDiffersFromDevice` already compares red and blue only, because the device has no cell for draws, and `tally_jump` already refuses a return to a value seen. The emulator's own tally stays as it is.

- [ ] **Step 1: Write the failing tests** in `tests/golden.rs`. Every expected value is what the device showed in that recording:

```rust
const WHOLE: (u32, u32) = (0, u32::MAX);
fn sparring() -> BoutSetup { BoutSetup::sparring(ROUND_PRESETS[0]) }
fn v(red: u8, draw: u8, blue: u8) -> Votes { Votes { red, draw, blue } }

#[test] fn start_power_on_is_one_state_and_no_restart() {
    let r = replay("01-start", WHOLE.0, WHOLE.1);
    assert_eq!(r.states.len(), 1);
    assert_eq!((r.states[0].timer.minutes, r.states[0].round), (2, 2));
    assert!(!r.events.iter().any(|e| matches!(e, DeviceEvent::Link(LinkEvent::Restarted))));
}
#[test] fn modes_cycle_without_a_restart_and_without_stale_votes() {
    let r = replay("02-modes", WHOLE.0, WHOLE.1);
    let seen: Vec<_> = r.states.iter().map(|s| s.mode).collect();
    for mode in [Mode::Tul, Mode::TeamTul, Mode::TraditionalSparring, Mode::TeamSparring, Mode::Sparring] { assert!(seen.contains(&mode)); }
    assert!(!r.events.iter().any(|e| matches!(e, DeviceEvent::Link(LinkEvent::Restarted))));
    assert!(r.states.iter().filter(|s| matches!(s.mode, Mode::Sparring | Mode::TeamSparring)).all(|s| s.votes == v(0, 0, 0)));
}
#[test] fn sparring_three_warnings() {            // 03-sparring-5, votes at once, D4 only by Stop
    let r = replay("03-sparring-5", 26_000, 72_000);
    let d = derive(&sparring(), DEVICE_POINT_STORAGE, &r.states);
    assert!(matches!(d.verdict, Verdict::Winner(Outcome { winner: Side::Blue, .. })));
    assert_eq!((d.warnings, d.device_votes), ([3, 0], v(0, 0, 4)));
    assert_eq!(*r.sounds.last().unwrap(), SoundCue::Stop);
    assert!(d.prompts.is_empty(), "{:?}", d.prompts);
    let at_three = r.states.iter().find(|s| s.red.warnings == 3).unwrap();
    assert_eq!(at_three.votes, v(0, 0, 4));
    assert!(at_three.timer.total_seconds() > 92, "the clock keeps running");
}
#[test] fn sparring_extra_round_and_first_technical() {   // 03-sparring-4
    let r = replay("03-sparring-4", WHOLE.0, WHOLE.1);
    let kinds: Vec<_> = r.states.iter().map(|s| s.round_kind).collect();
    let extra = kinds.iter().position(|k| *k == RoundKind::Extra).unwrap();
    let first = kinds.iter().position(|k| *k == RoundKind::FirstTechnical).unwrap();
    assert!(extra < first);
    assert_eq!(r.states[extra].timer, ClockTime { minutes: 1, seconds: 0 });
    assert_eq!(r.states[extra].round, 2);
    let d = derive(&sparring(), DEVICE_POINT_STORAGE, &r.states);
    assert_eq!(d.verdict, Verdict::Winner(Outcome { winner: Side::Blue, by: WinBy::FirstTechnical }));
    assert_eq!(d.device_votes, v(0, 2, 2));
    assert_eq!(r.sounds.iter().filter(|c| **c == SoundCue::Silence).count(), 6);
    assert_eq!(r.sounds.last(), Some(&SoundCue::Stop));
    // A lone press clears itself and ends nothing.
    assert!(r.states.iter().any(|s| s.round_kind == RoundKind::FirstTechnical && s.votes == v(1, 3, 0)));
}
#[test] fn sparring_ends_and_breaks() {                  // 03-sparring-2
    let r = replay("03-sparring-2", WHOLE.0, WHOLE.1);
    assert!(r.states.iter().any(|s| s.flags.in_break && s.timer == ClockTime::ZERO && s.round == 1));
    assert!(r.states.iter().all(|s| s.red.points[4] == 0 && s.blue.points[4] == 0), "cell 5 is never a vote");
    let last = r.states.last().unwrap();
    assert_eq!((last.round, last.red.points[0], last.red.remarks, last.red.warnings), (2, 6, 1, 1));
}
#[test] fn stress_keeps_the_last_frame() {               // 03-sparring-3
    let r = replay("03-sparring-3", WHOLE.0, WHOLE.1);
    assert!(r.states.windows(2).any(|w| w[1].red.points[0] >= w[0].red.points[0] + 2), "several points in one frame");
    assert!(r.states.iter().map(|s| s.red.points[0]).max().unwrap() > 16);
}
#[test] fn tul_first_tul_judge_five_from_the_journal() {  // 04-tul-1
    let r = replay("04-tul-1", 25_000, u32::MAX);
    let tul = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul).with_tuls(2);
    let m = derive_tul(&tul, &r.states);
    assert_eq!(m.attempts[0].sums[0], [100, 100, 100, 100, 200]);
    assert_eq!(m.attempts[0].sums[1], [100, 100, 100, 100, 200]);
    assert_eq!(m.attempts[0].votes, v(0, 5, 0));
    assert!(m.another_tul_due);
}
#[test] fn tul_restarted_stages_and_a_second_attempt() {  // 04-tul-2
    let r = replay("04-tul-2", 137_000, 167_000);
    let tul = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul).with_tuls(2);
    let m = derive_tul(&tul, &r.states);
    assert_eq!(m.attempts[0].sums[0], [200; 5]);
    assert_eq!(m.attempts[1].sums[0], [200, 200, 190, 200, 200]);
    assert_eq!(m.attempts[1].sums[1], [200, 200, 190, 200, 200]);
    assert_eq!(m.attempts[1].votes, v(0, 5, 0));
    assert!(m.prompts.is_empty(), "{:?}", m.prompts);
}
#[test] fn traditional_one_out_of_time_then_both() {      // 05-trad
    let trad = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TraditionalSparring);
    let red_out = replay("05-trad", 0, 7_500);
    assert_eq!(derive_tul(&trad, &red_out.states).winner, Some(Side::Blue));
    assert_eq!(red_out.states.last().unwrap().votes, v(0, 0, 5));
    assert_eq!(red_out.sounds.last(), Some(&SoundCue::TulB));
    let blue_out = replay("05-trad", 95_000, 102_500);
    assert_eq!(derive_tul(&trad, &blue_out.states).winner, Some(Side::Red));
    let both = replay("05-trad", 330_000, 339_000);
    let m = derive_tul(&trad, &both.states);
    assert_eq!(m.winner, None); assert!(m.another_tul_due);
    assert_eq!(both.states.last().unwrap().votes, v(0, 5, 0));
    assert_eq!(both.states.last().unwrap().timer, ClockTime { minutes: 0, seconds: 75 });
}
#[test] fn traditional_blip_on_judge_five_does_not_decide() {  // 05-trad 8.178
    let r = replay("05-trad", 0, 9_000);
    assert_eq!(r.states.last().unwrap().blue.points[4], 100);
}
#[test] fn team_tul_cards_come_from_the_stage_not_the_result() {  // 06-team 306 to 320.6
    let team_tul = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamTul);
    let r = replay("06-team", 306_000, 320_600);
    let m = derive_tul(&team_tul, &r.states);
    assert_eq!(m.attempts[0].sums[0], [100, 94, 100, 100, 100]);
    assert_eq!(m.attempts[0].sums[1], [100; 5]);
    assert_eq!(m.attempts[0].votes, v(0, 4, 1));
    assert_eq!(m.winner, None, "one vote is not a win");
}
#[test] fn team_match_counts_votes_and_ignores_the_devices_fifteen() {  // 06-team 92 to 251.5
    let team = BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring);
    let r = replay("06-team", 92_000, 251_500);
    let m = derive_team_match(&team, DEVICE_POINT_STORAGE, &r.states);
    assert_eq!(m.fight_votes, vec![v(2, 2, 0), v(0, 2, 2)]);
    assert_eq!((m.tally.red, m.tally.blue), (2, 2));
    assert_eq!(m.winner, None);
    assert!(m.prompts.iter().any(|p| matches!(p, Prompt::TeamTallyDiffersFromDevice { device, .. } if device.red == 0x0F && device.blue == 0x0F)));
    let tally_red: Vec<_> = r.states.iter().filter_map(|s| s.team.map(|t| t.red)).collect();
    assert!(tally_red.windows(2).all(|w| !(w[0] == 2 && w[1] == 0)), "the transient 00 is held");
}
```

In `tests/conformance.rs`: run an `Emulator` scenario for each mode (sparring to first technical, tul with two stages, traditional, team two fights), turn every `DeviceEvent::State` into `StateFrame` bytes with `common::encode_like_the_device` (mode byte in the round field for tul-like, blinking bit 1 on alternate frames at the running rate) and every `Sound` into its `B6`, feed them through `Parser` and `Tracker`, and assert the tracker's states equal the engine's, field by field:

```rust
#[test] fn sparring_flow_comes_back_the_same() { assert_conforms(sparring_scenario()); }
#[test] fn tul_flow_comes_back_the_same() { assert_conforms(tul_scenario()); }
#[test] fn traditional_flow_comes_back_the_same() { assert_conforms(traditional_scenario()); }
#[test] fn team_flow_comes_back_the_same() { assert_conforms(team_scenario()); }
```

Known differences that `assert_conforms` strips and lists by name, with the reason in a comment: `team.draws` (no cell), `flags.main_timer_running` up to one blink window after a start or stop, and `round_kind` on the frames between the Start sound and the first toggle change. Nothing else.

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-rachok --test golden --test conformance` fail.
- [ ] **Step 3: Implement** — `Replay`. A golden failure is treated as a finding: the frames are right, the tracker or the rules layer is not. If a real frame shape breaks `derive_team_match` grouping, fix it there with an invented-values test beside `06-team`'s shape.
- [ ] **Step 4: Run to verify pass** — both, plus `cargo test -p champ-bout`.
- [ ] **Step 5: Commit** — `test(rachok): golden replay of the recordings into the rules layer`

---

### Task 7b: Four or five handsets

**Files:**
- Modify: `crates/champ-rachok/tests/golden.rs`, `crates/champ-rachok/src/tracker.rs` (tests only unless a test fails)
- Create: `crates/champ-rachok/README.md`

**Interfaces:**
- Consumes: `derive`, `derive_tul`.
- Produces: nothing new in `champ-bout`. Stage 3's message for tul with fewer than 5 handsets.

Decisions:

- Judge numbers in frames follow assignment order, not handset position. The program says "судья N" in that order and nothing maps a number to a chair. Stage 3 shows the assignment order on "Проверка оборудования".
- Sparring with 4 handsets is the normal case and needs nothing: `VOTING_JUDGES` is 1 to 4, and cell 5 is forced to 0 in the state.
- Sparring with fewer than 4 assigned: a judge with no handset stays at 0 on both sides and reads as a draw vote, which is what the device's own votes do. No special case.
- Tul requires 5 handsets, owner's answer: «всегда делается под 5 пультов». With fewer present stage 3 shows a plain message, "Для туля нужны 5 пультов". **The frame carries no presence**, so the count comes from the assignment on "Проверка оборудования", not from the adapter, and `derive_tul` has no case for an absent judge. A phone app may stand in for a handset later; it is out of scope here.

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn four_handsets_middle_absent_decides_on_judges_one_to_four() {
    let mut s = BoutState::blank(Mode::Sparring);
    s.timer = ClockTime::ZERO; s.round = 1;
    s.red.points = [3, 3, 0, 3, 0]; s.blue.points = [1, 1, 0, 1, 0]; s.votes = Votes { red: 3, draw: 1, blue: 0 };
    let d = derive(&BoutSetup::sparring(ROUND_PRESETS[0]), DEVICE_POINT_STORAGE, &[s]);
    assert_eq!(d.votes, Votes { red: 3, draw: 1, blue: 0 });
    assert!(matches!(d.verdict, Verdict::Winner(Outcome { winner: Side::Red, .. })));
}
#[test] fn cell_five_is_never_a_vote_in_sparring() {
    let mut brk = fr(0, 0, 1); brk.flags = 1; brk.a.cells = [0, 0, 0, 0, 4]; brk.votes = [0, 4, 0];
    let mut f = Feed::new(); f.frame(brk, 0);
    assert_eq!(f.last().red.points[4], 0);
}
```

- [ ] **Step 2: Run** — they pass on what Tasks 4 to 6 built; a failure is a bug there.
- [ ] **Step 3: Note the message for stage 3** in `crates/champ-rachok/README.md`: tul with fewer than 5 assigned handsets shows "Для туля нужны 5 пультов".
- [ ] **Step 4: Commit** — `feat(rachok): four handsets in sparring, tul needs five`

---

### Task 8: Journaling raw blocks and unknown bytes

**Files:**
- Modify: `crates/champ-bout/src/device.rs`, `crates/champ-bout/src/journal.rs`, `crates/champ-rachok/src/tracker.rs`

**Interfaces:**
- Produces in `champ-bout`:

```rust
/// What a device sent that the program keeps but does not interpret. Opaque here: the hex is the
/// adapter's, and no result is ever read from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceRaw {
    TulCounters { hex: String },
    Unknown { hex: String },
    EventsDropped { count: u32 },
}
pub enum DeviceEvent { State(BoutState), Sound(SoundCue), Link(LinkEvent), Raw(DeviceRaw) }
pub enum RecordBody { Setup(BoutSetup), Snapshot { state: BoutState, diff: StateDiff }, Operator(OperatorAction), Link(LinkEvent), Sound(SoundCue), DeviceRaw(DeviceRaw) }
impl Journal { pub fn record_device_raw(&mut self, at: UnixMillis, raw: DeviceRaw) -> &JournalRecord; }
```

No new format: the same `CHTKJNL1` file, the same JSON record, one additive enum variant. **What that costs:** about 30 lines in `champ-bout`, one arm where `DeviceEvent` or `RecordBody` is matched exhaustively (emulator, manual, props), journals written earlier stay readable, and journals written from now on are not readable by a build from before this change, which does not exist in the field. `replay` and `protocol` skip the new records. The alternatives are worse: a side file is a second format with its own torn-tail story, and hiding them in `OperatorAction` lies about who did it.

`BC` index to judge number stays open (check 3), `TUL_COUNTER_INDEX_TO_JUDGE`: stored raw, never used for score. A `BC` identical to the last one is not journaled: `1237` blocks in `04-tul-2` are about 100 changes. The same applies to sounds with no `SoundCue` (`D1`, `D6`, anything else), which go out as `Unknown`. Unknown runs are capped at 64 KiB per connection, then counted, so a broken line cannot fill the disk with `sync_data` calls.

- [ ] **Step 1: Write the failing tests**. In `journal.rs`:

```rust
#[test] fn raw_records_round_trip_and_stay_out_of_the_protocol() {
    let mut j = Journal::new();
    j.record_setup(UnixMillis(1), BoutSetup::sparring(ROUND_PRESETS[0]));
    j.record_device_raw(UnixMillis(2), DeviceRaw::TulCounters { hex: "0102".into() });
    j.record_snapshot(UnixMillis(3), BoutState::blank(Mode::Sparring));
    j.record_device_raw(UnixMillis(4), DeviceRaw::Unknown { hex: "ff".into() });
    let json = serde_json::to_string(j.records()).unwrap();
    let back: Vec<JournalRecord> = serde_json::from_str(&json).unwrap();
    let replayed = Journal::replay(back).unwrap();
    assert_eq!(replayed.records(), j.records());
    assert_eq!(replayed.protocol().rows.len(), 1);
    assert_eq!(replayed.snapshots().len(), 1);
}
#[test] fn a_journal_from_before_the_variant_still_reads() {
    let old = r#"{"seq":1,"at":5,"body":{"Sound":"Stop"}}"#;
    assert_eq!(serde_json::from_str::<JournalRecord>(old).unwrap().seq, 1);
}
```

In `tracker.rs`:

```rust
#[test] fn counters_go_out_raw_once_per_change() {
    let mut f = Feed::new(); f.frame(fr(0, 1, 0x37), 0);
    let mut block = vec![0u8; 60]; block[1] = 3;
    for _ in 0..3 { f.t.on_frame(&Frame::TulCounters(block.clone()), 10, &mut f.out); }
    block[1] = 4; f.t.on_frame(&Frame::TulCounters(block.clone()), 20, &mut f.out);
    let raws: Vec<_> = f.out.iter().filter(|e| matches!(e, DeviceEvent::Raw(DeviceRaw::TulCounters { .. }))).collect();
    assert_eq!(raws.len(), 2);
}
#[test] fn unknown_bytes_and_sounds_go_out_raw() {
    let mut f = Feed::new();
    f.t.on_frame(&Frame::Unknown(vec![0x11, 0x22]), 0, &mut f.out);
    f.sound(0xD1, 10);
    assert_eq!(f.out[0], DeviceEvent::Raw(DeviceRaw::Unknown { hex: "1122".into() }));
    assert_eq!(f.out[1], DeviceEvent::Raw(DeviceRaw::Unknown { hex: "b6d1".into() }));
}
```

And a `champ-store` round trip in `crates/champ-rachok/tests/golden.rs`: replay `04-tul-2`, write states, sounds and raws through `JournalWriter`, `bout_journal::read` returns them equal, `Journal::replay` passes, `derived_tul` gives the same sums.

- [ ] **Step 2: Run to verify failure** — compile errors.
- [ ] **Step 3: Implement**. `grep -n "0x" crates/champ-bout/src` still matches only the sound table.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout -p champ-store -p champ-rachok`.
- [ ] **Step 5: Commit** — `feat(bout): journal keeps device raw data alongside snapshots`

---

### Task 9: Sending `B1`

**Files:**
- Create: `crates/champ-rachok/src/outgoing.rs`
- Modify: `crates/champ-bout/src/setup.rs`

**Interfaces:**
- Consumes: `BoutSetup`, `Mode`, `guesses::DEVICE_SETUP_SETS_MODE_AND_TIME`.
- Produces:

```rust
pub const SETUP_FRAME_LEN: usize = 50;
/// `B1`, 20 bytes name 1, 20 bytes name 2, plus, category, bout, minutes, seconds, rounds or mode, break, 0, `B3`.
pub fn setup_frame(setup: &BoutSetup) -> [u8; SETUP_FRAME_LEN];
/// cp1251 for this line: ASCII and Cyrillic mapped, the rest `?`, cut to `width`, padded with 00.
/// Never holds `B0h` to `B6h`: `°`, `±`, `²`, `µ`, `¶` become `?`; `І`, `і`, `ґ` become `I`, `i`, `г`.
pub fn encode_text(text: &str, width: usize) -> Vec<u8>;
```

Field rules, from the recorded tails `00 3f 0c 00 00 00 00 00 b3` (sparring: category 63, bout 12, zero time and rounds) and `00 00 09 00 00 37 00 00 b3` (tul: bout 9, mode `37h`):

- Names: `name` then line feed then `club`, cut to 20 bytes, as the old program did (03). Personal data leaves the program only on this cable.
- Plus: 1 if `category` holds `+`. Category: the first run of digits, 0 if none.
- Any number that does not fit below `B0h` goes as 0: the bout number 179 would end the frame, and the device has no way to show it anyway.
- Rounds or mode: `37h`, `38h`, `39h` for tul-like, as recorded; 0 in sparring modes, as recorded.
- Minutes and seconds: **always 0 while `DEVICE_SETUP_SETS_MODE_AND_TIME` is false.** Firmware writes non-zero time straight into the running timer inside the receive interrupt (07 section 5); nothing this stage sends may risk a running bout. With the const true, they carry `round_seconds`, and only ever on an idle device.
- Sent only when `Tracker::bout_in_progress()` is false. `command(SetupBout)` during a bout returns `Err(DeviceError::BoutInProgress)`, and nothing depends on that: the old program's `B1` during a run (`05-trad` 86.443) changed nothing. The firmware transmits with interrupts off, one more reason to speak only when it is quiet.
- No response is awaited. The next frames say what the device did.

And in `champ-bout`, so that the emulator and stage 3 share it without bytes:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetupDifference {
    /// Tell the operator to press F2 until the service board shows this code.
    Mode { expected_code: &'static str, shown: Mode },
    /// Tell the operator to press F1 until the board shows this.
    RoundTime { expected: ClockTime, shown: ClockTime },
    Rounds { expected: u8, shown: u8 },
}
/// Compares an idle board with the bout. Empty when they agree or when `state` is not idle. Between
/// sparring and team only the time and rounds of a proven team idle are compared, because a cleared
/// team box reads like sparring (06-team 63.439). Press counts are never given: firmware differs.
pub fn setup_differences(setup: &BoutSetup, state: &BoutState) -> Vec<SetupDifference>;
```

Stage 3 calls this on every idle state after a bout is chosen. A box that stays silent gives no state, and stage 3 shows "режим прибора ещё не виден".

- [ ] **Step 1: Write the failing tests** in `outgoing.rs`:

```rust
fn setup() -> BoutSetup {
    let mut s = BoutSetup::sparring(ROUND_PRESETS[0]);
    s.red.name = "Иванов И.".into(); s.blue.name = "Петров П.".into(); s.bout_number = 12; s.category = "63".into(); s
}
#[test] fn tail_matches_the_recording_in_sparring() {
    let f = setup_frame(&setup());
    assert_eq!((f[0], f.len()), (0xB1, 50));
    assert_eq!(&f[41..], &[0x00, 0x3F, 0x0C, 0, 0, 0, 0, 0, 0xB3]);
}
#[test] fn tail_matches_the_recording_in_tul() {
    let mut s = setup().with_mode(Mode::Tul); s.bout_number = 9; s.category = String::new();
    assert_eq!(&setup_frame(&s)[41..], &[0x00, 0x00, 0x09, 0, 0, 0x37, 0, 0, 0xB3]);
    assert_eq!(setup_frame(&s.clone().with_mode(Mode::TeamTul))[46], 0x38);
    assert_eq!(setup_frame(&s.with_mode(Mode::TraditionalSparring))[46], 0x39);
}
#[test] fn no_time_goes_out_while_the_check_is_open() {
    let f = setup_frame(&setup());
    assert_eq!((f[44], f[45]), (0, 0));
    assert!(!DEVICE_SETUP_SETS_MODE_AND_TIME);
}
#[test] fn text_is_cp1251_cut_and_padded() {
    assert_eq!(encode_text("Аб", 4), vec![0xC0, 0xE1, 0, 0]);
    assert_eq!(encode_text("ЁёЎўЄєЇї", 8), vec![0xA8, 0xB8, 0xA1, 0xA2, 0xAA, 0xBA, 0xAF, 0xBF]);
    assert_eq!(encode_text("абвгдежзийклмнопрстуф", 20).len(), 20);
    assert_eq!(encode_text("€", 1), vec![b'?']);
}
#[test] fn b1_never_holds_a_frame_byte_in_a_field() {
    assert_eq!(encode_text("Міхайло", 7)[1], b'i');
    let mut s = setup(); s.red.name = "Іі ґ ° ± ² µ ¶".into(); s.bout_number = 179; s.category = "+179".into();
    let f = setup_frame(&s);
    assert!(f[1..49].iter().all(|b| !(0xB0..=0xB6).contains(b)), "{f:x?}");
    assert_eq!((f[41], f[42], f[43]), (1, 0, 0));
}
proptest! {
    #[test] fn any_text_keeps_the_frame_whole(name in ".{0,60}", club in ".{0,60}", bout in any::<u16>()) {
        let mut s = setup(); s.red.name = name; s.blue.club = club; s.bout_number = bout;
        let f = setup_frame(&s);
        prop_assert_eq!(f[49], 0xB3);
        prop_assert!(f[1..49].iter().all(|b| !(0xB0..=0xB6).contains(b)));
    }
}
```

In `setup.rs`:

```rust
#[test] fn tells_which_mode_to_set_by_its_code() {
    let want = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul);
    let mut shown = BoutState::blank(Mode::Sparring); shown.timer = ClockTime { minutes: 2, seconds: 0 }; shown.round = 2;
    assert_eq!(setup_differences(&want, &shown), vec![SetupDifference::Mode { expected_code: "717", shown: Mode::Sparring }]);
}
#[test] fn tells_the_time_when_the_mode_agrees() {
    let want = BoutSetup::sparring(ROUND_PRESETS[2]);   // 60×2
    let mut shown = BoutState::blank(Mode::Sparring); shown.timer = ClockTime { minutes: 2, seconds: 0 }; shown.round = 2;
    assert_eq!(setup_differences(&want, &shown), vec![SetupDifference::RoundTime { expected: ClockTime { minutes: 1, seconds: 0 }, shown: ClockTime { minutes: 2, seconds: 0 } }]);
}
#[test] fn says_nothing_during_a_bout() {
    let want = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul);
    let mut shown = BoutState::blank(Mode::Sparring); shown.flags.main_timer_running = true;
    assert!(setup_differences(&want, &shown).is_empty());
}
```

- [ ] **Step 2: Run to verify failure** — compile errors.
- [ ] **Step 3: Implement**.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-rachok outgoing`, `cargo test -p champ-bout setup`.
- [ ] **Step 5: Commit** — `feat(rachok): bout setup frame with safe cp1251 and mode hints`

---

### Task 10: Reader thread, queue, discovery and link events

**Files:**
- Create: `crates/champ-rachok/src/queue.rs`, `crates/champ-rachok/src/link.rs`, `crates/champ-rachok/src/serial.rs`, `crates/champ-rachok/src/device.rs`

**Interfaces:**
- Consumes: `Parser`, `Tracker`, `setup_frame`, `champ_bout::{JudgingDevice, Capabilities, DeviceCommand, DeviceError, DeviceInfo, DeviceKind, LinkEvent}`.
- Produces:

```rust
pub const QUEUE_CAPACITY: usize = 4096;
pub struct EventQueue { /* Mutex<VecDeque<DeviceEvent>> */ }
impl EventQueue {
    pub fn new(capacity: usize) -> EventQueue;
    /// Never blocks. When full: drops the oldest `State`; failing that the oldest `Raw`; `Link` and
    /// `Sound` stay. Frames are totals, so a later state holds what an earlier one said. The next push
    /// after a drop adds `Raw(EventsDropped { count })`.
    pub fn push(&self, event: DeviceEvent);
    pub fn pop(&self) -> Option<DeviceEvent>;
}
pub trait Port: Send {
    /// `Ok(0)` or `TimedOut`: nothing yet. Any other error: the port is gone.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;
}
pub trait Ports: Send {
    fn candidates(&self) -> Vec<String>;                        // FTDI VID:PID only
    fn open(&self, name: &str) -> io::Result<Box<dyn Port>>;
}
pub const FTDI_USB_IDS: [(u16, u16); 5] = [(0x0403, 0x6001), (0x0403, 0x6010), (0x0403, 0x6011), (0x0403, 0x6014), (0x0403, 0x6015)];
pub const BACKOFF_MS: [u64; 4] = [250, 500, 1_000, 2_000];      // the last repeats
pub const READ_TIMEOUT_MS: u64 = 20;
/// While a timer runs frames come twice a second (03-sparring-2). No frame for this long is a lost link.
pub const SILENCE_LOST_MS: u64 = 3_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkStatus { Searching, PortOpenSilent { port: String }, Connected { port: String } }

pub struct RachokDevice { /* Arc<EventQueue>, Arc<Mutex<Shared>>, stop flag, JoinHandle */ }
impl RachokDevice {
    pub fn start() -> RachokDevice;                              // SerialPorts
    pub fn start_with(ports: Box<dyn Ports>, resume: Option<BoutState>) -> RachokDevice;
    pub fn link_status(&self) -> LinkStatus;                     // for the equipment check screen
}
impl JudgingDevice for RachokDevice { /* kind Hardware; accepts_setup true; accepts_restore DEVICE_APPLIES_RESTORE */ }
impl Drop for RachokDevice { /* stop flag, join */ }
```

Discovery and link rules:

- Only ports whose USB id is in `FTDI_USB_IDS` are opened, 14400 8N1, no flow control, DTR and RTS off, as the old program (03). A hidden override for "Проверка оборудования" is a later `Ports` implementation, not a code path here.
- The device is silent in idle. So: open every candidate, read each in turn with `READ_TIMEOUT_MS`; a port with a valid frame wins, the others close, and `Link(Connected)` goes out at that frame. Until then `link_status` is `PortOpenSilent` and stage 3 says "порт найден, прибор молчит: нажмите кнопку Ф на приборе".
- A bout setup is stored and written when exactly one port is open or one has won. If the port changes it is written again. It is written from the thread, between reads, as one `write_all`. Check 2 settles whether the idle silence can be broken by this write.
- `Link(Lost)`: a read or write error, or `SILENCE_LOST_MS` of silence while `Tracker::expects_traffic()` holds. Never silence in idle. Lost goes out once. `Parser` starts clean on a new open and `Tracker` carries on: at return the frame is compared with the last state (spec 6.2), and Task 11 handles the reset.
- Reconnect tries with `BACKOFF_MS`, the whole candidate list each time. `Connected` goes out again at the first valid frame.
- The thread calls `Tracker::tick` on every read that gave nothing, and survives any byte. No `unwrap` on line data; a poisoned lock is taken with `into_inner`.
- `poll` pops the queue and never blocks. The thread never waits on the consumer.

- [ ] **Step 1: Write the failing tests**. In `queue.rs`:

```rust
#[test] fn overflow_drops_oldest_states_only() {
    let q = EventQueue::new(4);
    q.push(DeviceEvent::Link(LinkEvent::Lost));
    q.push(DeviceEvent::Sound(SoundCue::Stop));
    for second in 0..10 { let mut s = BoutState::blank(Mode::Sparring); s.timer.seconds = second; q.push(DeviceEvent::State(s)); }
    let all: Vec<_> = std::iter::from_fn(|| q.pop()).collect();
    assert!(all.contains(&DeviceEvent::Link(LinkEvent::Lost)));
    assert!(all.contains(&DeviceEvent::Sound(SoundCue::Stop)));
    assert!(matches!(all.iter().find_map(|e| match e { DeviceEvent::State(s) => Some(s.timer.seconds), _ => None }), Some(s) if s >= 7));
    assert!(all.iter().any(|e| matches!(e, DeviceEvent::Raw(DeviceRaw::EventsDropped { count }) if *count > 0)));
}
#[test] fn fifo_when_not_full() { /* three pushes come back in order */ }
```

In `link.rs`, with a scripted `FakePorts` whose ports yield `Vec<Script>` of `Bytes(Vec<u8>)`, `Silence(ms)`, `Fail`:

```rust
fn wait_for(d: &mut RachokDevice, pred: impl Fn(&DeviceEvent) -> bool) -> Vec<DeviceEvent> { /* polls up to 5 s, panics with what it saw */ }

#[test] fn connected_comes_with_the_first_valid_frame_not_with_the_port() {
    let mut d = RachokDevice::start_with(FakePorts::one("COM3", vec![Silence(100), Bytes(idle_send())]), None);
    assert!(matches!(d.link_status(), LinkStatus::Searching | LinkStatus::PortOpenSilent { .. }));
    wait_for(&mut d, |e| matches!(e, DeviceEvent::Link(LinkEvent::Connected(_))));
    assert_eq!(d.link_status(), LinkStatus::Connected { port: "COM3".into() });
}
#[test] fn the_port_with_a_valid_frame_wins() {
    let ports = FakePorts::many([("COM1", vec![Bytes(vec![0x55; 200]), Silence(5000)]), ("COM3", vec![Bytes(idle_send()), Silence(5000)])]);
    let mut d = RachokDevice::start_with(ports, None);
    wait_for(&mut d, |e| matches!(e, DeviceEvent::Link(LinkEvent::Connected(_))));
    assert_eq!(d.link_status(), LinkStatus::Connected { port: "COM3".into() });
}
#[test] fn silence_is_lost_only_while_the_timer_runs() {
    let idle = FakePorts::one("COM3", vec![Bytes(idle_send()), Silence(SILENCE_LOST_MS + 1000)]);
    let mut d = RachokDevice::start_with(idle, None);
    let seen = drain_for(&mut d, SILENCE_LOST_MS + 500);
    assert!(!seen.contains(&DeviceEvent::Link(LinkEvent::Lost)));

    let running = FakePorts::one("COM3", vec![Bytes(running_sends(4)), Silence(SILENCE_LOST_MS + 1000)]);
    let mut d = RachokDevice::start_with(running, None);
    let seen = drain_for(&mut d, SILENCE_LOST_MS + 500);
    assert!(seen.contains(&DeviceEvent::Link(LinkEvent::Lost)));
}
#[test] fn read_error_is_lost_then_reconnect_is_connected() {
    let ports = FakePorts::sequence("COM3", vec![vec![Bytes(idle_send()), Fail], vec![Bytes(idle_send())]]);
    let mut d = RachokDevice::start_with(ports, None);
    let seen = wait_for(&mut d, |e| matches!(e, DeviceEvent::Link(LinkEvent::Connected(_))));
    let seen = [seen, wait_for(&mut d, |e| matches!(e, DeviceEvent::Link(LinkEvent::Lost)))].concat();
    assert!(seen.iter().any(|e| matches!(e, DeviceEvent::Link(LinkEvent::Connected(_)))));
    wait_for(&mut d, |e| matches!(e, DeviceEvent::Link(LinkEvent::Connected(_))));
}
#[test] fn garbage_never_kills_the_thread() {
    let ports = FakePorts::one("COM3", vec![Bytes((0..=255).cycle().take(8192).collect()), Bytes(idle_send())]);
    let mut d = RachokDevice::start_with(ports, None);
    wait_for(&mut d, |e| matches!(e, DeviceEvent::State(_)));
}
#[test] fn setup_is_written_once_a_port_is_open_and_refused_in_a_bout() {
    let (ports, written) = FakePorts::recording("COM3", vec![Silence(200), Bytes(idle_send()), Silence(200)]);
    let mut d = RachokDevice::start_with(ports, None);
    d.command(DeviceCommand::SetupBout(setup())).unwrap();
    wait_until(|| written.lock().unwrap().iter().any(|w| w[0] == 0xB1 && w.len() == 50));

    let (ports, _) = FakePorts::recording("COM3", vec![Bytes(running_sends(4)), Silence(500)]);
    let mut d = RachokDevice::start_with(ports, None);
    wait_for(&mut d, |e| matches!(e, DeviceEvent::State(s) if s.flags.main_timer_running));
    assert_eq!(d.command(DeviceCommand::SetupBout(setup())), Err(DeviceError::BoutInProgress));
}
#[test] fn poll_never_blocks_and_drop_stops_the_thread() {
    let mut d = RachokDevice::start_with(FakePorts::one("COM3", vec![Silence(60_000)]), None);
    let began = std::time::Instant::now();
    for _ in 0..1000 { let _ = d.poll(); }
    assert!(began.elapsed().as_millis() < 100);
    drop(d);
}
#[test] fn trait_object_and_capabilities() {
    let d: Box<dyn JudgingDevice> = Box::new(RachokDevice::start_with(FakePorts::one("COM3", vec![]), None));
    assert_eq!(d.info().kind, DeviceKind::Hardware);
    assert_eq!(d.capabilities(), Capabilities { accepts_setup: true, accepts_restore: DEVICE_APPLIES_RESTORE });
}
```

- [ ] **Step 2: Run to verify failure** — compile errors.
- [ ] **Step 3: Implement**. `serial.rs` is the one user of `serialport`: `available_ports()`, filter on `SerialPortType::UsbPort` against `FTDI_USB_IDS`, `new(name, LINE_BAUD).data_bits(Eight).parity(None).stop_bits(One).flow_control(None).dtr_on_open(false).timeout(READ_TIMEOUT_MS)`, then `write_request_to_send(false)`. No test opens real hardware; `serial.rs` is exercised by the bring-up.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-rachok`; `cargo check -p champ-rachok --target i686-pc-windows-msvc`.
- [ ] **Step 5: Commit** — `feat(rachok): reader thread, bounded queue, port discovery and link events`

---

### Task 11: Power loss

**Files:**
- Modify: `crates/champ-rachok/src/tracker.rs`, `crates/champ-rachok/src/device.rs`, `crates/champ-bout/src/journal.rs`, `crates/champ-bout/src/manual.rs`, `crates/champ-bout/src/engine.rs`

**Interfaces:**
- Consumes: `StateFrame::is_power_on`, `encode_restore`, `ManualDevice`, `DEVICE_APPLIES_RESTORE`.
- Produces:

```rust
impl Journal {
    /// The last snapshot before the last `Link(Restarted)`: after a reset `last_state` is the blank
    /// board. `last_state` when there was no restart.
    pub fn state_before_restart(&self) -> Option<&BoutState>;
    /// Cards of the attempt in progress, from `derive_tul`.
    pub fn derived_tul(&self) -> Option<TulMeeting>;
}
impl ManualDevice {
    /// Primary path after a power cut: the same setup; the scores, penalties, round and kind of the
    /// bout's last state, paused; first-tul cards in the engine's memory. The last journalled time
    /// stands on the board as the starting value of the time the operator is asked to set
    /// (`Edit::Timer`). None before a setup.
    pub fn take_over(journal: &Journal) -> Option<Result<ManualDevice, SetupError>>;
}
impl Engine {
    /// Finished performances of the current attempt for a restored tul.
    pub(crate) fn seed_tul_memory(&mut self, performances: &[TulCards]);
}
```

**What the device does:** the power cut erases everything. Frames go to 2:00, round 2, all zero, twice, then silence. There is no handshake. Today the customer photographs the board and re-enters it.

**Detection.** A power-on frame is `Link(Restarted)` then `State(power-on board)` when the tracker has a bout in progress. The same bytes are ordinary when:

| Before the frame | Why it is not a reset |
|---|---|
| Nothing known | Program start on an idle box |
| Idle board | `F1`, `F2`, or a second power-on: nothing to lose |
| `D4` since the last round start | A `Stop`, a first-technical finish: a normal clear |
| 0:00, not in a break, votes decide | A final round decided by time, cleared by `Start` |
| `F2` | Stale votes: not a power-on frame at all |

In progress means: a timer running, or stopped with time left, or a break, or a tied wait, or a tul stage 1 or 2. The mode falling back to `Sparring` from a tul or team bout with no idle between is part of the same case. After `Lost` the rule is the same: `Connected`, then `Restarted`. The frame does not depend on the box's preset: a power cut always shows 2:00, round 2, and a clear can read the same on any preset (`06-team` 63.439, after a 1:00 fight), so a clear is told by the table, not by the frame. `СБРОС` on the panel was not recorded; if it also clears with no `D4`, the operator gets the same prompt, which costs a press, never a result. Hardware item H13.

**Path.** Owner's answer: «восстановить все с того положения, с которого все закончилось (хотя бы баллы, а по времени - будем просить проставить то или иное время)». Stage 3 sees `Restarted`, keeps the journal, and offers: "Прибор перезапустился. Продолжить бой вручную с последнего состояния". `ManualDevice::take_over` restores the scores, penalties, round and kind from `state_before_restart`, paused, and in a tul seeds the first performance from the journal, as `restored_deduction`, so the engine's sums are right. In the countdown modes, sparring and team sparring, stage 3 then asks the operator to set the time, offering the last journalled time as the starting value, and sends it as `Edit::Timer`; the bout finishes in manual mode. It does not ask in the others: in tul and team tul the timer is the stage and the engine refuses a typed time (`EditError::TimerIsTheStage`), and in traditional sparring `start_run` zeroes the clock anyway. In traditional sparring a frame with both sides at zero comes back as the tie by time, and typed cards decide as usual. A partly typed tie or a frame with one side at zero cannot be told from the frame: a snapshot holds no stage, so it goes back to `RedReady`, and the operator ends it with `DeclareWinner`. The manual device's states go on into the same journal, and `derive` and `derive_tul` read them as usual. The device's preset also resets, so a later bout on the box needs `F1` again; `setup_differences` will say so.

**`B2`.** It stays unverified, and the path above works when the device does not accept it. `Capabilities.accepts_restore` is `DEVICE_APPLIES_RESTORE`, false, until check 1 has run. `command(RestoreState)` returns `Err(DeviceError::Unsupported)`, and the frame is never sent. With the const true: `encode_restore`, written once while nothing runs, and the next frames compared with what was sent; a mismatch keeps the fallback. That one const is the only switch. The firmware analysis says it applies only when the time differs, so the path is short, but it is written now with its tests so that check 1 is a one-line change.

- [ ] **Step 1: Write the failing tests**. In `tracker.rs`:

```rust
fn restarted(f: &Feed) -> bool { f.out.iter().any(|e| *e == DeviceEvent::Link(LinkEvent::Restarted)) }

#[test] fn reset_is_told_from_a_clear() {
    // Mid-round, no end: a reset.
    let mut f = Feed::new(); let mut mid = fr(1, 20, 1); mid.a.cells[0] = 3; mid.votes = [1, 3, 0];
    f.frame(mid, 0).frame(fr(2, 0, 2), 1000);
    assert!(restarted(&f));
    assert_eq!(f.last().timer.minutes, 2);

    // The same frame after D4: a clear (03-sparring-5).
    let mut f = Feed::new();
    f.frame(mid, 0).sound(0xD4, 500).frame(fr(2, 0, 2), 1000);
    assert!(!restarted(&f));

    // At program start, and from idle.
    let mut f = Feed::new(); f.frame(fr(2, 0, 2), 0); assert!(!restarted(&f));
    let mut f = Feed::new(); f.frame(fr(1, 0, 2), 0).frame(fr(2, 0, 2), 1000); assert!(!restarted(&f));

    // F2 leaves stale votes: not a power-on frame (02-modes).
    let mut stale = fr(2, 0, 2); stale.votes = [0, 5, 0];
    let mut f = Feed::new(); f.frame(mid, 0).frame(stale, 1000); assert!(!restarted(&f));
}
#[test] fn reset_in_a_break_a_tied_wait_and_a_tul_stage() {
    let mut brk = fr(0, 0, 1); brk.flags = 1; brk.a.cells[0] = 2;
    let mut f = Feed::new(); f.frame(brk, 0).frame(fr(2, 0, 2), 500); assert!(restarted(&f));

    let mut f = tied_final(); f.frame(fr(2, 0, 2), 500); assert!(restarted(&f));

    let mut stage = fr(0, 2, 0x37); stage.a.cells = [100; 5]; stage.b.cells = [100; 5];
    let mut f = Feed::new(); f.frame(stage, 0).frame(fr(2, 0, 2), 500);
    assert!(restarted(&f));
    assert_eq!(f.last().mode, Mode::Sparring);
}
#[test] fn decided_final_round_then_a_clear_is_no_reset() {
    let mut won = fr(0, 0, 1); won.a.cells = [5, 5, 5, 5, 0]; won.votes = [4, 0, 0];
    let mut f = Feed::new(); f.frame(won, 0).frame(fr(2, 0, 2), 3000);
    assert!(!restarted(&f));
}
#[test] fn resume_from_the_journal_sees_a_reset_at_the_first_frame() {
    let mut last = BoutState::blank(Mode::Sparring); last.timer = ClockTime { minutes: 1, seconds: 2 }; last.round = 1; last.red.points[0] = 4;
    let (mut t, mut out) = (Tracker::resume(last), vec![]);
    t.on_frame(&Frame::State(fr(2, 0, 2)), 0, &mut out);
    assert_eq!(out[0], DeviceEvent::Link(LinkEvent::Restarted));
}
```

In `journal.rs` and `manual.rs`:

```rust
#[test] fn state_before_restart_is_the_bout_not_the_blank() {
    let mut j = Journal::new(); j.record_setup(UnixMillis(0), BoutSetup::sparring(ROUND_PRESETS[0]));
    let mut mid = BoutState::blank(Mode::Sparring); mid.red.points[0] = 4; mid.round = 1;
    j.record_snapshot(UnixMillis(1), mid.clone());
    j.record_link(UnixMillis(2), LinkEvent::Restarted);
    j.record_snapshot(UnixMillis(2), BoutState::blank(Mode::Sparring));
    assert_eq!(j.state_before_restart(), Some(&mid));
    assert_ne!(j.last_state(), Some(&mid));
}
#[test] fn take_over_restores_paused_with_the_same_board() {
    let mut j = Journal::new(); j.record_setup(UnixMillis(0), BoutSetup::sparring(ROUND_PRESETS[0]));
    let mut mid = BoutState::blank(Mode::Sparring); mid.timer = ClockTime { minutes: 1, seconds: 20 }; mid.round = 1; mid.red.points[0] = 4;
    j.record_snapshot(UnixMillis(1), mid);
    j.record_link(UnixMillis(2), LinkEvent::Restarted);
    j.record_snapshot(UnixMillis(2), BoutState::blank(Mode::Sparring));
    let m = ManualDevice::take_over(&j).unwrap().unwrap();
    assert_eq!(m.engine().state().red.points[0], 4);
    assert_eq!(m.engine().state().timer, ClockTime { minutes: 1, seconds: 20 });
    assert!(matches!(m.engine().phase(), Phase::Paused { .. } | Phase::Ready));
}
#[test] fn take_over_brings_back_penalties_and_kind_and_takes_the_time_the_operator_sets() {
    let mut j = Journal::new(); j.record_setup(UnixMillis(0), BoutSetup::sparring(ROUND_PRESETS[0]));
    let mut mid = BoutState::blank(Mode::Sparring); mid.timer = ClockTime { minutes: 0, seconds: 40 }; mid.round = 2;
    mid.round_kind = RoundKind::Extra; mid.red.points[0] = 4; mid.red.remarks = 2; mid.blue.warnings = 1;
    j.record_snapshot(UnixMillis(1), mid);
    j.record_link(UnixMillis(2), LinkEvent::Restarted);
    j.record_snapshot(UnixMillis(2), BoutState::blank(Mode::Sparring));
    let mut m = ManualDevice::take_over(&j).unwrap().unwrap();
    let state = m.engine().state();
    assert_eq!((state.round, state.round_kind), (2, RoundKind::Extra));
    assert_eq!((state.red.points[0], state.red.remarks, state.blue.warnings), (4, 2, 1));
    assert_eq!(state.timer, ClockTime { minutes: 0, seconds: 40 }); // the starting value offered
    let set = ClockTime { minutes: 0, seconds: 30 };
    m.act(ManualAction::Edit(Edit::Timer(set)), Ticks(0)).unwrap();
    assert_eq!(m.engine().state().timer, set);
}
#[test] fn take_over_in_a_second_tul_keeps_the_first() {
    let tul = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul).with_tuls(2);
    let at = |seconds, value: [u8; 5]| { let mut s = BoutState::blank(Mode::Tul); s.timer.seconds = seconds; s.red.points = value; s.blue.points = [100; 5]; s };
    let mut j = Journal::new(); j.record_setup(UnixMillis(0), tul);
    j.record_snapshot(UnixMillis(1), at(1, [90, 100, 100, 100, 80]));
    j.record_snapshot(UnixMillis(2), at(2, [100, 100, 100, 100, 70]));
    j.record_link(UnixMillis(3), LinkEvent::Restarted);
    j.record_snapshot(UnixMillis(3), BoutState::blank(Mode::Sparring));
    let mut m = ManualDevice::take_over(&j).unwrap().unwrap();
    // The timer is the stage here: no time is asked for, and a typed one is refused.
    let typed = ManualAction::Edit(Edit::Timer(ClockTime { minutes: 0, seconds: 3 }));
    assert_eq!(m.act(typed, Ticks(0)), Err(EditError::TimerIsTheStage));
    assert_eq!(m.engine().state().timer.seconds, 2);
    m.act(ManualAction::Press(Input::Timekeeper(TkButton::Stop)), Ticks(0)).unwrap();
    let state = m.engine().state();
    assert_eq!(state.timer.seconds, 3);
    assert_eq!(state.red.points[..4], [190, 200, 200, 200]);
    // Judge 5 sums 150 against 200, on no board, and still votes.
    assert_eq!(state.votes, Votes { red: 0, draw: 3, blue: 2 });
}
#[test] fn take_over_before_a_setup_is_none() { assert!(ManualDevice::take_over(&Journal::new()).is_none()); }
```

In `device.rs`:

```rust
#[test] fn restore_is_refused_while_the_check_is_open() {
    let mut d = RachokDevice::start_with(FakePorts::one("COM3", vec![Bytes(idle_send())]), None);
    assert!(!d.capabilities().accepts_restore);
    assert_eq!(d.command(DeviceCommand::RestoreState(BoutState::blank(Mode::Sparring))), Err(DeviceError::Unsupported));
}
```

- [ ] **Step 2: Run to verify failure** — compile errors.
- [ ] **Step 3: Implement**. `seed_tul_memory` builds `TulPerformance` from cards with `restored_deduction = 100 - value`, then keeps the current board by the existing `restore`. Golden tests stay green: no recording has a reset, so a `Restarted` in any replay is a bug.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-rachok -p champ-bout -p champ-store`; add to `golden.rs` a test that no replay of any fixture emits `Restarted`, taking each with its window from an idle or a known start.
- [ ] **Step 5: Commit** — `feat(rachok): power loss detected from frames, manual fallback from the journal`

---

### Task 12: Line timing

**Files:**
- Create: `crates/champ-rachok/examples/rachok_monitor.rs`
- Modify: `crates/champ-rachok/src/link.rs`, `crates/champ-rachok/tests/golden.rs`

**Interfaces:**
- Consumes: `Parser`, `Tracker`, `EventQueue`, `FakePorts`.
- Produces: `RachokDevice::latency() -> LatencyStats { samples: u64, p50_ms: u32, p99_ms: u32, max_ms: u32 }`, measured from the read that completed a frame to `poll` returning its event, and the monitor tool.

Facts: 14400 8N1 is 1440 bytes a second, 0.69 ms a byte, 38 ms a `B0` send of 55 bytes. About 2 frames a second while time runs, continuous in some stopped states (about 14 sends a second in `03-sparring-4`), up to 16 points a second and 7 new points in one frame, minimum about 32 ms between frames (`03-sparring-3`). The FTDI latency timer adds up to 16 ms, visible as the 16 ms grain of the recordings. On the line frames go at once, so the 1 to 4 s display delay reported on the old program is not the line's. The likely cause is the old program, which runs a 100 ms UI timer and plays sounds through a media player. Task 13 measures ours.

- [ ] **Step 1: Write the failing tests**:

```rust
#[test] fn recorded_peak_through_parser_and_tracker_is_cheap() {
    // Whole of 03-sparring-3 in one go, far above line rate. A second of line is 1440 bytes.
    let chunks = load("03-sparring-3");
    let total: usize = chunks.iter().map(|c| c.bytes.len()).sum();
    let began = std::time::Instant::now();
    let r = replay("03-sparring-3", 0, u32::MAX);
    let per_line_second = began.elapsed().as_secs_f64() / (total as f64 / 1440.0);
    assert!(per_line_second < 0.05, "{per_line_second}");   // under 5 % of real time, debug build
    assert!(!r.states.is_empty());
}
#[test] fn line_ceiling_for_a_minute_with_a_slow_consumer_loses_no_sound_or_link() {
    // 26 sends a second, every frame different, one sound a second, consumer polling at 2 Hz.
    let q = EventQueue::new(QUEUE_CAPACITY);
    let (mut p, mut t, mut out) = (Parser::new(), Tracker::new(), vec![]);
    let mut sounds = 0;
    for at_ms in (0..60_000u64).step_by(38) {
        let mut f = frame_at(at_ms);                         // timer falling, a point every frame
        f.a.cells[0] = (at_ms / 38 % 100) as u8;
        p.feed(&line_send(&f), &mut out_frames(&mut t, at_ms, &mut out));
        if at_ms % 1000 < 38 { p.feed(&sound_send(0xD4), &mut out_frames(&mut t, at_ms, &mut out)); sounds += 1; }
        for e in out.drain(..) { q.push(e); }
        if at_ms % 500 < 38 { let _ = q.pop(); }
    }
    let rest: Vec<_> = std::iter::from_fn(|| q.pop()).collect();
    assert!(rest.iter().filter(|e| matches!(e, DeviceEvent::Sound(_))).count() >= sounds - 120);
}
#[test] fn seven_points_at_thirty_two_ms_all_reach_the_consumer() {
    let script = vec![Bytes(line_send(&points(0))), Silence(32), Bytes(line_send(&points(7))), Silence(32), Bytes(line_send(&points(14)))];
    let mut d = RachokDevice::start_with(FakePorts::one("COM3", script), None);
    let seen = wait_for(&mut d, |e| matches!(e, DeviceEvent::State(s) if s.red.points[0] == 14));
    assert!(seen.iter().any(|e| matches!(e, DeviceEvent::State(s) if s.red.points[0] == 7)));
}
#[test] fn frame_to_poll_latency_is_small_on_a_fake_line() {
    let script: Vec<_> = (0..200).flat_map(|i| [Bytes(line_send(&points(i % 90))), Silence(32)]).collect();
    let mut d = RachokDevice::start_with(FakePorts::one("COM3", script), None);
    drain_for(&mut d, 8_000);
    let l = d.latency();
    assert!(l.samples > 100);
    assert!(l.p99_ms < 100, "{l:?}");
}
```

- [ ] **Step 2: Run to verify failure** — compile errors.
- [ ] **Step 3: Implement** `LatencyStats` as a fixed histogram in 1 ms bins up to 5 s, and `examples/rachok_monitor.rs`: finds the port like the device, prints states, sounds, raws and link events with the time since the last line byte, prints latency once a second, `--save PATH` writes received bytes in the fixture format, `--send-setup` sends a `B1` with invented text from a flag-chosen mode, `--send-restore` sends a `B2` with a chosen changed value. It never takes names from any file, and refuses `--save` inside the repository except under the ignored `legacy/original/`. Both send flags are for Task 13 only and are never reachable from the library.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-rachok`; `cargo build -p champ-rachok --example rachok_monitor`.
- [ ] **Step 5: Commit** — `feat(rachok): line timing tests, latency figures and a monitor tool`

---

### Task 13: Hardware bring-up **[needs the owner and the device]**

**Files:**
- Modify after the session: `crates/champ-bout/src/guesses.rs`, `docs/legacy/10-rachok-capture.md`; new fixtures in `crates/champ-rachok/tests/fixtures/` through the same local tool

**Interfaces:**
- Consumes: `rachok_monitor`.
- Produces: results written into `10-rachok-capture.md`, and constants moved from the Open to the Confirmed section of `guesses.rs`.

Nothing here runs in CI, and no code path waits for it: every check has a default that works without it. Use invented names; no real bout; `rachok_monitor --save legacy/original/captures/bringup/NAME.bin` for each. New fixtures go through `extract_fixtures.py`'s anonymity check.

- [ ] **Check 0: Port.** Plug in, run the monitor. Record the real VID:PID and add it to `FTDI_USB_IDS` if it is not there. Resolves H14.
- [ ] **Check 1: Is `B2` applied? `DEVICE_APPLIES_RESTORE`.** In a pause at a known board, `--send-restore` with a different time and one changed cell. The next frames show whether the time and the cell took. Repeat after a power cycle with the bout's values: this is the real use. Applied in both: set the const to true, and `accepts_restore` follows. Otherwise it stays false for good and manual mode stays the path.
- [ ] **Check 2: Does `B1` change mode and time? `DEVICE_SETUP_SETS_MODE_AND_TIME`.** On an idle box in sparring, `--send-setup --mode tul`. Do frames show `37h`? Does the service board show `717`? Then with non-zero minutes and seconds on an idle box: does the timer take them? Do any frames at all follow an idle `B1` (firmware says yes, and also says `D9`, which the capture did not hear)? If they do, port discovery can wake a silent box: `PortOpenSilent` gets shorter. Never send time to a running timer outside this check. Settles H8.
- [ ] **Check 3: `BC` index to judge number. `TUL_COUNTER_INDEX_TO_JUDGE`.** In tul, press 0.5 on each handset in turn, for red and blue, with the handset's assigned number written down. Read the `TulCounters` raws. Fill the const. It stays unused for score.
- [ ] **Check 4: Points while the timer is stopped. `POINTS_ACCEPTED_WHEN_TIMER_STOPPED`.** Press a point in idle, in `Ready`, in a break, in a pause. Do cells move? The tracker reads frames either way; this corrects the engine and emulator only.
- [ ] **Check 5: Other firmware. No const, by design.** On a second box, if one is found: run `02-modes`, a sparring bout to the end, a tul, 1 to 3 `Stop` clears. Run the new recording through `golden.rs`. A golden that fails on frames is a tracker bug; nothing may be fixed by counting presses.
- [ ] **Check 6: `TECH_PAUSE_SECONDS`.** Press ПАУЗА ТЕХ, time bit 2's blink to its stop and the `D0` sound. The tracker does not read this const; the emulator does.
- [ ] **Check 7: First-technical window. `FIRST_TECHNICAL_WINDOW_TICKS`.** In the first technical, one press and its self-clear in frames, repeated, then two judges at about 0.3, 0.6, 0.9 and 1.2 s apart: which ones end the bout? The tracker does not read this const; the emulator does.
- [ ] **Latency.** With the monitor, a judge presses while someone films the handset and the laptop together: under 100 ms from the line to the event is the target, and the monitor's p99 is recorded. Compare it with the old program's 1 to 4 s side by side, once. Note the result in `10-rachok-capture.md`.
- [ ] **Items not on the seven-check list.** H9 to H13, H15 below: one short run each while the box is here.
- [ ] **Commit** — `docs: results of the device bring-up`, with `fix(bout): confirmed device constants` separately for `guesses.rs`.

---

## Open questions for the owner / hardware

Every open device value has a named default; changing one is a one-line edit.

**Resolved by this plan**

- R1. Stage 2a question 11, tul memory on a real device: stage from the seconds field, cards from the last snapshot of each stage, sums from those, the device's total only compared. `derive_tul`, Task 6. After a restart they come from the journal, `take_over`, Task 11.
- R2. Stage 2a question 1, `SIDE_A_IS_RED`: confirmed by the capture, read by the tracker.
- R3. Stage 2a question 16: the device can never show rule timers, as stated; nothing here tries.

**Only the device can answer: the seven checks of Task 13**

1. `B2` applied? `DEVICE_APPLIES_RESTORE`.
2. `B1` mode and time? `DEVICE_SETUP_SETS_MODE_AND_TIME`.
3. `BC` index to judge number. `TUL_COUNTER_INDEX_TO_JUDGE`.
4. Points while stopped. `POINTS_ACCEPTED_WHEN_TIMER_STOPPED`.
5. Other firmware. No const: frames decide.
6. `TECH_PAUSE_SECONDS`.
7. First-technical window. `FIRST_TECHNICAL_WINDOW_TICKS`.

**Only the device can answer: found while writing this plan**

- H8. Does any frame follow an idle `B1`? Decides how fast a silent box is found. Part of check 2.
- H9. Why does the tally cell drop to 00 before the new value (`06-team` 220.497)? Held for `TALLY_SETTLE_MS`; a longer drop would show.
- H10. What is the `61h` blip on judge 5 about 0.9 s after a traditional autostop (`05-trad` 8.178)? Passed through. If it comes at the end of a real bout, the last frame still follows it about 100 ms later.
- H11. What are the `62h` on judges 4 and 5 in the team tul result frame (`06-team` 319.764)? Cards come from the stage, so a result is not affected; a real level-two deduction appearing only there would be. The same for team tul with level two presses: not recorded.
- H12. Not recorded: a final round decided by time in personal sparring, a break that runs out by itself, the team extra bout and its fight number, team third warning, tul levels 2 and 3. The tracker passes frames through; a golden test comes with the recording.
- H13. What does `СБРОС` send? If it clears with no `D4`, it reads as a reset and costs one prompt.
- H14. The box's real FTDI PID. All five common ones are listed; only this box's is needed.
- H15. What mode is the box in after a clear in team mode? The idle reads like sparring, and the next run goes at 1:00 (`06-team` 63.439 to 69.582). The program's bout decides meanwhile.

**The owner's call**

- O3. Names on the line: `name`, line feed, `club`, cut to 20 bytes, as the old program did. The box has no text display we know of, so this only matters if something reads it back. Keep, or send the name alone?
- O5. About 1.2 MB of anonymised recordings enter the repository as fixtures. They hold no names and no absolute time, and a test scans them. If that is too much to keep in history, `05-trad` can be cut to its three decisions, about 60 KB; the golden tests already use only those windows.

## Done when

- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check` and `cargo deny check licenses` pass locally and in CI; `cargo check -p champ-rachok` passes for `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`; `THIRD-PARTY-NOTICES.txt` lists `serialport`.
- `#![forbid(unsafe_code)]` is in `champ-rachok`; `tests/only_module.rs` passes; `champ-bout` has no new IO, and its `no_wall_clock_in_crate` test still passes; `grep -n "0x" crates/champ-bout/src` matches only the sound table.
- `RachokDevice` compiles as `Box<dyn JudgingDevice>`; `accepts_restore` reads `DEVICE_APPLIES_RESTORE` and nothing else does.
- `PROPTEST_CASES=2000 cargo test -p champ-rachok`: random bytes and truncated frames never panic, and any chunking gives the same frames.
- Golden tests pass per recording: `03-sparring-5` three warnings, `03-sparring-4` extra round and first technical won by Blue on 0-2-2, `03-sparring-2` breaks, `04-tul-1` and `04-tul-2` sums with judge 5 from the journal, `05-trad` one out of time and both, `06-team` votes 2-2-0 and 0-2-2 with the device's `0Fh` reported and never trusted. `tests/conformance.rs` passes with only its named exclusions.
- Every line of "Review Focus" has its named test passing in the task it points to.
- `tests/fixtures.rs` passes: only invented text in `B1`, no words outside frames, counts equal to the decoded logs. `git ls-files` shows no `.pcapng`, nothing under `legacy/original/`, and no extraction tool.
- No code counts presses: `grep -rni "press" crates/champ-rachok/src` shows only `TulCounters` docs and the word in comments saying so.
- The seven checks of Task 13 are listed with their constants. They are not a condition of this list: they need the owner and the device, and every one has a working default until then.
