# Stage 2a — Bout Engine, Rules Layer, Emulator and Journal Implementation Plan

> **Note:** the hardware capture of 06.11.2026 overrides this plan's guesses and control mapping; see `docs/legacy/10-rachok-capture.md`.

**Goal:** A pure, deterministic Rust model of the «Рачок» fight logic (`champ-bout`): the judging-device interface that stage 2b will implement for real hardware, a bout engine driven by explicit ticks, a rules layer that derives the correct result from snapshots where the firmware is wrong or ignorant (full-light, light-low, below-zero scores, 1–3–0 ties, tul votes, team vote sums), an on-screen emulator model and a manual mode on that engine, a per-bout append-only journal with crash recovery, protocol and replay, and the torn-record-safe journal file layer in `champ-store`.

**Architecture:** `champ-bout` is a library crate with no IO, no threads and no wall clock: time enters only as `Ticks` (firmware ticks, 100 per firmware second) passed to `Engine::advance`, and as `UnixMillis` timestamps passed to journal functions. `Engine` is the single state machine; `Emulator` and `ManualDevice` wrap it and both implement `JudgingDevice`. `rules.rs` works on `BoutState` snapshots only, so it gives the same answer for an emulator journal and a real-device journal; the engine and the rules layer share `decision::decide`, `penalties::effective` and `penalties::penalty_disqualifies`. `StateDiff` and `Journal` are value-level models consumed by stages 3+ and by `champ-store::bout_journal`, which is the only place that touches files. Nothing in this stage knows a byte of the serial protocol; `SoundCue::device_code` and the `Mode` indicators are the only firmware-number tables, and they are data, not parsing.

**Tech Stack:** Rust stable (workspace from stage 0), `serde` + `serde_derive` on all public value types, `thiserror` for error enums, `proptest` (dev) for property tests, `serde_json` + `crc32fast` in `champ-store`, `tempfile` (dev).

**Sources and priority:** `docs/specs/2026-11-05-champtkd-design.md` sections 2, 4.4, 4.5, 5, 6, 7 (sounds), 11, 12. On a conflict: owner decision **[З]**, then the newer federation document (`docs/legacy/09-judging-rules.md`, sections 2, 3, 5, 9, 10), then the rest. How the device behaves comes from the operator manual «Руководство по работе с системой» (facts used are restated in this plan; its text extract loses the button icons, so a press named only by an icon is a guess here), then `docs/legacy/07-firmware-analysis.md` (sections 4.3, 4.5, 6, 7, 8). Where a source marks a value **[Г]**, says "not resolved", or the manual's icon is lost, this plan does not guess silently: the default is a named constant in `crates/champ-bout/src/guesses.rs` and the question is listed at the end.

## Global Constraints

- License: Apache-2.0. Every dependency must have an Apache-2.0-compatible license; no GPL, AGPL or LGPL. Root has `LICENSE` and `NOTICE`.
- Platform: Windows 10 and 11, both `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`.
- `legacy/original/` is never committed and never read by the build. Do not copy any legacy asset (sounds, images, templates) into the product.
- No personal data in the repository: fixtures use invented names only.
- Library crates carry `#![forbid(unsafe_code)]`.
- Target for mat mode: 4 GB RAM, HDD, integrated graphics. Do not add heavy UI dependencies in this stage.
- `champ-bout` has no dependency on `std::time`, `std::thread`, `std::fs`, `std::net` or any crate that uses them; a test greps `src/` for `std::time`, `Instant::now`, `SystemTime` and fails on a hit.
- `champ-bout` does not depend on `champ-core` and this stage does not touch any stage 1 type. Stage 3 owns the one mapping from `WinBy` to `WinMethod` (stage 1 plan, line 948).
- Every behaviour that `07-firmware-analysis.md` marks **[Г]** or lists in its section 9, every press the manual names only by a lost icon, and every reading of `09-judging-rules.md` marked **[вывод]** that the owner has not confirmed is a `pub const` in `guesses.rs` with a doc comment naming the open question; engine code reads the constant, never a literal. Confirmed rules live next to the code that uses them, not in `guesses.rs`.
- When rules and firmware differ the engine follows the rules, and the difference is listed in the table below. `-15` team penalty keys are never implemented and never used.
- Journal records are never rewritten or deleted; the file layer is append-only and flushes every record.
- All `pub` types derive `Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize`; enums without data also derive `Copy, Hash`. `Phase`, `PauseCause`, `Resume`, `Awaiting`, `ExtraTimerKind`, `TulEffect` and `Outcome` also derive `Copy`.
- Commands: `cargo test -p champ-bout`, `cargo test -p champ-store`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check` must pass at the end of every task.

## Rules versus firmware

What the engine does (emulator, manual mode) and what the program does with a real device, which keeps its own behaviour.

| Topic | Rules (`09`) | Device (manual, `07`) | Engine | With a real device |
|---|---|---|---|---|
| Winner by votes | more votes and at least 2; 1–3–0 is a tie (§2.3) | ends or extends on `red != blue` as far as the code shows (§8) | `decide` | `derive` reports `ExtraRoundDue` and `ResultDiffersFromDevice` |
| First technical action | at least 2 judges (T32) | ends when votes diverge (§8) | `decide`, so 2 judges | same, prompt |
| Below zero | true score may be negative | "система в минус не уходит" (spec §5) | `effective` is signed | `derive` shows true scores and `TrueScoreBelowZero` |
| Full-light, light-low | every 3 remarks −1 point; remarks and warnings sum to disqualification | knows neither | `RuleSet` variant | `derive` prompts `DisqualifyNow` |
| Tul winner | votes on each judge's sum (§3.1) | compares 16-bit totals (§8) | votes | `decide_tul` from judge scores; device total ignored |
| Tul start value | 10.0 everywhere | manual: 10.0; firmware constants: 100/150/170 (§7) | 100 tenths | **cannot be reconciled without capture:** `TUL_FIRMWARE_START_TENTHS` |
| Tul handset | 0.2 per error, gross 0; level 2 steps 0.5 | handset labels 0.5, 1.0, 0 (`03`); codes `C0–C5` | `TUL_BUTTON_EFFECTS` | **level 1 has no matching label:** capture and `BC` block |
| Tul levels | individual 1; team and traditional 2 | manual: 717/727/737; 818/828 (third also "828"); 919/929 (third also "929") | indicator cycles as listed; individual scoring ignores the level | capture |
| Team match score | sum of judges' votes (§5.2) | `+15` on Ф1/Ф4, or judges top up to 0 and 4 | votes; the keys answer `CancelledByRules` | `derive_team_match`; device tally ignored |
| Team fight tie | counts as votes, no extra round per fight | manual's team page copies the sparring text; firmware: no extra round (§8) | no extra round per fight | votes |
| Missing team member | 4 per member (§5.2) | none | setting, default 5 **[З]** | same |
| Timers | no-show 1:00, coach 2:00, medical 3:00 cumulative per bout, equipment 3:00 (§2.6) | presets 1:00 or 2:00 for doctor and equipment, not cumulative; no no-show or coach timer | presets on buttons; `RuleClock` alongside | `RuleClock` on the laptop; **the device display can never show them** |
| Traditional 60–75 s | real seconds | firmware second is 0.9947 s, so 60 and 75 are 59.7 and 74.6 real seconds | firmware seconds, same as the device | device decides; shown as is |
| Penalties in extra time | not carried (T40 a.v) | unknown (`09` §10) | `PENALTIES_CARRY_INTO_EXTRA_TIME` | `derive` subtracts the value at the start of the period |

## Review Focus

1. Power loss while a journal record is half-written: `bout_journal::read` returns every earlier record intact and reports `torn_tail: true`; the torn bytes are dropped, never parsed. Test in Task 16.
2. Device restart mid-round (power cycle of the switch box): the emulator emits `Link(Restarted)` then a blank `State`; `RestoreState` with the journal's last state puts the engine into `Paused` with the same timer, points, round and penalties, so the timekeeper presses Старт and the round continues. Test in Task 12.
3. Two judges pressing in the same tick: both points are counted, two `StateChanged` outputs are emitted in call order, and neither is lost or merged. Test in Task 4.
4. Cancel with nothing to cancel (judge at 0 points presses CANCEL+2): points stay 0, no `StateChanged` is emitted, the input is reported as `Ignored { reason: NothingToCancel }`. Test in Task 4.
5. Doctor button during the break between rounds: the break countdown freezes, the doctor timer runs, and after the doctor timer (or Старт) the break resumes from where it stopped; the next round does not start by itself. Test in Task 3.
6. A snapshot whose timestamp is earlier than the previous record (laptop clock corrected mid-bout): the journal appends it with the next `seq`, the protocol orders rows by `seq`, and `last_state` returns it. Test in Task 15.
7. A snapshot whose timer is higher than the previous one while the previous snapshot said the timer was running (device reset or wrong device): the diff carries `Change::Timer { from, to }` with `to > from` and `StateDiff::timer_went_up()` is true, so stage 3 can warn the operator. Test in Task 14.

## File Structure

```
crates/champ-bout/
  Cargo.toml                 deps: serde (derive), thiserror; dev: proptest, serde_json
  src/lib.rs                 pub mod re-exports; forbid(unsafe_code)
  src/types.rs               Ticks, Side, JudgeId, Mode, TulLevel, ClockTime, SideState, RoundKind,
                             Votes, Flags, TeamTally, BoutState, SoundCue
  src/guesses.rs             named constants for every unconfirmed default
  src/setup.rs               RoundPreset, ExtraTimerPreset, RuleSet, TeamSetup, BoutSetup, SetupError, rule durations
  src/input.rs               Input, JudgeButton, TulButton, TkButton, OperatorInput, Output, IgnoreReason
  src/engine.rs              Engine, Phase, Awaiting, PauseCause, Resume, ExtraTimerKind, Outcome, WinBy, Edit, EditError
  src/timer.rs               tick processing: main timer, break, extra timers, last-seconds cue, round toggle
  src/rule_timers.rs         RuleTimerKind, RuleClock (no-show, coach, medical, equipment per 09 §2.6)
  src/scoring.rs             sparring points and cancel
  src/penalties.rs           referee handset, remarks, warnings, effective score, disqualification by rule set
  src/decision.rs            votes, decide, end of last round, extra round, first technical action
  src/tul.rs                 tul and team tul: levels, deductions, memory, votes on sums, another tul
  src/traditional.rs         traditional sparring: a stopwatch per team, 60–75 s window, auto-stop
  src/team.rs                team sparring: vote sums, +4, missing members, extra bout
  src/rules.rs               derive, derive_team_match, DerivedResult, Verdict, Prompt, DevicePointStorage
  src/device.rs              JudgingDevice trait, DeviceEvent, DeviceCommand, LinkEvent, Capabilities
  src/emulator.rs            Emulator (JudgingDevice over Engine)
  src/manual.rs              ManualDevice (JudgingDevice over Engine), ManualAction
  src/diff.rs                StateDiff, Change, diff(), apply()
  src/journal.rs             Journal, JournalRecord, RecordBody, OperatorAction, Protocol, replay, derived
  tests/scenario_sparring.rs end-to-end emulator scenario (Task 12)
  tests/props.rs             proptest strategies shared by property tests
crates/champ-store/
  Cargo.toml                 add champ-bout, serde_json, crc32fast; dev: tempfile
  src/lib.rs                 pub mod bout_journal
  src/bout_journal.rs        JournalWriter, read(), ReadReport, journal_file_name()
```

---

### Task 1: Value types and `BoutState`

**Files:**
- Create: `crates/champ-bout/src/types.rs`, `crates/champ-bout/src/guesses.rs`
- Modify: `crates/champ-bout/Cargo.toml` (add `serde = { version = "1", features = ["derive"] }`, `thiserror = "2"`, dev `proptest = "1"`, dev `serde_json = "1"`), `crates/champ-bout/src/lib.rs` (`pub mod types; pub mod guesses; pub use types::*;`)

**Interfaces:**
- Produces:

```rust
pub struct Ticks(pub u64);                       // firmware ticks since engine creation
pub const TICKS_PER_SECOND: u64 = 100;           // 07-firmware-analysis §3: 100 ticks = one firmware second
pub const TICK_NANOS: u64 = 9_947_000;           // real length of one tick; UIs convert wall clock with this
pub enum Side { Red, Blue }            impl Side { pub fn other(self) -> Side; pub fn index(self) -> usize; /* Red 0, Blue 1 */ pub const BOTH: [Side; 2]; }
pub struct JudgeId(u8);                impl JudgeId { pub fn new(n: u8) -> Option<JudgeId>; /* 1..=5 */ pub fn index(self) -> usize; /* 0..=4 */ pub fn number(self) -> u8; pub const ALL: [JudgeId; 5]; }
pub const JUDGE_COUNT: usize = 5;
pub enum TulLevel { One, Two, Three }
pub enum Mode { Sparring, Tul, TeamTul, TraditionalSparring, TeamSparring }
impl Mode {
    pub fn indicator(self) -> &'static str;      // "0 00","7 77","8 88","9 99","9 60"
    pub fn next(self) -> Mode;                   // F2 cycle in that order
    pub fn is_tul_like(self) -> bool;            // Tul, TeamTul, TraditionalSparring
    pub fn tul_levels(self) -> &'static [TulLevel];   // Tul [One,Two,Three]; TeamTul and TraditionalSparring [One,Two]; others []
    pub fn level_indicator(self, level: TulLevel) -> Option<&'static str>; // Tul 717/727/737, TeamTul 818/828, TraditionalSparring 919/929; else None
}
pub struct ClockTime { pub minutes: u8, pub seconds: u8 }
impl ClockTime { pub const ZERO: ClockTime; pub fn from_seconds(s: u16) -> ClockTime; /* caps at 99:59 */ pub fn total_seconds(self) -> u16; }
pub struct SideState { pub points: [u8; JUDGE_COUNT], pub remarks: u8, pub warnings: u8 }
    // points: sparring, judge's points (cell 5 unused); tul-like, judge's score in tenths (100 = 10.0; up to 200 when a two-tul sum is shown)
pub enum RoundKind { Regular, Extra, FirstTechnical }
pub struct Votes { pub red: u8, pub draw: u8, pub blue: u8 }
pub struct Flags { pub in_break: bool, pub main_timer_running: bool, pub extra_timer_running: bool }
pub struct TeamTally { pub red: u8, pub blue: u8, pub draws: u8 }   // sums of judges' votes across fights, 09 §5.2; draws is kept but never decides
pub struct BoutState {
    pub mode: Mode, pub timer: ClockTime, pub red: SideState, pub blue: SideState,
    pub round: u8, pub round_kind: RoundKind, pub votes: Votes, pub flags: Flags,
    pub team: Option<TeamTally>,     // Some only in TeamSparring; stage 2b maps it to the judge-5 cells
}
    // round: fight number in TeamSparring (6 = extra bout); tul number in tul-like modes; 9 and 0 alternating in FirstTechnical
impl BoutState { pub fn blank(mode: Mode) -> BoutState; /* timer 0:00, all zero, round 1, Regular, team Some(zeros) iff TeamSparring */ pub fn side(&self, s: Side) -> &SideState; pub fn side_mut(&mut self, s: Side) -> &mut SideState; }
pub enum SoundCue { PowerOn, FrameFromPc, RoundStart, Stop, LastSeconds, TechPauseEnd, EquipmentEnd, DoctorEnd, TulA, TulB, TulC, TulD, Silence }
```

`guesses.rs` starts with: `pub const SIDE_A_IS_RED: bool = true;` (doc: frame side A ↔ colour, §4.3 [Г]; used only by stage 2b, declared here so all guesses live in one file).

- [ ] **Step 1: Write the failing tests** in `types.rs`:

```rust
#[test] fn clock_time_from_seconds() {
    assert_eq!(ClockTime::from_seconds(125), ClockTime { minutes: 2, seconds: 5 });
    assert_eq!(ClockTime::from_seconds(6000), ClockTime { minutes: 99, seconds: 59 });
    assert_eq!(ClockTime::from_seconds(90).total_seconds(), 90);
}
#[test] fn judge_id_range() { assert!(JudgeId::new(0).is_none()); assert!(JudgeId::new(6).is_none()); assert_eq!(JudgeId::new(5).unwrap().index(), 4); assert_eq!(JudgeId::new(5).unwrap().number(), 5); }
#[test] fn mode_cycle_and_indicators() {
    let mut m = Mode::Sparring; let mut seen = vec![];
    for _ in 0..5 { seen.push(m.indicator()); m = m.next(); }
    assert_eq!(seen, ["0 00", "7 77", "8 88", "9 99", "9 60"]); assert_eq!(m, Mode::Sparring);
}
#[test] fn level_indicators_per_manual() {
    let codes = |m: Mode| m.tul_levels().iter().map(|l| m.level_indicator(*l).unwrap()).collect::<Vec<_>>();
    assert_eq!(codes(Mode::Tul), ["717", "727", "737"]);
    assert_eq!(codes(Mode::TeamTul), ["818", "828"]);
    assert_eq!(codes(Mode::TraditionalSparring), ["919", "929"]);
    assert!(Mode::Sparring.tul_levels().is_empty()); assert_eq!(Mode::TeamSparring.level_indicator(TulLevel::One), None);
}
#[test] fn blank_state() {
    let s = BoutState::blank(Mode::Sparring);
    assert_eq!(s.round, 1); assert_eq!(s.timer, ClockTime::ZERO); assert_eq!(s.team, None);
    assert_eq!(BoutState::blank(Mode::TeamSparring).team, Some(TeamTally { red: 0, blue: 0, draws: 0 }));
}
#[test] fn state_serde_round_trip() { let s = BoutState::blank(Mode::Tul); let j = serde_json::to_string(&s).unwrap(); assert_eq!(serde_json::from_str::<BoutState>(&j).unwrap(), s); }
#[test] fn no_wall_clock_in_crate() { /* read every file under src/ with include_str!-free std::fs in the test; assert none contains "std::time", "Instant::now", "SystemTime" */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout`. Expected: compile errors, items not found.
- [ ] **Step 3: Implement** — `types.rs` as above; `serde_json` as a dev-dependency only. `Side::other`, `Mode::next`, `ClockTime::from_seconds` (`min(s, 5999)`), `BoutState::blank`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → 7 passed (plus the stage-0 placeholder).
- [ ] **Step 5: Commit** — `feat(bout): value types and BoutState`

---

### Task 2: Bout setup, modes, presets and rule durations

**Files:**
- Create: `crates/champ-bout/src/setup.rs`
- Modify: `crates/champ-bout/src/guesses.rs`, `crates/champ-bout/src/lib.rs`

**Interfaces:**
- Consumes: `Mode` from Task 1.
- Produces:

```rust
pub struct RoundPreset { pub seconds: u16, pub rounds: u8 }
pub const ROUND_PRESETS: [RoundPreset; 7];        // 120×2, 90×2, 60×2, 120×1, 90×1, 60×1, 180×1 (Ф1 cycle order, manual)
pub const TEAM_ROUND_PRESETS: [RoundPreset; 3];   // 60×5, 90×5, 120×5 (§7, index in 5:AE)
pub struct ExtraTimerPreset { pub equipment_seconds: u16, pub doctor_seconds: u16 }   // Copy, like RoundPreset
impl ExtraTimerPreset { pub fn indicator(self) -> &'static str; /* "9 11","9 21","9 12","9 22" by (equipment, doctor); other pairs "9 00" */ }
pub const EXTRA_TIMER_PRESETS: [ExtraTimerPreset; 4]; // (120,120), (120,60), (60,120), (60,60) as (equipment, doctor) — Ф3 cycle order, manual
pub const BREAK_SECONDS_FULL: u16 = 60; pub const BREAK_SECONDS_HALF: u16 = 30;
pub const EXTRA_ROUND_SECONDS: u16 = 60;          // T32 a, §7
pub const TEAM_EXTRA_BOUT_SECONDS: u16 = 120;     // T32 b.ii
pub const MAX_POINTS: u8 = 99;                    // firmware clamps 0–99
// 09 §2.6: rule durations, independent of firmware presets
pub const RULE_NO_SHOW_SECONDS: u16 = 60; pub const RULE_COACH_SECONDS: u16 = 120;
pub const RULE_MEDICAL_SECONDS: u16 = 180; /* cumulative per bout */ pub const RULE_EQUIPMENT_SECONDS: u16 = 180;
pub enum RuleSet { Standard, FullLight, LightLow }   // firmware knows only Standard; 09 §2.2, §2.4
pub const DEFAULT_MISSING_MEMBER_PENALTY: u8 = 5;    // spec §5 [З]; rules say 4 per member; the setting decides
pub const MAX_MISSING_MEMBERS: u8 = 2;               // 09 §5.1: minimum team of 3
pub struct TeamSetup { pub missing_member_penalty: u8, pub red_missing: u8, pub blue_missing: u8 }
pub struct Participant { pub name: String, pub club: String }
pub struct BoutSetup { pub red: Participant, pub blue: Participant, pub category: String, pub bout_number: u16,
    pub mode: Mode, pub rules: RuleSet, pub round_seconds: u16, pub rounds: u8, pub break_seconds: u16, pub extra_timers: ExtraTimerPreset,
    pub tuls_per_meeting: u8, pub team: TeamSetup }
impl BoutSetup { pub fn sparring(preset: RoundPreset) -> BoutSetup; /* Sparring, Standard, break 60, EXTRA_TIMER_PRESETS[EXTRA_TIMER_DEFAULT_INDEX], 1 tul, default TeamSetup, empty names, bout 0 */
                 pub fn with_mode(self, mode: Mode) -> BoutSetup; pub fn with_rules(self, rules: RuleSet) -> BoutSetup; pub fn with_tuls(self, tuls: u8) -> BoutSetup;
                 pub fn validate(&self) -> Result<(), SetupError>; }
#[derive(thiserror::Error)] pub enum SetupError { RoundSecondsOutOfRange(u16), RoundsOutOfRange(u8), BreakSecondsOutOfRange(u16), TeamSparringNeedsFiveRounds(u8),
    TulsPerMeetingOutOfRange(u8), RuleSetNeedsSparringMode, TooManyMissingMembers(u8) }
```

`guesses.rs` adds `pub const TECH_PAUSE_SECONDS: u16 = 60;` (§4.5 `D0`, "по умолчанию 1:00" [Г]) and `pub const EXTRA_TIMER_DEFAULT_INDEX: usize = 3;` (the preset active at power-on; the manual gives only the cycle, the old plan's `9 11` is kept).

Validation rules: `round_seconds` in `1..=5999` unless `mode.is_tul_like()` (then ignored, the engine shows 0:00); `rounds` in `1..=9`; `TeamSparring` requires `rounds == 5`; `break_seconds` in `0..=5999`; `tuls_per_meeting` in `1..=2` for `Tul` and `TeamTul` (spec §5 [З]), ignored otherwise; `rules != Standard` requires `Mode::Sparring` (full-light and light-low are personal only, 09 §2.1); `red_missing` and `blue_missing` at most `MAX_MISSING_MEMBERS` in `TeamSparring`.

- [ ] **Step 1: Write the failing tests** in `setup.rs`:

```rust
#[test] fn presets_match_manual() {
    assert_eq!(ROUND_PRESETS.map(|p| (p.seconds, p.rounds)), [(120,2),(90,2),(60,2),(120,1),(90,1),(60,1),(180,1)]);
    assert_eq!(TEAM_ROUND_PRESETS.map(|p| (p.seconds, p.rounds)), [(60,5),(90,5),(120,5)]);
    assert_eq!(EXTRA_TIMER_PRESETS.map(|p| p.indicator()), ["9 22","9 21","9 12","9 11"]);
    assert_eq!(EXTRA_TIMER_PRESETS[2].doctor_seconds, 120);
}
#[test] fn rule_durations_match_09() { assert_eq!((RULE_NO_SHOW_SECONDS, RULE_COACH_SECONDS, RULE_MEDICAL_SECONDS, RULE_EQUIPMENT_SECONDS), (60, 120, 180, 180)); }
#[test] fn default_sparring_setup_is_valid() {
    let s = BoutSetup::sparring(ROUND_PRESETS[0]); assert_eq!(s.validate(), Ok(()));
    assert_eq!(s.rules, RuleSet::Standard); assert_eq!(s.team.missing_member_penalty, 5); assert_eq!(s.tuls_per_meeting, 1);
}
#[test] fn team_sparring_requires_five_rounds() {
    let s = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamSparring);
    assert_eq!(s.validate(), Err(SetupError::TeamSparringNeedsFiveRounds(2)));
}
#[test] fn out_of_range_values_rejected() { /* round_seconds 0 → RoundSecondsOutOfRange(0); rounds 10 → RoundsOutOfRange(10); break 6000 → BreakSecondsOutOfRange(6000) */ }
#[test] fn tul_ignores_round_seconds() { let mut s = BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul); s.round_seconds = 0; assert_eq!(s.validate(), Ok(())); }
#[test] fn tuls_per_meeting_is_one_or_two() {
    assert_eq!(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::Tul).with_tuls(2).validate(), Ok(()));
    assert_eq!(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(Mode::TeamTul).with_tuls(3).validate(), Err(SetupError::TulsPerMeetingOutOfRange(3)));
}
#[test] fn full_light_needs_sparring_mode() {
    assert_eq!(BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::FullLight).validate(), Ok(()));
    assert_eq!(BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::LightLow).with_mode(Mode::Tul).validate(), Err(SetupError::RuleSetNeedsSparringMode));
}
#[test] fn too_many_missing_members_rejected() { /* TEAM_ROUND_PRESETS[0], TeamSparring, red_missing 3 → TooManyMissingMembers(3) */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout setup` → compile errors.
- [ ] **Step 3: Implement** `setup.rs` as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout setup` → 9 passed.
- [ ] **Step 5: Commit** — `feat(bout): bout setup, rule sets, presets and rule durations`

---

### Task 3: Engine skeleton, controls and timers

**Files:**
- Create: `crates/champ-bout/src/input.rs`, `crates/champ-bout/src/engine.rs`, `crates/champ-bout/src/timer.rs`, `crates/champ-bout/src/rule_timers.rs`, `crates/champ-bout/tests/props.rs`
- Modify: `crates/champ-bout/src/guesses.rs`, `crates/champ-bout/src/lib.rs`

**Interfaces:**
- Consumes: Tasks 1–2.
- Produces:

```rust
// rule_timers.rs
pub enum RuleTimerKind { NoShow, CoachReplacement, Medical, Equipment }
pub struct RuleClock { /* active: Option<(RuleTimerKind, Side, u16)>, medical_used: [u16; 2] */ }
impl RuleClock {
    pub fn new() -> RuleClock;
    pub fn start(&mut self, kind: RuleTimerKind, side: Side) -> Result<u16, IgnoreReason>;  // remaining seconds; Medical continues from what is left for that side; none left → RuleTimerExhausted; one active → ExtraTimerActive
    pub fn on_second(&mut self) -> Option<(RuleTimerKind, Side)>;                            // one second passed; Some when the active timer reaches 0
    pub fn stop(&mut self);                                                                  // keeps the medical remainder
    pub fn active(&self) -> Option<(RuleTimerKind, Side, u16)>;  pub fn medical_remaining(&self, side: Side) -> u16;
}

// input.rs
pub enum TulButton { B1, B2, B3 }                            // physical handset buttons 1/2/3 in tul-like modes; meaning in guesses::TUL_BUTTON_EFFECTS
pub enum JudgeButton { Point { side: Side, value: u8 }, Cancel { side: Side, value: u8 },   // value 1..=3
                       Tul { performer: Side, button: TulButton }, TulCancel { performer: Side, button: TulButton } }
pub enum TkButton { Start /*Старт: starts each round, see guesses*/, Stop /*10h*/, Pause /*30h*/, RoundAbort /*40h*/, TechPause /*11h*/,
                    Equipment /*21h*/, Doctor /*41h*/, FirstTechnical /*до ТЕХ Д 31h*/, F1, F2, F3, F4 }
pub enum OperatorInput { RuleTimer { kind: RuleTimerKind, side: Side }, DisqualifyFighter { side: Side } }   // no firmware button; program side, operator screen
pub enum Input { Judge { judge: JudgeId, button: JudgeButton }, Timekeeper(TkButton), Operator(OperatorInput) }
pub enum IgnoreReason { Paused, Finished, NotInThisPhase, NotInThisMode, NotInTheseRules, CancelledByRules, NothingToCancel, AtCap, ExtraTimerActive, RuleTimerExhausted, BadValue }
pub enum Output { StateChanged(BoutState), Sound(SoundCue), RuleTimerExpired { kind: RuleTimerKind, side: Side }, Ignored { input: Input, reason: IgnoreReason } }

// engine.rs
pub enum ExtraTimerKind { Doctor, Equipment, TechPause, Rule(RuleTimerKind, Side) }
pub enum PauseCause { Button, Extra(ExtraTimerKind) }
pub enum Resume { Round, Break, Ready }
pub enum Awaiting { ExtraRound, FirstTechnical, AnotherTul }
pub enum Phase { Setup, Ready, Running, Paused { cause: PauseCause, resume_to: Resume }, Break, Awaiting(Awaiting), Finished }
pub enum WinBy {                       // 09 §2.5; table in Task 6
    Votes, ExtraRound, FirstTechnical, Warnings, PenaltySum, Disqualification, NoShow, EquipmentNotReplaced, CoachNotReplaced,
    MedicalTimeExceeded, CannotContinueOpponentAtFault, CannotContinueOwnFault, BothInjuredOnPoints, RefusedOfficials, ProtestDecision, MatchScore, Operator }
pub struct Outcome { pub winner: Side, pub by: WinBy }
pub struct Engine { /* setup, state: BoutState, phase, now: Ticks, sub_second: u8 (0..100), extra: Option<(ExtraTimerKind, u16 remaining)>, rule_clock: RuleClock, outcome, round_seconds_current: u16, internals added by later tasks */ }
impl Engine {
    pub fn new(setup: BoutSetup) -> Result<Engine, SetupError>;     // phase Setup, state blank, timer = round length (0:00 for tul-like)
    pub fn setup(&self) -> &BoutSetup;  pub fn state(&self) -> &BoutState;  pub fn phase(&self) -> Phase;
    pub fn outcome(&self) -> Option<Outcome>;  pub fn now(&self) -> Ticks;  pub fn extra_timer(&self) -> Option<(ExtraTimerKind, u16)>;
    pub fn apply(&mut self, input: Input) -> Vec<Output>;
    pub fn advance(&mut self, until: Ticks) -> Vec<Output>;           // processes ticks now+1..=until one by one; until <= now → empty
    pub fn restore(&mut self, state: BoutState);                       // see rules below
}
```

`guesses.rs` adds: `ROUND_START_CUE: Option<SoundCue> = Some(SoundCue::RoundStart)` (§4.5 `D5` [Г]); `ROUND_END_CUE: Option<SoundCue> = Some(SoundCue::Stop)` (§4.5 `D4` [В] for end of bout, [Г] for end of a non-final round); `LAST_SECONDS_BELOW: u16 = 12` (§4.5 `D8` [Ф] for the threshold, [Г] for whether 0 also sounds; default: not); `START_IS_FIRMWARE_20H: bool = true` (the manual says Старт starts the round, `07` §6 tentatively put Старт on `40h` and Пуск on `20h`, and the older manual has Пуск start the bout and Старт clear the board; the extract lost the icons; only stage 2b and the emulator's button labels read this); `START_SKIPS_BREAK: bool = true` (manual: for the next round "also press Старт", without saying the break must end); `START_AFTER_FINISH_RESETS: bool = true` (§8 "до нажатия Пуск/Стоп, потом сброс").

Control rules (manual «МАСОГИ», «ФУНКЦИОНАЛЬНЫЕ КЛАВИШИ»; firmware §8); every cue uses `SoundCue` from Task 1:
- `F1` cycles `ROUND_PRESETS` (`TEAM_ROUND_PRESETS` in TeamSparring), `F2` cycles mode (state becomes `blank(new_mode)`), `F3` cycles `EXTRA_TIMER_PRESETS`; only in `Phase::Setup`, otherwise `Ignored { NotInThisPhase }`. `F4` in Sparring toggles break 60↔30, only in `Setup`. `F4` in a tul-like mode switches the level (Task 7). `F4` in TeamSparring → `Ignored { NotInThisMode }` in `Setup`; Task 9 covers the rest.
- `Start` in `Setup`/`Ready` → `Running`, `flags.main_timer_running = true`, `ROUND_START_CUE`; a `Regular` round with `timer == ZERO` first takes the round length. `Start` in `Paused` → resume to `resume_to`, cancelling any extra timer and stopping the rule clock. `Start` in `Break`, if `START_SKIPS_BREAK` → as break end, then running. `Start` in `Running` → `Ignored { NotInThisPhase }` in sparring modes. `Start` in `Finished`, if `START_AFTER_FINISH_RESETS` → new bout as below. Task 6 adds `Awaiting`.
- `Stop` cancels the bout (manual: «Для отмены боя нажмите СТОП»): in any phase but `Setup`, `Sound(Stop)`, a new bout with the same setup: phase `Setup`, blank state, timer = round length, `outcome = None`. In `Setup` → `Ignored { NotInThisPhase }`. Tul-like modes differ (Task 7, §6 "в режимах туль — очистка").
- `RoundAbort` (`40h`, §6 "остановка раунда без признака «бой окончен»"): in `Running` → `Ready`, timer reset to round length, points kept; in `Break` → `Ready` at once; elsewhere `Ignored { NotInThisPhase }`.
- One tick: `sub_second += 1`; at 100 → `sub_second = 0` and the countdown decrements by one second (main timer in `Running`, break timer in `Break`, extra timer in `Paused { Extra }`). `flags.main_timer_running` is true only in `Running` and `Break`.
- In `Running`, after each decrement with `timer.total_seconds()` in `1..LAST_SECONDS_BELOW` → `Sound(LastSeconds)`.
- Main timer reaches 0 → `end_round()`: `ROUND_END_CUE`; if `round < rounds` → `Break` with `timer = break_seconds`, `flags.in_break = true`, `round += 1`; if `round == rounds` → in this task `Phase::Finished` with `outcome = None` (Task 6 replaces this branch with the decision).
- `Break` reaching 0 → `Ready`, `timer = round length`, `in_break = false`.
- `Pause` in `Running` → `Paused { Button, Round }`; in `Break` → `Paused { Button, Break }`; elsewhere `Ignored`.
- `Doctor`/`Equipment`/`TechPause` (only `Sparring`/`TeamSparring`, else `Ignored { NotInThisMode }`) in `Running`/`Break`/`Paused { Button, _ }` → `Paused { Extra(kind), resume_to }` with the extra timer = preset doctor/equipment seconds or `TECH_PAUSE_SECONDS`; `flags.extra_timer_running = true`. While an extra timer runs, another extra-timer button → `Ignored { ExtraTimerActive }`. When it reaches 1 second → `Sound(DoctorEnd | EquipmentEnd | TechPauseEnd)` (§4.5: cue sent at 0:01). At 0 → extra timer cleared, phase stays `Paused { Button, resume_to }`.
- `Operator(RuleTimer { kind, side })` in any mode, in `Setup`/`Ready`/`Running`/`Break`/`Paused { Button, _ }`: `rule_clock.start`; error → `Ignored` with that reason; otherwise `Paused { Extra(Rule(kind, side)), resume_to }` (`Resume::Ready` from `Setup`/`Ready`). Durations are `RULE_*`, independent of `setup.extra_timers`. At 0 → `Output::RuleTimerExpired { kind, side }`, phase stays `Paused { Button, resume_to }`, **the engine does not end the bout**: the chair decides, the operator records it (Task 13). No cue is known. Elsewhere `Ignored { NotInThisPhase }`.
- Until Tasks 4 and 7 land, every `Input::Judge` → `Ignored { NotInThisMode }`; until Task 9, `DisqualifyFighter` likewise.
- `restore(state)`: replaces `state`; `phase = Paused { Button, Round }` if `state.timer != ZERO && !state.flags.in_break`, `Paused { Button, Break }` if `in_break`, else `Ready`; `extra = None`; `outcome = None`.

- [ ] **Step 1: Write the failing tests** in `timer.rs` (helper `fn eng() -> Engine` = `Engine::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap()`, 2:00 × 2; `fn tk(e, b)` = `e.apply(Input::Timekeeper(b))`):

```rust
#[test] fn start_runs_and_counts_down() {
    let mut e = eng(); tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Running); assert!(e.state().flags.main_timer_running);
    e.advance(Ticks(100)); assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 59 });
    e.advance(Ticks(150)); assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 59 });   // half-second: no change
}
#[test] fn pause_freezes_and_start_resumes() { /* Running, advance 500, Pause, advance 1000 → still 1:55, Start → Running, advance to 1600 → 1:54 */ }
#[test] fn last_seconds_cue_from_eleven() {
    let mut e = eng(); tk(&mut e, TkButton::Start);
    let out = e.advance(Ticks(120 * 100));
    assert_eq!(out.iter().filter(|o| matches!(o, Output::Sound(SoundCue::LastSeconds))).count(), 11);
}
#[test] fn round_end_goes_to_break_then_ready() {
    let mut e = eng(); tk(&mut e, TkButton::Start);
    let out = e.advance(Ticks(12_000));
    assert!(out.contains(&Output::Sound(SoundCue::Stop)));
    assert_eq!(e.phase(), Phase::Break); assert_eq!(e.state().round, 2); assert!(e.state().flags.in_break);
    assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 0 });
    e.advance(Ticks(18_000)); assert_eq!(e.phase(), Phase::Ready); assert_eq!(e.state().timer, ClockTime { minutes: 2, seconds: 0 });
}
#[test] fn start_in_break_starts_next_round() {
    let mut e = eng(); tk(&mut e, TkButton::Start); e.advance(Ticks(12_000)); tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), if START_SKIPS_BREAK { Phase::Running } else { Phase::Break });
}
#[test] fn stop_cancels_the_bout() {
    let mut e = eng(); tk(&mut e, TkButton::Start); e.advance(Ticks(1_000));
    let out = tk(&mut e, TkButton::Stop);
    assert!(out.contains(&Output::Sound(SoundCue::Stop)));
    assert_eq!(e.phase(), Phase::Setup); assert_eq!(e.outcome(), None); assert_eq!(e.state().round, 1);
    assert_eq!(e.state().timer, ClockTime { minutes: 2, seconds: 0 });
    assert!(matches!(tk(&mut e, TkButton::Stop)[0], Output::Ignored { reason: IgnoreReason::NotInThisPhase, .. }));
}
#[test] fn doctor_during_round_pauses_and_counts_extra_timer() {
    let mut e = eng(); tk(&mut e, TkButton::Start); e.advance(Ticks(1000)); tk(&mut e, TkButton::Doctor);
    assert_eq!(e.phase(), Phase::Paused { cause: PauseCause::Extra(ExtraTimerKind::Doctor), resume_to: Resume::Round });
    assert_eq!(e.extra_timer(), Some((ExtraTimerKind::Doctor, 60)));
    let out = e.advance(Ticks(1000 + 59 * 100)); assert!(out.contains(&Output::Sound(SoundCue::DoctorEnd)));
    e.advance(Ticks(1000 + 60 * 100)); assert_eq!(e.extra_timer(), None); assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 50 });
    assert_eq!(e.phase(), Phase::Paused { cause: PauseCause::Button, resume_to: Resume::Round });
}
#[test] fn doctor_during_break_freezes_break_and_resumes_it() {   // Review Focus 5
    let mut e = eng(); tk(&mut e, TkButton::Start); e.advance(Ticks(12_000)); e.advance(Ticks(13_000)); // break at 0:50
    tk(&mut e, TkButton::Doctor); e.advance(Ticks(20_000));
    assert_eq!(e.state().timer, ClockTime { minutes: 0, seconds: 50 }); assert!(e.state().flags.in_break);
    tk(&mut e, TkButton::Start); assert_eq!(e.phase(), Phase::Break);
    e.advance(Ticks(24_900)); assert_eq!(e.phase(), Phase::Break); assert_eq!(e.state().timer, ClockTime { minutes: 0, seconds: 1 });
    e.advance(Ticks(25_000)); assert_eq!(e.phase(), Phase::Ready);   // 50 s of break remained after the resume at tick 20 000
}
#[test] fn second_extra_timer_is_ignored_while_one_runs() { /* Doctor then Equipment → Ignored { reason: ExtraTimerActive } */ }
#[test] fn extra_timer_buttons_ignored_in_tul() { /* Mode::Tul, Doctor → Ignored { reason: NotInThisMode } */ }
#[test] fn round_abort_keeps_points() { /* Running at 1:30 with red judge1 = 2 (set via state_mut test helper) → RoundAbort → Ready, timer 2:00, points unchanged */ }
#[test] fn f_keys_only_in_setup() { /* F1 in Setup → round length 1:30; F1 in Running → Ignored NotInThisPhase; F4 toggles break 60→30→60; F2 → Mode::Tul and blank state; F3 from 9 11 → 9 22 */ }
#[test] fn restore_puts_engine_in_pause() { /* restore state timer 1:05 round 2 → Paused{Button,Round}; Start → Running; advance 100 → 1:04 */ }
#[test] fn advance_backwards_is_noop() { /* advance(Ticks(500)) then advance(Ticks(100)) → empty Vec, now still 500 */ }
```

In `rule_timers.rs`:

```rust
#[test] fn rule_timer_durations() {
    let mut c = RuleClock::new();
    assert_eq!(c.start(RuleTimerKind::NoShow, Side::Red), Ok(60)); c.stop();
    assert_eq!(c.start(RuleTimerKind::CoachReplacement, Side::Red), Ok(120)); c.stop();
    assert_eq!(c.start(RuleTimerKind::Equipment, Side::Red), Ok(180));
    assert_eq!(c.start(RuleTimerKind::Medical, Side::Blue), Err(IgnoreReason::ExtraTimerActive));
}
#[test] fn medical_is_cumulative_per_side_and_continues_from_remainder() {
    let mut c = RuleClock::new();
    c.start(RuleTimerKind::Medical, Side::Red).unwrap(); for _ in 0..100 { assert_eq!(c.on_second(), None); } c.stop();
    assert_eq!(c.medical_remaining(Side::Red), 80); assert_eq!(c.medical_remaining(Side::Blue), 180);
    assert_eq!(c.start(RuleTimerKind::Medical, Side::Red), Ok(80));
    for _ in 0..79 { assert_eq!(c.on_second(), None); }
    assert_eq!(c.on_second(), Some((RuleTimerKind::Medical, Side::Red)));
    assert_eq!(c.start(RuleTimerKind::Medical, Side::Red), Err(IgnoreReason::RuleTimerExhausted));
}
#[test] fn rule_timer_pauses_engine_and_does_not_end_the_bout() {
    let mut e = eng(); tk(&mut e, TkButton::Start); e.advance(Ticks(1000));
    e.apply(Input::Operator(OperatorInput::RuleTimer { kind: RuleTimerKind::CoachReplacement, side: Side::Blue }));
    assert_eq!(e.extra_timer(), Some((ExtraTimerKind::Rule(RuleTimerKind::CoachReplacement, Side::Blue), 120)));
    let out = e.advance(Ticks(1000 + 120 * 100));
    assert!(out.contains(&Output::RuleTimerExpired { kind: RuleTimerKind::CoachReplacement, side: Side::Blue }));
    assert_eq!(e.outcome(), None); assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 50 });
}
#[test] fn no_show_timer_runs_before_the_bout() { /* Setup: RuleTimer NoShow Red → Paused{Extra, resume_to: Ready}, 60; expires → Output; Start → Ready; Start → Running */ }
```

Property tests in `tests/props.rs` (strategies: `any_tk_button()`, `any_judge_input()`, `any_input()`, `any_bout_input()` = `any_input()` without `F1`–`F4`, `small_ticks()` 1..=300):

```rust
proptest! { #[test] fn timer_never_increases_while_running(seq in vec((any_tk_button(), small_ticks()), 0..40)) {
    /* sparring 2:00×2; for each (button, dt): apply, record (phase, timer); advance(now+dt); if phase before was Running and still Running: timer_after <= timer_before */ }
  #[test] fn timer_never_changes_while_paused(seq in vec((any_tk_button(), small_ticks()), 0..40)) { /* if phase is Paused{..} before and after an advance: timer unchanged */ } }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout timer` → compile errors.
- [ ] **Step 3: Implement** — `engine.rs` holds `Engine` and `apply` dispatch; `timer.rs` holds `pub(crate) fn tick(e: &mut Engine, out: &mut Vec<Output>)`, `pub(crate) fn end_round(e, out)` and `pub(crate) fn reset_bout(e, out)`; `rule_timers.rs` as specified, with no knowledge of `Engine` so stage 3 can run a `RuleClock` beside a real device. `apply` emits exactly one `StateChanged` when `state` differs after the input, none otherwise. `advance` emits `StateChanged` after each tick that changed `state`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed including the two properties.
- [ ] **Step 5: Commit** — `feat(bout): engine skeleton, controls, timers, rule timers`

---

### Task 4: Sparring scoring and cancel

**Files:**
- Create: `crates/champ-bout/src/scoring.rs`
- Modify: `crates/champ-bout/src/engine.rs` (dispatch `Input::Judge` with `Point`/`Cancel`), `crates/champ-bout/src/guesses.rs`

**Interfaces:**
- Consumes: `Engine`, `Input`, `Output` from Task 3; `RuleSet`.
- Produces: `pub(crate) fn score(e: &mut Engine, judge: JudgeId, side: Side, delta: i8, out: &mut Vec<Output>)`; guesses `pub const POINTS_ACCEPTED_WHEN_TIMER_STOPPED: bool = true;` (firmware §8: points rejected only during pause [Ф]; whether `Ready`/`Break` count is [Г]) and `pub const PENALTY_HANDSET: u8 = 5;` (remarks and warnings come from handset 5, the referee's; §6 only shows they reach DA3 from DA4; confirmed at hardware capture).

Rules: judges 1–4 score; handset `PENALTY_HANDSET` in `Sparring`/`TeamSparring` scores nothing (in this task its presses → `Ignored { NotInThisMode }`; Task 5 routes them). `Point { value }` with `value` outside `1..=3` → `Ignored { BadValue }`. `RuleSet::LightLow` accepts only `value == 1` (09 §2.2: leg techniques to the middle and upper level are not scored) → otherwise `Ignored { NotInTheseRules }`. Accepted unless phase is `Paused { .. }` (→ `Ignored { Paused }`), `Finished` (→ `Ignored { Finished }`), `Awaiting(_)` (→ `Ignored { NotInThisPhase }`), or (`Setup`/`Ready`/`Break` and `!POINTS_ACCEPTED_WHEN_TIMER_STOPPED`) (→ `Ignored { NotInThisPhase }`). Points saturate at `MAX_POINTS` (→ `Ignored { AtCap }` when already 99). `Cancel { value }` subtracts `value`, saturating at 0; if the judge's points for that side are already 0 → `Ignored { NothingToCancel }`, no state change. In tul-like modes `Point`/`Cancel` → `Ignored { NotInThisMode }`.

- [ ] **Step 1: Write the failing tests** in `scoring.rs` (`fn pt(e, j, side, v)` = `e.apply(Input::Judge { judge: JudgeId::new(j).unwrap(), button: JudgeButton::Point { side, value: v } })`):

```rust
#[test] fn points_add_per_judge_and_side() {
    let mut e = eng(); tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red, 2); pt(&mut e, 1, Side::Red, 3); pt(&mut e, 3, Side::Blue, 1);
    assert_eq!(e.state().red.points, [5, 0, 0, 0, 0]); assert_eq!(e.state().blue.points, [0, 0, 1, 0, 0]);
}
#[test] fn two_judges_same_tick_both_counted() {   // Review Focus 3
    let mut e = eng(); tk(&mut e, TkButton::Start);
    let a = pt(&mut e, 2, Side::Red, 1); let b = pt(&mut e, 4, Side::Red, 3);
    assert!(matches!(a[0], Output::StateChanged(_))); assert!(matches!(b[0], Output::StateChanged(_)));
    assert_eq!(e.state().red.points, [0, 1, 0, 3, 0]);
}
#[test] fn cancel_subtracts_and_floors_at_zero() {   // Review Focus 4
    let mut e = eng(); tk(&mut e, TkButton::Start); pt(&mut e, 1, Side::Red, 2);
    e.apply(Input::Judge { judge: JudgeId::new(1).unwrap(), button: JudgeButton::Cancel { side: Side::Red, value: 3 } });
    assert_eq!(e.state().red.points[0], 0);
    let cancel = Input::Judge { judge: JudgeId::new(1).unwrap(), button: JudgeButton::Cancel { side: Side::Red, value: 2 } };
    assert_eq!(e.apply(cancel.clone()), vec![Output::Ignored { input: cancel, reason: IgnoreReason::NothingToCancel }]);
}
#[test] fn points_rejected_during_pause() { /* Start, Pause, pt → Ignored{Paused}; Doctor pause likewise */ }
#[test] fn points_capped_at_99() { /* 33 presses of 3 → 99; 34th → Ignored{AtCap} */ }
#[test] fn bad_value_rejected() { /* value 0 and 4 → Ignored{BadValue} */ }
#[test] fn sparring_points_ignored_in_tul_mode() { /* Mode::Tul → Ignored{NotInThisMode} */ }
#[test] fn referee_handset_adds_no_points() { /* Start; pt judge 5 → red.points[4] stays 0 */ }
#[test] fn light_low_scores_only_one_point_actions() {
    let mut e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::LightLow)).unwrap(); tk(&mut e, TkButton::Start);
    pt(&mut e, 1, Side::Red, 1); assert_eq!(e.state().red.points[0], 1);
    assert!(matches!(pt(&mut e, 1, Side::Red, 2)[0], Output::Ignored { reason: IgnoreReason::NotInTheseRules, .. }));
}
```

Property in `tests/props.rs`: `points_never_negative_and_never_above_cap(seq in vec(any_input(), 0..200))` — in sparring modes, after every `apply` and every `advance`, all ten point cells are in `0..=99` and no `StateChanged` ever shows a cell higher than `MAX_POINTS` (the type is `u8`, so the assertion guards against wrap-around on cancel). If `F2` leaves sparring modes, the run stops checking at that point.

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout scoring` → Task 3's dispatch answers every `Input::Judge` with `Ignored { NotInThisMode }`, so `points_add_per_judge_and_side` fails on `[0, 0, 0, 0, 0]`.
- [ ] **Step 3: Implement** `scoring.rs`; `engine.rs` dispatch.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): per-judge sparring points and cancel`

---

### Task 5: Referee handset, remarks, warnings and rule sets

**Files:**
- Create: `crates/champ-bout/src/penalties.rs`
- Modify: `crates/champ-bout/src/engine.rs`, `crates/champ-bout/src/scoring.rs` (route handset 5), `crates/champ-bout/src/guesses.rs`

**Interfaces:**
- Consumes: Task 4; `RuleSet`, `BoutSetup`.
- Produces:

```rust
pub const REMARKS_PER_POINT: u8 = 3;      // §4.3; in full-light and light-low too: every 3 remarks −1 point, every time [З]
pub const WARNINGS_TO_LOSE: u8 = 3;       // §8 [Ф], T38 c
pub const FL_PENALTY_UNITS_TO_LOSE: u8 = 3; // 09 §2.4: every 3 remarks is one unit, each warning is one; 9 remarks or 3 remarks + 2 warnings disqualify
pub const VOTES_ON_DISQUALIFICATION: u8 = 4; // §4.3 [Ф], SP6 d
pub fn effective(points: u8, remarks: u8, warnings: u8) -> i16;   // points − remarks/3 − warnings, may be negative; the same in every RuleSet
pub fn penalty_disqualifies(rules: RuleSet, remarks: u8, warnings: u8) -> bool;
pub fn disqualification_reason(remarks: u8, warnings: u8) -> WinBy;   // Warnings if warnings >= 3, else PenaltySum
pub enum PenaltyKind { Remark, Warning }
pub(crate) fn penalty(e: &mut Engine, side: Side, kind: PenaltyKind, delta: i8, out: &mut Vec<Output>);
```

`guesses.rs` adds `pub const REFEREE_REMARK_VALUE: u8 = 1;` and `pub const REFEREE_WARNING_VALUE: u8 = 2;` (which button of handset `PENALTY_HANDSET` gives which penalty; confirmed at hardware capture).

**Full-light and light-low (owner, confirmed):** the point for three remarks is deducted every time: 3 remarks −1, 6 remarks −2, 9 remarks −3. The камчум counted per 3 remarks only feeds disqualification and takes no further point. This is not a guess and has no constant in `guesses.rs`. At 9 remarks the 09 §2.4 consequence stands as well: disqualification.

Rules: in `Sparring`/`TeamSparring`, handset `PENALTY_HANDSET` is the referee: `Point { side, value: REFEREE_REMARK_VALUE }` adds a remark to `side`, `REFEREE_WARNING_VALUE` a warning, any other value → `Ignored { BadValue }`; `Cancel` with the same values takes one away (at 0 → `Ignored { NothingToCancel }`). Allowed in every phase except `Paused { .. }` (→ `Ignored { Paused }`), `Awaiting(_)` (→ `Ignored { NotInThisPhase }`) and `Finished` (→ `Ignored { Finished }`) (manual: "в любой момент боя кроме паузы"); counters saturate at 99. When `penalty_disqualifies(setup.rules, remarks, warnings)`: phase → `Finished`, `outcome = Some(Outcome { winner: side.other(), by: disqualification_reason(..) })`, `votes` = winner `VOTES_ON_DISQUALIFICATION` / draw 0 / loser 0, `flags.main_timer_running = false`, `Sound(Stop)`. In `TeamSparring` the same event ends the current fight instead (Task 9 overrides). Stored points are never reduced by remarks; `effective` is applied at decision time (Task 6), matching the frame layout where points and remarks are separate fields. The firmware does not stop on the full-light conditions, which is why `rules.rs` prompts the operator on a real device (Task 10).

- [ ] **Step 1: Write the failing tests** in `penalties.rs` (`fn rk(e, side)` and `fn wn(e, side)` press handset 5 with `REFEREE_REMARK_VALUE` / `REFEREE_WARNING_VALUE`; `fn fl()` = `Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_rules(RuleSet::FullLight)).unwrap()` already started):

```rust
#[test] fn effective_score_subtracts_remarks_and_warnings() {
    assert_eq!(effective(5, 2, 0), 5); assert_eq!(effective(5, 3, 0), 4); assert_eq!(effective(5, 6, 1), 2); assert_eq!(effective(0, 3, 2), -3);
}
#[test] fn every_three_remarks_deduct_a_point_each_time() {   // owner, confirmed for full-light and light-low
    assert_eq!(effective(10, 3, 0), 9); assert_eq!(effective(10, 6, 0), 8); assert_eq!(effective(10, 9, 0), 7);
}
#[test] fn six_remarks_deduct_two_points_in_full_light_and_the_bout_goes_on() {
    let mut e = fl(); pt(&mut e, 1, Side::Red, 3);
    for _ in 0..6 { rk(&mut e, Side::Red); }
    assert_eq!(e.phase(), Phase::Running); assert_eq!(e.state().red.remarks, 6);
    assert_eq!(effective(e.state().red.points[0], e.state().red.remarks, e.state().red.warnings), 1);   // 3 − 2, not 3 − 4
}
#[test] fn nine_remarks_deduct_three_points_and_disqualify_in_full_light() {
    assert_eq!(effective(10, 9, 0), 7);
    assert!(penalty_disqualifies(RuleSet::FullLight, 9, 0)); assert!(penalty_disqualifies(RuleSet::LightLow, 9, 0));
    let mut e = fl(); for _ in 0..9 { rk(&mut e, Side::Blue); }
    assert_eq!(e.phase(), Phase::Finished); assert_eq!(e.state().blue.remarks, 9);
    assert_eq!(e.outcome(), Some(Outcome { winner: Side::Red, by: WinBy::PenaltySum }));
    assert_eq!(e.state().votes, Votes { red: 4, draw: 0, blue: 0 });
}
#[test] fn full_light_sums_remarks_and_warnings() {
    assert!(penalty_disqualifies(RuleSet::FullLight, 3, 2)); assert!(penalty_disqualifies(RuleSet::FullLight, 6, 1));
    assert!(!penalty_disqualifies(RuleSet::FullLight, 2, 2)); assert!(!penalty_disqualifies(RuleSet::FullLight, 5, 1));
    let mut e = fl(); for _ in 0..3 { rk(&mut e, Side::Blue); } wn(&mut e, Side::Blue); assert_eq!(e.phase(), Phase::Running);
    wn(&mut e, Side::Blue); assert_eq!(e.outcome(), Some(Outcome { winner: Side::Red, by: WinBy::PenaltySum }));
}
#[test] fn standard_rules_do_not_sum() {
    assert!(!penalty_disqualifies(RuleSet::Standard, 9, 0)); assert!(!penalty_disqualifies(RuleSet::Standard, 3, 2)); assert!(penalty_disqualifies(RuleSet::Standard, 0, 3));
}
#[test] fn remark_counts_in_running_and_break_but_not_pause() { /* Running: rk(Red) → red.remarks 1; Break: → 2; Pause: Ignored{Paused} */ }
#[test] fn referee_cancel_takes_a_penalty_back() { /* rk, Cancel value 1 → remarks 0; again → Ignored{NothingToCancel} */ }
#[test] fn referee_other_value_rejected() { /* handset 5 value 3 → Ignored{BadValue}, no state change */ }
#[test] fn third_warning_ends_bout_with_four_votes() {
    let mut e = eng(); tk(&mut e, TkButton::Start);
    for _ in 0..3 { wn(&mut e, Side::Blue); }
    assert_eq!(e.phase(), Phase::Finished);
    assert_eq!(e.outcome(), Some(Outcome { winner: Side::Red, by: WinBy::Warnings }));
    assert_eq!(e.state().votes, Votes { red: 4, draw: 0, blue: 0 });
    assert!(matches!(wn(&mut e, Side::Blue)[0], Output::Ignored { reason: IgnoreReason::Finished, .. }));
}
#[test] fn stored_points_untouched_by_remarks() { /* red judge1 = 2, 3 remarks → red.points[0] still 2 */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout penalties` → compile errors.
- [ ] **Step 3: Implement** `penalties.rs`; route handset 5 in `scoring.rs`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): referee handset, penalties, full-light and light-low rules`

---

### Task 6: Decision by judges, extra round, first technical action

**Files:**
- Create: `crates/champ-bout/src/decision.rs`
- Modify: `crates/champ-bout/src/engine.rs`, `crates/champ-bout/src/timer.rs` (last-round branch of `end_round`, round toggle), `crates/champ-bout/src/guesses.rs`

**Interfaces:**
- Consumes: Tasks 3–5.
- Produces:

```rust
pub const VOTING_JUDGES: [JudgeId; 4];   // JudgeId::ALL[0..4]; §8 [Ф], T4: the referee does not vote in sparring
pub const MIN_VOTES_TO_WIN: u8 = 2;      // T4 ii.d, SP5, 09 §2.3
pub fn votes(state: &BoutState) -> Votes; // per voting judge: effective(red) vs effective(blue) → red / draw / blue
pub fn decide(v: Votes) -> Option<Side>;  // more votes than the other side and at least MIN_VOTES_TO_WIN; else a tie. draw is never compared
pub(crate) fn end_of_last_round(e: &mut Engine, out: &mut Vec<Output>);
pub(crate) fn after_scoring_change(e: &mut Engine, out: &mut Vec<Output>);   // recompute votes; finish if in FirstTechnical and decide() has a winner
```

`guesses.rs`: `VOTES_UPDATED_LIVE: bool = true` (frame fields 18–20 during a round [Г]); `EXTRA_ROUND_DISPLAY_NUMBER: u8 = 1` (§8 [Ф] "раунд = 1"); `FIRST_TECHNICAL_TIMER_RUNS: bool = false` (§8 [В] says only that the bout ends when votes diverge); `FIRST_TECHNICAL_ZEROES_BOARD: bool = true` (the manual names zeroing only for the extra round; without it a 1–3–0 tie carries over and one more judge would finish); `FIRST_TECHNICAL_ROUND_TOGGLE_TICKS: u64 = 50` (manual "номер раунда меняется 0/9"; speed [Г]); `PENALTIES_CARRY_INTO_EXTRA_TIME: bool = false` (T40 a.v and ФЛ24 п. 10 say not carried; the device's behaviour is unknown, 09 §10; hardware capture).

Regulation is the world-championship one, spec §5 [З]: draw → extra round → first technical action. The cup variant (straight to first action) is reached with the `FirstTechnical` button, which exists in the firmware (09 §10).

Rules: `after_scoring_change` runs after every accepted point, cancel, remark or warning: if `VOTES_UPDATED_LIVE`, `state.votes = votes(state)`; if `round_kind == FirstTechnical && phase == Running`, `decide(votes)` is `Some(winner)` → `Finished`, `Outcome { winner, by: FirstTechnical }`, `Sound(Stop)`.

`end_of_last_round` (called by `end_round` when `round == rounds`, or when `round_kind == Extra`): compute `votes`; `decide` gives a winner → `Finished` with `by` = `Votes` in `Regular`, `ExtraRound` in `Extra`. No winner in `Regular` → `Phase::Awaiting(Awaiting::ExtraRound)`, board left as it is. No winner in `Extra` → `Phase::Awaiting(Awaiting::FirstTechnical)`.

`Start` in `Awaiting(ExtraRound)`: first press zeroes the board (all points; remarks and warnings too unless `PENALTIES_CARRY_INTO_EXTRA_TIME`; votes zero), `round_kind = Extra`, `round = EXTRA_ROUND_DISPLAY_NUMBER`, `timer = EXTRA_ROUND_SECONDS`, phase `Ready`; second press is the ordinary `Start` from `Ready` (manual: "Для подготовки нажмите … (табло обнулится), для начала повторно нажмите"). `Start` in `Awaiting(FirstTechnical)`: one press (manual); zeroes the board if `FIRST_TECHNICAL_ZEROES_BOARD`, with the same penalty rule; `round_kind = FirstTechnical`, `round = 9`, `timer = ZERO`, phase `Running`, `ROUND_START_CUE`. In `FirstTechnical` while `Running`, `state.round` alternates 9 and 0 every `FIRST_TECHNICAL_ROUND_TOGGLE_TICKS`, and the timer does not count unless `FIRST_TECHNICAL_TIMER_RUNS`. `TkButton::FirstTechnical` in `Setup`, `Ready`, `Running`, `Break`, `Paused`, `Awaiting(_)` → `Awaiting(Awaiting::FirstTechnical)`, extra timer cleared; in `Finished` → `Ignored { Finished }`; not in tul-like modes (`NotInThisMode`). `TeamSparring` does not take these branches for a normal fight (Task 9).

| `09` §2.5 case | `WinBy` | Who decides |
|---|---|---|
| By judges' votes | `Votes` | engine (Task 6), `rules::derive` |
| Extra round | `ExtraRound` | engine, `derive` |
| First technical action | `FirstTechnical` | engine, `derive` |
| 3 warnings | `Warnings` | engine, `derive` |
| Sum in full-light, light-low; 9 remarks | `PenaltySum` | engine, `derive` |
| Team match | `MatchScore` | engine, `derive_team_match` |
| Other T38 grounds | `Disqualification` | chair; `Edit::DeclareWinner` (`OperatorInput::DisqualifyFighter` in team fights) |
| No-show after 1 minute | `NoShow` | chair, prompted by `RuleTimerExpired` |
| Equipment not replaced in 3 minutes | `EquipmentNotReplaced` | chair, prompted by `RuleTimerExpired` |
| Coach not replaced in 2 minutes | `CoachNotReplaced` | chair, prompted by `RuleTimerExpired` |
| Medical over 3 minutes per bout | `MedicalTimeExceeded` | chair, prompted by `RuleTimerExpired` |
| Cannot continue, opponent or own fault | `CannotContinueOpponentAtFault`, `CannotContinueOwnFault` | chair |
| Both injured | `BothInjuredOnPoints` | chair |
| Refusal to obey doctor or officials | `RefusedOfficials` | chair |
| Protest decision | `ProtestDecision` | chair; "disqualify both" and "repeat bout" have no winner, stage 3 |

The scope of a disqualification (bout, discipline, tournament, 09 §2.5) is stored outside this crate: stage 3 result record.

- [ ] **Step 1: Write the failing tests** in `decision.rs`:

```rust
#[test] fn votes_use_judges_one_to_four_only() {
    let mut s = BoutState::blank(Mode::Sparring);
    s.red.points = [3, 0, 2, 2, 9]; s.blue.points = [1, 0, 2, 5, 0];   // judge 5 would be a red vote
    assert_eq!(votes(&s), Votes { red: 1, draw: 2, blue: 1 });
}
#[test] fn remarks_change_votes() { let mut s = BoutState::blank(Mode::Sparring); s.red.points = [1,1,1,1,0]; s.red.remarks = 3; assert_eq!(votes(&s), Votes { red: 0, draw: 4, blue: 0 }); }
#[test] fn negative_true_scores_vote_correctly() { let mut s = BoutState::blank(Mode::Sparring); s.red.warnings = 1; assert_eq!(votes(&s), Votes { red: 0, draw: 0, blue: 4 }); }
#[test] fn decide_needs_a_majority_and_two_votes() {
    let v = |red, draw, blue| Votes { red, draw, blue };
    assert_eq!(decide(v(1, 3, 0)), None);            // 09 §2.3: PR p. 75
    assert_eq!(decide(v(0, 3, 1)), None); assert_eq!(decide(v(0, 4, 0)), None);
    assert_eq!(decide(v(1, 2, 1)), None); assert_eq!(decide(v(2, 0, 2)), None);
    assert_eq!(decide(v(2, 2, 0)), Some(Side::Red)); assert_eq!(decide(v(1, 0, 3)), Some(Side::Blue));
    assert_eq!(decide(v(2, 1, 2)), None); assert_eq!(decide(v(3, 0, 2)), Some(Side::Red));   // five judges in tul
}
#[test] fn win_by_votes_at_end_of_last_round() {
    let mut e = eng(); tk(&mut e, TkButton::Start); pt(&mut e, 1, Side::Red, 1); pt(&mut e, 2, Side::Red, 1);
    e.advance(Ticks(12_000)); e.advance(Ticks(18_000)); tk(&mut e, TkButton::Start); e.advance(Ticks(30_000));
    assert_eq!(e.outcome(), Some(Outcome { winner: Side::Red, by: WinBy::Votes })); assert_eq!(e.phase(), Phase::Finished);
}
#[test] fn one_three_zero_is_a_tie_not_a_win() {
    let mut e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap(); tk(&mut e, TkButton::Start); pt(&mut e, 1, Side::Red, 1);
    e.advance(Ticks(6_000));
    assert_eq!(e.state().votes, Votes { red: 1, draw: 3, blue: 0 });
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound)); assert_eq!(e.outcome(), None);
}
#[test] fn extra_round_takes_one_press_to_zero_and_another_to_start() {
    let mut e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[5])).unwrap(); // 1:00 × 1
    tk(&mut e, TkButton::Start); pt(&mut e, 1, Side::Red, 1); e.advance(Ticks(6_000));
    assert_eq!(e.state().red.points[0], 1);                        // board stays until the press
    tk(&mut e, TkButton::Start);
    assert_eq!(e.phase(), Phase::Ready); assert_eq!(e.state().round_kind, RoundKind::Extra);
    assert_eq!(e.state().round, 1); assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 0 }); assert_eq!(e.state().red.points, [0; 5]);
    tk(&mut e, TkButton::Start); assert_eq!(e.phase(), Phase::Running);
}
#[test] fn penalties_do_not_carry_into_extra_round_by_default() {
    /* remark on Red and warning on Blue in round 1, tie → press Start → red.remarks == (if PENALTIES_CARRY_INTO_EXTRA_TIME {1} else {0}), blue.warnings likewise */
}
#[test] fn win_in_extra_round_is_reported_as_such() { /* extra round, judges 1 and 2 Red → advance to 0 → Outcome{Red, ExtraRound} */ }
#[test] fn tie_after_extra_round_offers_first_technical() { /* continue with no points: Start, Start, advance 6000 → Awaiting(FirstTechnical) */ }
#[test] fn first_technical_starts_on_one_press_and_shows_nine_and_zero() {
    /* from Awaiting(FirstTechnical): Start → Running, FirstTechnical, round 9, timer 0:00; advance 50 ticks → round 0; 50 more → 9; timer still 0:00 */
}
#[test] fn first_technical_needs_two_judges() {
    /* in FirstTechnical Running: pt judge 3 Blue 1 → still Running; pt judge 1 Blue 1 → Finished, Outcome{Blue, FirstTechnical}, Sound(Stop), votes {0,2,2} */
}
#[test] fn first_technical_ignores_a_carried_tie() { /* 1–3–0 after the extra round, Start: red.points all 0 when FIRST_TECHNICAL_ZEROES_BOARD; one judge Red → still Running */ }
#[test] fn force_first_technical_button() { /* Running at 1:30 → TkButton::FirstTechnical → Awaiting(FirstTechnical); Start → Running, FirstTechnical, timer 0:00 */ }
#[test] fn referee_press_does_not_end_first_technical() { /* handset 5 remark in FirstTechnical → still Running, red.points[4] 0, red.remarks 1 */ }
```

Property in `tests/props.rs`: `bout_always_terminates(seq in vec(any_bout_input(), 0..60))` — sparring 1:00 × 1: apply the sequence (each followed by `advance(now+50)`), then loop: `advance(now+7_000)`, press `Start` if `Setup`, `Ready`, `Break`, `Paused` or `Awaiting`; if `phase == Running && round_kind == FirstTechnical` press judges 1 and 2 red point; stop when `Finished`; assert `Finished` reached within 30 iterations and `outcome().is_some()`.

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout decision` → compile errors; `win_by_votes_at_end_of_last_round` fails on `outcome() == None`.
- [ ] **Step 3: Implement** `decision.rs`; wire `after_scoring_change` into `scoring.rs` and `penalties.rs`; replace the Task 3 placeholder branch in `timer::end_round`; add the toggle to `timer::tick`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): judge decision, extra round, first technical action`

---

### Task 7: Tul and team tul

**Files:**
- Create: `crates/champ-bout/src/tul.rs`
- Modify: `crates/champ-bout/src/engine.rs` (field `tul: Option<TulRun>`; dispatch `Tul`/`TulCancel`, `Start`/`Stop`/`F4` in tul-like modes), `crates/champ-bout/src/guesses.rs`

**Interfaces:**
- Consumes: Tasks 3, 6 (`decide`, `Awaiting`).
- Produces:

```rust
pub const TUL_START_TENTHS: u8 = 100;          // 10.0: SP3 f, manual «все очки … в положение 10.0»
pub const TUL_ERROR_STEP_TENTHS: u8 = 2;       // 0.2, SP3 f
pub const LEVEL_TWO_STEP_TENTHS: u8 = 5;       // 0.5, SP4 b, SP9 c
pub const LEVEL_ONE_CAP_TENTHS: u8 = 60;       // team tul and traditional: up to 6, SP4 b
pub const LEVEL_TWO_CAP_TENTHS: u8 = 40;       // team tul and traditional: up to 4, SP4 b
pub enum TulEffect { Deduct(u8), Gross }       // Deduct: tenths per press; Gross: the score is 0
pub struct JudgeTulScore { pub presses: [[u8; 3]; 2], pub restored_deduction: u8 }   // [scoring level][button], like the firmware's BC counters; two levels stored apart, 09 §5.3
impl JudgeTulScore {
    pub fn level_one_deduction(&self, mode: Mode) -> u8;   // min(cap, Σ presses × effect); cap 100 in Tul, LEVEL_ONE_CAP_TENTHS otherwise
    pub fn level_two_deduction(&self, mode: Mode) -> u8;   // min(LEVEL_TWO_CAP_TENTHS, …); 0 in Tul
    pub fn is_gross(&self) -> bool;
    pub fn value(&self, mode: Mode) -> u8;                 // 0 if gross, else TUL_START_TENTHS − both deductions − restored_deduction, floor 0
}
pub struct TulPerformance { pub number: u8, pub scores: [[JudgeTulScore; JUDGE_COUNT]; 2] /* [Red, Blue] */, pub time_zeroed: [bool; 2], pub stopwatch: [u16; 2] }
impl TulPerformance { pub fn value(&self, mode: Mode, side: Side, judge: JudgeId) -> u8; /* 0 if time_zeroed */ }
pub struct TulRun { pub level: TulLevel, pub current: TulPerformance, pub memory: Vec<TulPerformance>, pub counted_from: usize, pub tuls_to_count: u8, pub traditional: Option<TraditionalStage> }
    // memory: every finished performance of the bout in order; counted_from: first one in the current sum; tuls_to_count: tuls_per_meeting, then 1 after a tie
impl TulRun { pub fn sums(&self, mode: Mode, side: Side) -> [u16; JUDGE_COUNT]; /* per judge over memory[counted_from..] and current */ }
pub fn tul_votes(red: &[u16; JUDGE_COUNT], blue: &[u16; JUDGE_COUNT]) -> Votes;   // per judge over all five
pub fn decide_tul(red: &[u16; JUDGE_COUNT], blue: &[u16; JUDGE_COUNT]) -> Option<Side>;   // decide(tul_votes(..)); also used with judge scores read from a real device
impl Engine { pub fn tul(&self) -> Option<&TulRun>; }
```

`TraditionalStage` is declared in Task 8; in this task `traditional` is always `None` and `TraditionalSparring` is covered only for start value and levels.

`guesses.rs`:
- `TUL_BUTTON_EFFECTS: [[TulEffect; 3]; 2] = [[Deduct(2), Deduct(4), Gross], [Deduct(5), Deduct(10), Deduct(40)]]`, by scoring level and handset button. The old press model read the buttons as 0.5, 1.0, 0 (`03`, handset labels); that matches level two (0.5 step, double step, whole level to zero). The firmware does not show increments (§6 codes `C0–C5`, `C6` is the cancel prefix). Level one follows the rules: 0.2, double step, gross. Resolved by the `BC` block at capture.
- `INDIVIDUAL_TUL_LEVELS_CHANGE_SCORING: bool = false`: the manual gives individual tul three indicator levels, the rules one scoring level; `F4` cycles the indicator but individual tul always scores on level one.
- `TUL_FIRMWARE_START_TENTHS: [u8; 3] = [100, 150, 170]`: firmware constants (§7, `64h`, `96h`, `AAh`); read by nothing in this stage, stage 2b checks them against the capture. The engine uses 10.0 in all three (manual, SP3, SP4 b).
- `TUL_ADVANCE_BUTTON: TkButton = TkButton::Start` and `TUL_CLEAR_BUTTON: TkButton = TkButton::Stop`: the manual's lost icons in «по окончании туля нажмите …».
- `TUL_REPEAT_CUE: SoundCue = SoundCue::TulA` (§4.5 `DA` [Г]).
- `TUL_TIEBREAK_COUNTS_ALONE: bool = true`: after a tie, votes come from the new tul only, not added to the earlier sums (T27 "ничья", T28 e–g do not say).

Rules (manual «ТУЛЬ», «КОМАНДНЫЙ ТУЛЬ»; 09 §3, §5.3):
- `Engine::new` creates `TulRun` for tul-like modes and seeds `state.*.points` with `TUL_START_TENTHS`; `state.timer = ZERO`; `state.round = current.number`. The same seed applies after `F2` and after a new bout.
- All five handsets score (`Sparring` routing of handset 5 does not apply). `Point`/`Cancel` → `Ignored { NotInThisMode }`.
- `Start` in `Setup`/`Ready` → `Running`, level `One`. `F4` in `Setup`/`Ready`/`Running` moves `level` along `mode.tul_levels()`, cyclically. `Tul { performer, button }`: the scoring level is `One` in `Tul` unless `INDIVIDUAL_TUL_LEVELS_CHANGE_SCORING`, otherwise `level` (`TulLevel::Three` is not reachable in the two-level modes). Accepted in `Setup`/`Ready`/`Running`; `Paused` → `Ignored { Paused }`; `Awaiting(_)` → `NotInThisPhase`; `Finished` → `Finished`. A press that cannot change anything (that level's deduction already at its cap, or already gross) → `Ignored { AtCap }`. `TulCancel` takes back one press of the same button on the current scoring level; none → `Ignored { NothingToCancel }`. After every change `state.*.points` hold `value` per judge.
- In `TeamTul` the judges score one team, then the other, on the same board (manual); the device has no turn state, so the engine accepts both sides at any time.
- `TUL_ADVANCE_BUTTON` in `Running`: if `memory.len() - counted_from + 1 < tuls_to_count` → the current performance goes to `memory`, next tul: `number + 1`, board 10.0, level `One`, phase stays `Running` (memory keeps the first). Otherwise the current performance stays `current`: `sums` per side on the board (`points` as `u8`; at most 200), `state.votes = tul_votes`; `decide` gives a winner → `Finished`, `Outcome { winner, by: WinBy::Votes }`, `Sound(Stop)`; a tie → `Awaiting(Awaiting::AnotherTul)`, `Sound(TUL_REPEAT_CUE)`.
- `Start` in `Awaiting(AnotherTul)` → the current performance goes to `memory`; new performance `number + 1`, board 10.0, `votes` zero; if `TUL_TIEBREAK_COUNTS_ALONE`, `tuls_to_count = 1` and `counted_from = memory.len()`, otherwise `tuls_to_count += 1`; phase `Running`. Which tul is performed is drawn outside the engine (09 §3.2) and journalled as `OperatorAction::TulChosen` (Task 15).
- `TUL_CLEAR_BUTTON` in `Running`/`Ready` → current performance back to 10.0, number unchanged, memory untouched (§6 "в режимах туль — очистка"); in `Finished` → new bout with the same setup (manual "для обнуления очков"); elsewhere `Ignored { NotInThisPhase }`.
- `state.round` is the performance number; firmware's `37h–39h` in that field is a stage 2b matter (§4.3).
- `restore(state)` in a tul-like mode: `current.scores` rebuilt from `state` as `restored_deduction`, presses zero; memory is kept only if the same engine stays alive (open question 11, closed by `rules::derive_tul`, stage 2b Task 6).

- [ ] **Step 1: Write the failing tests** in `tul.rs` (`fn started(mode, tuls)` builds, presses `Start`; `fn td(e, j, perf, b)` sends `JudgeButton::Tul`; `fn tc(e, j, perf, b)` sends `TulCancel`):

```rust
#[test] fn every_mode_starts_at_ten() {
    for m in [Mode::Tul, Mode::TeamTul, Mode::TraditionalSparring] {
        let e = Engine::new(BoutSetup::sparring(ROUND_PRESETS[0]).with_mode(m)).unwrap();
        assert_eq!(e.state().red.points, [100; 5]); assert_eq!(e.state().blue.points, [100; 5]); assert_eq!(e.state().timer, ClockTime::ZERO);
    }
}
#[test] fn error_takes_point_two_and_gross_gives_zero() {
    let mut e = started(Mode::Tul, 1);
    td(&mut e, 1, Side::Red, TulButton::B1); td(&mut e, 1, Side::Red, TulButton::B1); assert_eq!(e.state().red.points[0], 96);
    tc(&mut e, 1, Side::Red, TulButton::B1); assert_eq!(e.state().red.points[0], 98);
    td(&mut e, 1, Side::Red, TulButton::B3); assert_eq!(e.state().red.points[0], 0);
    tc(&mut e, 1, Side::Red, TulButton::B3); assert_eq!(e.state().red.points[0], 98);
    assert!(matches!(tc(&mut e, 2, Side::Red, TulButton::B1)[0], Output::Ignored { reason: IgnoreReason::NothingToCancel, .. }));
}
#[test] fn fifth_judge_scores_in_tul() { let mut e = started(Mode::Tul, 1); td(&mut e, 5, Side::Blue, TulButton::B1); assert_eq!(e.state().blue.points[4], 98); }
#[test] fn individual_floors_at_zero_with_at_cap() { /* 50 × B1 → 0; 51st → Ignored{AtCap}; value never wraps */ }
#[test] fn f4_cycles_level_indicators() {
    /* Tul: 717 → F4 727 → F4 737 → F4 717; TeamTul: 818, 828, 818; TraditionalSparring: 919, 929, 919, read through e.tul().unwrap().level and Mode::level_indicator */
}
#[test] fn individual_higher_levels_do_not_change_scoring() { let mut e = started(Mode::Tul, 1); tk(&mut e, TkButton::F4); td(&mut e, 1, Side::Red, TulButton::B1); assert_eq!(e.state().red.points[0], 98); }
#[test] fn team_levels_are_capped_and_stored_apart() {
    let mut e = started(Mode::TeamTul, 1);
    for _ in 0..30 { td(&mut e, 1, Side::Red, TulButton::B1); } assert_eq!(e.state().red.points[0], 40);
    assert!(matches!(td(&mut e, 1, Side::Red, TulButton::B1)[0], Output::Ignored { reason: IgnoreReason::AtCap, .. }));
    tk(&mut e, TkButton::F4);
    td(&mut e, 1, Side::Red, TulButton::B1); assert_eq!(e.state().red.points[0], 35);   // 0.5 step
    for _ in 0..7 { td(&mut e, 1, Side::Red, TulButton::B1); } assert_eq!(e.state().red.points[0], 0);
    assert!(matches!(td(&mut e, 1, Side::Red, TulButton::B1)[0], Output::Ignored { reason: IgnoreReason::AtCap, .. }));
    let s = &e.tul().unwrap().current.scores[0][0];
    assert_eq!(s.level_one_deduction(Mode::TeamTul), 60); assert_eq!(s.level_two_deduction(Mode::TeamTul), 40);
}
#[test] fn second_tul_resets_board_and_keeps_memory() {
    let mut e = started(Mode::Tul, 2); td(&mut e, 1, Side::Red, TulButton::B1);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().red.points, [100; 5]); assert_eq!(e.state().round, 2); assert_eq!(e.phase(), Phase::Running);
    let run = e.tul().unwrap(); assert_eq!(run.memory.len(), 1); assert_eq!(run.memory[0].value(Mode::Tul, Side::Red, JudgeId::new(1).unwrap()), 98);
}
#[test] fn total_is_shown_after_the_second_tul() {
    let mut e = started(Mode::Tul, 2);
    td(&mut e, 1, Side::Red, TulButton::B1); tk(&mut e, TkButton::Start);
    for j in 1..=2 { td(&mut e, j, Side::Blue, TulButton::B2); }
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().red.points[0], 198); assert_eq!(e.state().blue.points[0], 196); assert_eq!(e.state().blue.points[4], 200);
}
#[test] fn winner_by_votes_even_when_the_grand_total_is_lower() {
    let mut e = started(Mode::Tul, 1);
    for j in 1..=3 { td(&mut e, j, Side::Blue, TulButton::B1); }                    // Blue 9.8 at judges 1–3
    for j in 4..=5 { for _ in 0..25 { td(&mut e, j, Side::Red, TulButton::B1); } }  // Red 5.0 at judges 4–5
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().votes, Votes { red: 3, draw: 0, blue: 2 });
    assert_eq!(e.outcome(), Some(Outcome { winner: Side::Red, by: WinBy::Votes }));
    let t = |s: &SideState| s.points.iter().map(|p| *p as u16).sum::<u16>(); assert!(t(&e.state().red) < t(&e.state().blue));
}
#[test] fn votes_are_on_each_judges_sum() {   // the same mechanism as PR p. 70: the vote can change once the second tul is added
    assert_eq!(tul_votes(&[98, 98, 96, 100, 100], &[96, 96, 96, 100, 100]), Votes { red: 2, draw: 3, blue: 0 });
    assert_eq!(tul_votes(&[198, 198, 196, 196, 196], &[196, 196, 198, 198, 196]), Votes { red: 2, draw: 1, blue: 2 });
    assert_eq!(decide_tul(&[198, 198, 196, 196, 196], &[196, 196, 198, 198, 196]), None);
}
#[test] fn tie_means_another_tul() {
    let mut e = started(Mode::Tul, 1); td(&mut e, 1, Side::Red, TulButton::B1);    // 0–4–1: one vote is not enough
    let out = tk(&mut e, TkButton::Start);
    assert!(out.contains(&Output::Sound(TUL_REPEAT_CUE)));
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::AnotherTul)); assert_eq!(e.outcome(), None);
    tk(&mut e, TkButton::Start);
    assert_eq!(e.state().round, 2); assert_eq!(e.state().red.points, [100; 5]); assert_eq!(e.phase(), Phase::Running); assert_eq!(e.tul().unwrap().memory.len(), 1);
}
#[test] fn tiebreak_votes_on_the_new_tul_only() {
    /* tuls 2, tie after both; AnotherTul; judges 1 and 2 Blue B1 on the new tul; Start → Outcome{Red, Votes}, votes {2,3,0}, board shows 98 and 100, not sums (under TUL_TIEBREAK_COUNTS_ALONE) */
}
#[test] fn stop_clears_current_tul_and_keeps_memory() { /* deductions in tul 2 of 2, Stop → board 10.0, number 2, memory 1 */ }
#[test] fn stop_after_finish_is_a_new_bout() { /* Finished, Stop → Setup, [100;5], memory empty */ }
#[test] fn restore_keeps_the_board_as_deductions() { /* restore state red.points[0]=98 → value 98; TulCancel → NothingToCancel; B1 → 96 */ }
```

Property in `tests/props.rs`: `tul_values_stay_in_range(seq in vec(any_bout_input(), 0..200))` in each tul-like mode with one tul per meeting — every point cell stays in `0..=TUL_START_TENTHS`; and with `OperatorInput` left out of the sequence, `Outcome.by` is never anything but `WinBy::Votes`.

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout tul` → compile errors.
- [ ] **Step 3: Implement** `tul.rs`; `engine.rs` dispatch; `F4` in tul-like modes no longer answers `NotInThisMode`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): tul scale, levels, two tuls and votes on sums`

---

### Task 8: Traditional sparring

**Files:**
- Create: `crates/champ-bout/src/traditional.rs`
- Modify: `crates/champ-bout/src/engine.rs`, `crates/champ-bout/src/timer.rs` (count-up), `crates/champ-bout/src/guesses.rs`

**Interfaces:**
- Consumes: Task 7 (`TulRun`, `TulPerformance`, `decide_tul`).
- Produces:

```rust
pub const TRADITIONAL_MIN_SECONDS: u16 = 60; pub const TRADITIONAL_MAX_SECONDS: u16 = 75;   // T50 d–f, manual
pub enum TraditionalStage { RedReady, RedRunning, BlueReady, BlueRunning, Done }
pub fn time_is_valid(seconds: u16) -> bool;   // TRADITIONAL_MIN_SECONDS..=TRADITIONAL_MAX_SECONDS
pub(crate) fn on_second(e: &mut Engine, out: &mut Vec<Output>);   // counts up; stops itself at the limit
```

`guesses.rs`: `TRADITIONAL_AUTOSTOP_ZEROES: bool = true` (the manual says both "over 75 s zeroes" and "the system stops itself at 75 s"; a timekeeper who has not stopped by then means the team ran over, so reaching the limit zeroes; capture); `TRADITIONAL_AUTOSTOP_CUE: Option<SoundCue> = Some(SoundCue::Stop)` (§4.5 `DA`–`DD` [Г]).

Rules (manual «ТРАДИЦИОННЫЙ СПАРИНГ», 09 §5.5). Red always goes first. Each team has its own stopwatch: `current.stopwatch[side]`.
- `Start` in `RedReady`/`BlueReady` → that team's run: `Running`, `state.timer = ZERO` counting up, level `One`, indicator 919. Scores and `F4` as in Task 7 (919/929). Judges' presses are accepted for both sides at any time as in Task 7; the procedure, not the device, says they judge only the team on the mat.
- `Start` in `RedRunning`/`BlueRunning` stops that stopwatch, seconds as shown (59.99 s is 59): outside `time_is_valid` → `time_zeroed[side] = true`, all that team's cells show 0 and stay 0 for the rest of this performance. Next stage; phase `Ready`, timer frozen on the result until the next `Start`.
- Timer reaching `TRADITIONAL_MAX_SECONDS` stops by itself: as a press (no press needed), with `time_zeroed` per `TRADITIONAL_AUTOSTOP_ZEROES`, `TRADITIONAL_AUTOSTOP_CUE`. A press in that same second is not possible.
- After Blue's stop → `Done`: `state.votes = tul_votes` on current values over all five judges; `decide` a winner → `Finished`, `Outcome { winner, by: WinBy::Votes }`, `Sound(Stop)`; a tie → `Awaiting(AnotherTul)`, `Sound(TUL_REPEAT_CUE)`; `Start` there → a new performance, `RedReady`, board 10.0, phase `Ready` (T51: they perform again). `tuls_per_meeting` is ignored.
- `Stop` clears scores, stopwatches and stage back to `RedReady`, memory kept; in `Finished` → new bout (manual "для сброса очков").
- `Pause` freezes the stopwatch; rule timers as in Task 3. `Doctor`/`Equipment` stay `NotInThisMode` (§8).

- [ ] **Step 1: Write the failing tests** in `traditional.rs` (`fn tr()` = engine in `TraditionalSparring`; `fn run_for(e, side_ticks)` advances relative to `now`):

```rust
#[test] fn red_goes_first_with_its_own_stopwatch() {
    let mut e = tr(); assert_eq!(e.tul().unwrap().traditional, Some(TraditionalStage::RedReady));
    tk(&mut e, TkButton::Start); e.advance(Ticks(6_100)); assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 1 });
    tk(&mut e, TkButton::Start);
    assert_eq!(e.tul().unwrap().traditional, Some(TraditionalStage::BlueReady)); assert_eq!(e.tul().unwrap().current.stopwatch, [61, 0]);
    e.advance(Ticks(7_000)); assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 1 });   // frozen
    tk(&mut e, TkButton::Start); assert_eq!(e.state().timer, ClockTime::ZERO);
    e.advance(Ticks(7_100)); assert_eq!(e.state().timer, ClockTime { minutes: 0, seconds: 1 });
}
#[test] fn under_sixty_seconds_zeroes_that_team_only() {
    /* red runs 59 s, Start → red.points [0;5], blue.points [100;5], time_zeroed [true,false]; further red deduction leaves 0 */
}
#[test] fn exactly_sixty_and_seventy_four_are_valid() { /* 60 s and 74 s, Start → points untouched */ }
#[test] fn system_stops_itself_at_seventy_five() {
    let mut e = tr(); tk(&mut e, TkButton::Start); e.advance(Ticks(7_500));
    assert_eq!(e.phase(), Phase::Ready); assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 15 });
    assert_eq!(e.tul().unwrap().traditional, Some(TraditionalStage::BlueReady));
    assert_eq!(e.state().red.points, if TRADITIONAL_AUTOSTOP_ZEROES { [0; 5] } else { [100; 5] });
    e.advance(Ticks(8_000)); assert_eq!(e.state().timer, ClockTime { minutes: 1, seconds: 15 });
}
#[test] fn blue_also_stops_itself_and_is_zeroed_alone() { /* red valid; blue 75 s → blue [0;5] under the guess, red untouched, then votes decide */ }
#[test] fn two_levels_with_919_and_929() { /* during a run: F4 → 929, B1 → −0.5; F4 → 919; the next team's Start → level One */ }
#[test] fn winner_by_votes_over_five_judges() { /* red valid and clean, blue valid with B1 at judges 1,2 → Outcome{Red, Votes}, votes {2,3,0} */ }
#[test] fn both_zeroed_is_a_tie_and_they_perform_again() { /* both under 60 s → Awaiting(AnotherTul); Start → Ready, RedReady, board 10.0, round 2, memory 1 */ }
#[test] fn stop_clears_scores_and_stopwatches() { /* after red done, Stop → RedReady, [100;5], stopwatch [0,0] */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout traditional` → compile errors.
- [ ] **Step 3: Implement** `traditional.rs`; hook `on_second` into `timer::tick` when `mode == TraditionalSparring`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): traditional sparring with per-team stopwatches`

---

### Task 9: Team sparring match

**Files:**
- Create: `crates/champ-bout/src/team.rs`
- Modify: `crates/champ-bout/src/engine.rs`, `crates/champ-bout/src/timer.rs`, `crates/champ-bout/src/penalties.rs`, `crates/champ-bout/src/decision.rs` (TeamSparring branches), `crates/champ-bout/src/guesses.rs`

**Interfaces:**
- Consumes: Tasks 3–6; `TeamSetup`.
- Produces:

```rust
pub const TEAM_FIGHTS: u8 = 5;
pub const TEAM_EXTRA_BOUT_ROUND: u8 = 6;
pub struct FightResult { pub fight: u8, pub winner: Option<Side>, pub by: Option<WinBy>, pub votes: Votes, pub red: SideState, pub blue: SideState }
pub fn fights_to_hold(team: &TeamSetup) -> u8;
pub(crate) fn end_of_fight(e: &mut Engine, out: &mut Vec<Output>);
impl Engine { pub fn fights(&self) -> &[FightResult]; }
```

`guesses.rs`: `TEAM_FIGHTS_REDUCED_BY_MISSING: bool = true` (09 §5.2 [вывод]: fights of absent members are not held; how a team of 3–4 fights is a question to the owner; `fights_to_hold` = `TEAM_FIGHTS − max(red_missing, blue_missing)`); `TEAM_EXTRA_BOUT_VOTES_ADDED: bool = true` (the extra bout's votes go into the tally; it decides either way).

Rules (09 §5.2; firmware §8 has no extra round in team mode):
- **Match score is the sum of judges' votes across fights, not fights won and not points.** `Engine::new` starts `team` with the missing-member penalty: each member missing on one side gives the other side `missing_member_penalty`. The setting defaults to 5; rules say 4.
- Each round is one fight. `end_of_fight`, replacing `end_round` for this mode: `votes` → `FightResult` (`winner = decide(votes)`); `team.red += votes.red`, `team.blue += votes.blue`, `team.draws += votes.draw`; push to `fights`; red and blue `SideState` reset to zero; `votes` zero. A tied fight has no extra round. If more fights remain → `Break` with `round += 1`.
- A third warning, or `Operator(DisqualifyFighter { side })` (also for an injured fighter who cannot continue, SP6 d), ends the current fight with `votes` = opponent `VOTES_ON_DISQUALIFICATION`, 0, 0, `by = Warnings` or `Disqualification`. The match goes on. Outside `TeamSparring`, `DisqualifyFighter` → `Finished`, `Outcome { other, Disqualification }`, 4 votes.
- After the last fight: `team.red != team.blue` → `Finished`, `WinBy::MatchScore`. Equal → `Awaiting(Awaiting::ExtraRound)`, `round = TEAM_EXTRA_BOUT_ROUND`. `Start` zeroes and readies with `timer = TEAM_EXTRA_BOUT_SECONDS`, `round_kind = Regular`; `Start` runs (coaches choose the fighters; journalled as `OperatorAction::ExtraBoutFighters`, Task 15). At the end `decide` a winner → `Finished`, `WinBy::MatchScore`; a tie → `Awaiting(Awaiting::FirstTechnical)` as in Task 6, straight to first action, same fighters; its result → `WinBy::MatchScore`. The extra-bout votes are added per `TEAM_EXTRA_BOUT_VOTES_ADDED`. A warning loss in the extra bout also gives `MatchScore`.
- **The `+15` penalty is cancelled (К26 п. 3, since 01.03.2026) and is never implemented,** although the device still has it on Ф1/Ф4 (manual, «КОМАНДНЫЙ СПАРИНГ»). `F1` or `F4` outside `Setup` in `TeamSparring` → `Ignored { CancelledByRules }`. `F1` in `Setup` cycles `TEAM_ROUND_PRESETS`; `F4` in `Setup` → `Ignored { NotInThisMode }`.
- `TkButton::FirstTechnical` in a normal fight → `Ignored { NotInThisMode }`; in the extra bout it works as in Task 6.

- [ ] **Step 1: Write the failing tests** in `team.rs` (`fn team_eng()` = `TEAM_ROUND_PRESETS[0]` 1:00 × 5, mode TeamSparring; `fn play(e, red_judges: &[u8], blue_judges: &[u8])` presses `Start`, gives one point per listed judge, runs the fight to its end):

```rust
#[test] fn fight_votes_go_to_tally_and_sides_reset() {
    let mut e = team_eng(); play(&mut e, &[1], &[]);
    assert_eq!(e.state().team, Some(TeamTally { red: 1, blue: 0, draws: 3 }));
    assert_eq!(e.state().red.points, [0; 5]); assert_eq!(e.state().round, 2); assert_eq!(e.phase(), Phase::Break);
    assert_eq!(e.fights()[0].votes, Votes { red: 1, draw: 3, blue: 0 }); assert_eq!(e.fights()[0].winner, None);
}
#[test] fn match_score_is_the_sum_of_votes_worked_example() {   // PR p. 74–75: 1–1–2, 3–1–0, 1–2–1, 1–0–3, 1–3–0 → 7 : 6
    let mut e = team_eng();
    play(&mut e, &[1], &[3, 4]); play(&mut e, &[1, 2, 3], &[]); play(&mut e, &[1], &[4]); play(&mut e, &[1], &[2, 3, 4]); play(&mut e, &[1], &[]);
    assert_eq!(e.state().team, Some(TeamTally { red: 7, blue: 6, draws: 7 }));
    assert_eq!(e.outcome(), Some(Outcome { winner: Side::Red, by: WinBy::MatchScore }));
}
#[test] fn tied_fight_has_no_extra_round() { /* fight 1 with no points → draws 4, round 2, round_kind Regular, phase Break */ }
#[test] fn third_warning_gives_four_votes_and_the_match_goes_on() { /* 3 warnings Blue in fight 1 → tally red 4, blue 0; Break, not Finished; FightResult.by Warnings */ }
#[test] fn disqualification_gives_the_opponent_four_votes() {
    let mut e = team_eng(); tk(&mut e, TkButton::Start); pt(&mut e, 1, Side::Blue, 3);
    e.apply(Input::Operator(OperatorInput::DisqualifyFighter { side: Side::Blue }));
    assert_eq!(e.state().team, Some(TeamTally { red: 4, blue: 0, draws: 0 })); assert_eq!(e.fights()[0].by, Some(WinBy::Disqualification));
}
#[test] fn fifteen_point_keys_do_nothing() {
    let mut e = team_eng(); play(&mut e, &[1, 2], &[]);
    let before = e.state().team;
    assert!(matches!(tk(&mut e, TkButton::F1)[0], Output::Ignored { reason: IgnoreReason::CancelledByRules, .. }));
    assert!(matches!(tk(&mut e, TkButton::F4)[0], Output::Ignored { reason: IgnoreReason::CancelledByRules, .. }));
    assert_eq!(e.state().team, before);
}
#[test] fn missing_member_penalty_is_a_setting_default_five() {
    let mut s = BoutSetup::sparring(TEAM_ROUND_PRESETS[0]).with_mode(Mode::TeamSparring); s.team.red_missing = 1;
    let e = Engine::new(s.clone()).unwrap(); assert_eq!(e.state().team, Some(TeamTally { red: 0, blue: 5, draws: 0 }));
    s.team.missing_member_penalty = 4; s.team.red_missing = 2;
    assert_eq!(Engine::new(s).unwrap().state().team, Some(TeamTally { red: 0, blue: 8, draws: 0 }));
}
#[test] fn fewer_fights_with_missing_members() { /* red_missing 1 → four fights, then the decision under TEAM_FIGHTS_REDUCED_BY_MISSING */ }
#[test] fn tied_match_gets_extra_bout_of_two_minutes() {
    let mut e = team_eng(); for _ in 0..5 { play(&mut e, &[], &[]); }
    assert_eq!(e.phase(), Phase::Awaiting(Awaiting::ExtraRound)); assert_eq!(e.state().round, TEAM_EXTRA_BOUT_ROUND);
    tk(&mut e, TkButton::Start); assert_eq!(e.state().timer, ClockTime { minutes: 2, seconds: 0 }); assert_eq!(e.phase(), Phase::Ready);
    tk(&mut e, TkButton::Start); assert_eq!(e.phase(), Phase::Running);
}
#[test] fn tied_extra_bout_goes_to_first_action() {
    /* extra bout with votes 1–3–0 → Awaiting(FirstTechnical); Start; judges 1 and 2 Blue → Finished, Outcome{Blue, MatchScore} */
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout team` → `fight_votes_go_to_tally_and_sides_reset` fails (`team` not incremented).
- [ ] **Step 3: Implement** `team.rs` and the branch points.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed; rerun `bout_always_terminates` with `Mode::TeamSparring` added to its strategy.
- [ ] **Step 5: Commit** — `feat(bout): team match as sum of votes, +4, missing members, extra bout`

---

### Task 10: Rules layer over snapshots

**Files:**
- Create: `crates/champ-bout/src/rules.rs`
- Modify: `crates/champ-bout/src/guesses.rs`, `crates/champ-bout/src/lib.rs`

**Interfaces:**
- Consumes: `BoutState`, `BoutSetup`, `RuleSet`, `Votes`, `TeamTally`, `Outcome`, `WinBy`; `decision::{votes, decide, VOTING_JUDGES}`, `penalties::{effective, penalty_disqualifies, disqualification_reason, VOTES_ON_DISQUALIFICATION}`.
- Produces:

```rust
pub enum DevicePointStorage { Raw, PenaltiesApplied }   // are penalties already subtracted from the device's point cells?
pub enum Verdict { Undecided, Winner(Outcome), ExtraRoundDue, FirstTechnicalDue }
pub enum Prompt {
    DisqualifyNow { side: Side, remarks: u8, warnings: u8 },    // rules say so, the device does not stop by itself
    ResultDiffersFromDevice { device: Votes, computed: Votes },
    TrueScoreBelowZero { side: Side, judge: JudgeId, true_points: i16 },
    TeamTallyDiffersFromDevice { device: TeamTally, computed: TeamTally },
}
pub struct DerivedResult { pub true_points: [[i16; 4]; 2] /* [Red, Blue] by judges 1–4 */, pub remarks: [u8; 2], pub warnings: [u8; 2],
                           pub votes: Votes, pub device_votes: Votes, pub verdict: Verdict, pub prompts: Vec<Prompt> }
pub fn derive(setup: &BoutSetup, storage: DevicePointStorage, states: &[BoutState]) -> DerivedResult;   // sparring modes; an empty slice or a tul-like mode gives zeros, Undecided, no prompts
pub struct TeamMatchResult { pub tally: TeamTally, pub fight_votes: Vec<Votes>, pub winner: Option<Side>, pub extra_bout_due: bool, pub prompts: Vec<Prompt> }
pub fn derive_team_match(setup: &BoutSetup, storage: DevicePointStorage, states: &[BoutState]) -> TeamMatchResult;
```

`guesses.rs`: `DEVICE_POINT_STORAGE: DevicePointStorage = DevicePointStorage::Raw` (§8 says the firmware subtracts in the comparison and `07` §4.3 lists points and remarks apart; the spec's "система в минус не уходит" may mean the cells or only the comparison; capture).

Rules. `derive` looks at the current scoring period only: the states from the last change of `round_kind` to the end.
- Penalties in the period: last minus first state of the period, when the first state's values are above zero and not `PENALTIES_CARRY_INTO_EXTRA_TIME`; a device that zeroes them gives 0 at the start and needs nothing subtracted. The first period starts from 0.
- `Raw`: pressed points = last state's cells. `PenaltiesApplied`: pressed points = first state's cells + the sum of deltas over consecutive states, skipping a pair in which that side's `remarks / 3 + warnings` went up (that delta belongs to the penalty, and may be clipped).
- `true_points[side][j] = pressed − remarks / 3 − warnings`, never clipped, same as `effective`. `votes` compares them per judge over `VOTING_JUDGES`.
- `penalty_disqualifies(setup.rules, ..)` for a side → `DisqualifyNow` when the device has not stopped, `Verdict::Winner(Outcome { other, disqualification_reason(..) })`, `votes` = 4 for the opponent. In full-light and light-low this covers 3 remarks + 2 warnings and 9 remarks. The deduction shown stays: 9 remarks is −3 **and** disqualification.
- Otherwise: concluded when `round_kind == FirstTechnical` and `decide` has a winner, or when the timer is zero, not running, not in a break and `round == setup.rounds` or `round_kind == Extra`. Then `decide(votes)`: a winner → `Winner` with `Votes`, `ExtraRound` or `FirstTechnical`; none → `ExtraRoundDue` in `Regular`, `FirstTechnicalDue` in `Extra`. Not concluded → `Undecided`.
- `device_votes` is the last state's `votes`; different from `votes` → `ResultDiffersFromDevice`. Each `true_points` below zero → `TrueScoreBelowZero`.
- `derive_team_match`: groups states by `round`, each group through the same period logic, votes (or the 4–0–0 of a disqualification) summed with the missing-member penalty. Round `TEAM_EXTRA_BOUT_ROUND` decides if present; a tie otherwise means `extra_bout_due`. The device's own tally is reported only: a different `state.team` → `TeamTallyDiffersFromDevice`, so a `+15` pressed on the device cannot change the result. Fight boundaries in real frames are confirmed in stage 2b.
- Tul results use `tul::decide_tul` on judge scores; splitting real tul snapshots into performances is `rules::derive_tul` (open question 11, closed by stage 2b Task 6).

- [ ] **Step 1: Write the failing tests** in `rules.rs` (`fn st(red: [u8; 4], blue: [u8; 4], rr: u8, rw: u8, br: u8, bw: u8) -> BoutState` sets the cells, timer 1:00, running; `fn ended(s)` sets timer 0:00, not running; `fn one_round()` = setup with `ROUND_PRESETS[5]`):

```rust
#[test] fn true_result_is_shown_when_the_device_clips() {
    // the device's comparison floors at zero and reports a draw; the truth is −1 : 0 at every judge
    let mut s = ended(st([0; 4], [0; 4], 0, 1, 0, 0)); s.votes = Votes { red: 0, draw: 4, blue: 0 };
    let d = derive(&one_round(), DevicePointStorage::Raw, &[s]);
    assert_eq!(d.true_points[0], [-1; 4]); assert_eq!(d.votes, Votes { red: 0, draw: 0, blue: 4 });
    assert_eq!(d.verdict, Verdict::Winner(Outcome { winner: Side::Blue, by: WinBy::Votes }));
    assert!(d.prompts.contains(&Prompt::ResultDiffersFromDevice { device: Votes { red: 0, draw: 4, blue: 0 }, computed: Votes { red: 0, draw: 0, blue: 4 } }));
    assert!(d.prompts.contains(&Prompt::TrueScoreBelowZero { side: Side::Red, judge: JudgeId::new(1).unwrap(), true_points: -1 }));
}
#[test] fn true_result_recomputed_when_the_device_subtracts_and_clips_in_its_cells() {
    // judge 1 gives 1 point; first warning: device cell 1 → 0; second warning: cell stays 0. Truth: 1 − 2 = −1
    let states = [st([1, 0, 0, 0], [0; 4], 0, 0, 0, 0), st([0, 0, 0, 0], [0; 4], 0, 1, 0, 0), st([0, 0, 0, 0], [0; 4], 0, 2, 0, 0)];
    let d = derive(&one_round(), DevicePointStorage::PenaltiesApplied, &states);
    assert_eq!(d.true_points[0][0], -1);
    assert_eq!(derive(&one_round(), DevicePointStorage::Raw, &states).true_points[0][0], -2);
}
#[test] fn full_light_six_remarks_deduct_two_on_a_real_device() {
    let s = st([3, 0, 0, 0], [0; 4], 6, 0, 0, 0);
    let d = derive(&one_round().with_rules(RuleSet::FullLight), DevicePointStorage::Raw, &[s]);
    assert_eq!(d.true_points[0], [1, -2, -2, -2]); assert_eq!(d.verdict, Verdict::Undecided);
    assert!(!d.prompts.iter().any(|p| matches!(p, Prompt::DisqualifyNow { .. })));
}
#[test] fn full_light_nine_remarks_deduct_three_and_prompt_disqualification() {
    let s = st([3, 0, 0, 0], [0; 4], 9, 0, 0, 0);
    let d = derive(&one_round().with_rules(RuleSet::LightLow), DevicePointStorage::Raw, &[s]);
    assert_eq!(d.true_points[0][0], 0);
    assert!(d.prompts.contains(&Prompt::DisqualifyNow { side: Side::Red, remarks: 9, warnings: 0 }));
    assert_eq!(d.verdict, Verdict::Winner(Outcome { winner: Side::Blue, by: WinBy::PenaltySum }));
    assert_eq!(d.votes, Votes { red: 0, draw: 0, blue: 4 });
}
#[test] fn full_light_three_remarks_and_two_warnings_prompt_disqualification() {
    let d = derive(&one_round().with_rules(RuleSet::FullLight), DevicePointStorage::Raw, &[st([0; 4], [0; 4], 0, 0, 3, 2)]);
    assert!(d.prompts.contains(&Prompt::DisqualifyNow { side: Side::Blue, remarks: 3, warnings: 2 }));
}
#[test] fn standard_rules_do_not_prompt_on_nine_remarks() { /* same state with RuleSet::Standard → no DisqualifyNow, Undecided */ }
#[test] fn one_three_zero_on_a_device_is_flagged_as_a_tie() {
    let mut s = ended(st([1, 0, 0, 0], [0; 4], 0, 0, 0, 0)); s.votes = Votes { red: 1, draw: 3, blue: 0 };
    assert_eq!(derive(&one_round(), DevicePointStorage::Raw, &[s]).verdict, Verdict::ExtraRoundDue);
}
#[test] fn extra_round_uses_only_its_own_period_and_penalties() {
    /* regular round ends tied with a warning on Red; next states round_kind Extra with the device still showing that warning; Red 1, Blue 1 at all judges → true_points equal, under !PENALTIES_CARRY_INTO_EXTRA_TIME; verdict at end FirstTechnicalDue */
}
#[test] fn first_technical_needs_two_judges_on_a_device() { /* FirstTechnical, one judge differs → Undecided; two → Winner{FirstTechnical} */ }
#[test] fn team_match_from_snapshots_ignores_a_fifteen_on_the_device() {
    /* setup TeamSparring; five groups of states with votes summing to 7 : 6; last state.team red 22 → tally {7,6,7}, winner Red, prompt TeamTallyDiffersFromDevice */
}
#[test] fn team_tie_reports_extra_bout_due() { /* equal sums, no round 6 → winner None, extra_bout_due */ }
```

Property in `tests/props.rs`: `derive_agrees_with_engine(seq in vec(any_bout_input(), 0..80), rules in any_rule_set())` — `OperatorInput` left out of the sequence; sparring 2:00 × 1 under `Standard`, `FullLight` or `LightLow`, collecting every `StateChanged`: after each input, `derive(&setup, DevicePointStorage::Raw, &states).votes == e.state().votes` and, when `e.outcome()` is `Some`, `derive`'s `Verdict::Winner` is that outcome. A run that left `Regular` compares the current period only.

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout rules` → compile errors.
- [ ] **Step 3: Implement** `rules.rs`, using the shared functions from Tasks 5–6; it must not duplicate the formula.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): rules layer deriving true results from snapshots`

---

### Task 11: Judging-device interface and sound cue codes

**Files:**
- Create: `crates/champ-bout/src/device.rs`
- Modify: `crates/champ-bout/src/types.rs` (`SoundCue::device_code`, `from_device_code`), `crates/champ-bout/src/lib.rs`

**Interfaces:**
- Consumes: `BoutState`, `BoutSetup`, `SoundCue`, `SetupError`.
- Produces:

```rust
pub enum DeviceKind { Hardware, Emulator, Manual }
pub struct DeviceInfo { pub kind: DeviceKind, pub description: String }
pub enum LinkEvent { Connected(DeviceInfo), Lost, Restarted }
pub enum DeviceEvent { State(BoutState), Sound(SoundCue), Link(LinkEvent) }
pub enum DeviceCommand { SetupBout(BoutSetup), RestoreState(BoutState) }
pub struct Capabilities { pub accepts_setup: bool, pub accepts_restore: bool }
#[derive(thiserror::Error)] pub enum DeviceError { NotConnected, Unsupported, BoutInProgress, InvalidSetup(#[from] SetupError) }
pub trait JudgingDevice {
    fn info(&self) -> DeviceInfo;
    fn capabilities(&self) -> Capabilities;
    fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError>;
    fn poll(&mut self) -> Option<DeviceEvent>;      // next queued event, FIFO; None when empty; never blocks
}
impl SoundCue { pub fn device_code(self) -> u8; pub fn from_device_code(code: u8) -> Option<SoundCue>; }
```

Codes (§4.5): `Silence 0x00, TechPauseEnd 0xD0, EquipmentEnd 0xD2, DoctorEnd 0xD3, Stop 0xD4, RoundStart 0xD5, PowerOn 0xD7, LastSeconds 0xD8, FrameFromPc 0xD9, TulA 0xDA, TulB 0xDB, TulC 0xDC, TulD 0xDD`. `0xD1`, `0xD6` → `None`. The trait is poll-based so that a hardware implementation (stage 2b) can feed a queue from its own thread while the trait stays free of threads. `BoutSetup.rules` never reaches the device (firmware does not know it); `rules.rs` applies it on the program side.

- [ ] **Step 1: Write the failing tests** in `device.rs` and `types.rs`:

```rust
#[test] fn sound_codes_match_firmware_table() {
    assert_eq!(SoundCue::Stop.device_code(), 0xD4); assert_eq!(SoundCue::LastSeconds.device_code(), 0xD8); assert_eq!(SoundCue::Silence.device_code(), 0);
    for c in [SoundCue::PowerOn, SoundCue::FrameFromPc, SoundCue::RoundStart, SoundCue::Stop, SoundCue::LastSeconds, SoundCue::TechPauseEnd,
              SoundCue::EquipmentEnd, SoundCue::DoctorEnd, SoundCue::TulA, SoundCue::TulB, SoundCue::TulC, SoundCue::TulD, SoundCue::Silence] {
        assert_eq!(SoundCue::from_device_code(c.device_code()), Some(c));
    }
    assert_eq!(SoundCue::from_device_code(0xD1), None); assert_eq!(SoundCue::from_device_code(0xD6), None);
}
#[test] fn trait_is_object_safe() { struct Null; impl JudgingDevice for Null { /* info Manual, caps false/false, command → Err(Unsupported), poll → None */ } let mut d: Box<dyn JudgingDevice> = Box::new(Null); assert!(d.poll().is_none()); }
#[test] fn device_events_serialize() { /* DeviceEvent::Link(LinkEvent::Lost) round-trips through serde_json */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout device` → compile errors.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): JudgingDevice trait, events, commands, sound cue codes`

---

### Task 12: Emulator model

**Files:**
- Create: `crates/champ-bout/src/emulator.rs`, `crates/champ-bout/tests/scenario_sparring.rs`
- Modify: `crates/champ-bout/src/lib.rs`

**Interfaces:**
- Consumes: `Engine` (Tasks 3–9), `JudgingDevice` (Task 11).
- Produces:

```rust
pub struct Emulator { /* engine: Option<Engine>, connected: bool, queue: VecDeque<DeviceEvent>, setup: BoutSetup, now: Ticks */ }
impl Emulator {
    pub fn new(setup: BoutSetup) -> Result<Emulator, SetupError>;   // powered off, not connected
    pub fn power_on(&mut self, at: Ticks);     // Link(Connected), Sound(PowerOn), State(blank)
    pub fn unplug(&mut self);                  // Link(Lost); presses are still applied to the engine (the box keeps running), events are not queued until plug()
    pub fn plug(&mut self);                    // Link(Connected), State(current)
    pub fn restart(&mut self, at: Ticks);      // power cycle: engine = Engine::new(setup) (mode and presets kept, scores lost); Link(Restarted), Sound(PowerOn), State(blank)
    pub fn press(&mut self, input: Input, at: Ticks) -> Vec<Output>;   // advance(at) then apply; State/Sound outputs are also queued as DeviceEvents
    pub fn advance(&mut self, until: Ticks) -> Vec<Output>;
    pub fn engine(&self) -> &Engine;  pub fn phase(&self) -> Phase;  pub fn service_indicator(&self) -> String;
        // "0 00"… by mode; "9 11"… after F3; "0 60"/"0 30" after F4 in sparring; in tul-like modes once started: Mode::level_indicator of the current level
}
impl JudgingDevice for Emulator { /* info: Emulator; capabilities: setup true, restore true;
    SetupBout: Ok only in Phase::Setup (else BoutInProgress) → engine = Engine::new(setup)?, State(blank), Sound(FrameFromPc);
    RestoreState: engine.restore(state), State(state); both Err(NotConnected) when unplugged */ }
```

- [ ] **Step 1: Write the failing tests** in `emulator.rs` and the scenario file:

```rust
#[test] fn power_on_emits_connected_sound_and_blank_state() {
    let mut em = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap(); em.power_on(Ticks(0));
    assert!(matches!(em.poll(), Some(DeviceEvent::Link(LinkEvent::Connected(_)))));
    assert_eq!(em.poll(), Some(DeviceEvent::Sound(SoundCue::PowerOn)));
    assert_eq!(em.poll(), Some(DeviceEvent::State(BoutState::blank(Mode::Sparring)))); assert_eq!(em.poll(), None);
}
#[test] fn presses_produce_state_events_in_order() { /* Start, judge 1 red 2, judge 3 blue 1 → three State events, last has red [2,0,0,0,0] blue [0,0,1,0,0] */ }
#[test] fn setup_command_rejected_mid_bout() { /* after Start → command(SetupBout) == Err(BoutInProgress) */ }
#[test] fn restart_mid_round_then_restore_continues() {   // Review Focus 2
    let mut em = Emulator::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap(); em.power_on(Ticks(0));
    em.press(Input::Timekeeper(TkButton::Start), Ticks(0)); em.press(pt_input(1, Side::Red, 2), Ticks(1_000)); em.advance(Ticks(3_000));
    let before = em.engine().state().clone(); while em.poll().is_some() {}
    em.restart(Ticks(3_100));
    assert_eq!(em.poll(), Some(DeviceEvent::Link(LinkEvent::Restarted)));
    assert_eq!(em.poll(), Some(DeviceEvent::Sound(SoundCue::PowerOn)));
    assert_eq!(em.poll(), Some(DeviceEvent::State(BoutState::blank(Mode::Sparring))));
    em.command(DeviceCommand::RestoreState(before.clone())).unwrap();
    assert_eq!(em.poll(), Some(DeviceEvent::State(before.clone())));
    assert_eq!(em.phase(), Phase::Paused { cause: PauseCause::Button, resume_to: Resume::Round });
    em.press(Input::Timekeeper(TkButton::Start), Ticks(3_200)); em.advance(Ticks(3_300));
    assert_eq!(em.engine().state().timer, ClockTime { minutes: 1, seconds: 29 });   // 1:30 at the restart, one second after the resume
    assert_eq!(em.engine().state().red.points[0], 2);
}
#[test] fn unplugged_emulator_keeps_running_but_queues_nothing() { /* unplug, press, advance → poll None; plug → Link(Connected), State(current with changes) */ }
#[test] fn service_indicator_follows_f_keys() { /* "0 00"; F2 → "7 77"; F2×4 → "0 00"; F3 → "9 22"; F4 → "0 30" */ }
#[test] fn service_indicator_shows_tul_level() { /* F2 to Tul, Start → "717"; F4 → "727"; F4 → "737"; F4 → "717" */ }
```

`tests/scenario_sparring.rs`: a full 1:30 × 2 bout driven through `Emulator` only: power on, F1 once, Start, points by judges 1–4 for both sides, one remark and one warning for Blue through handset 5, Pause/Start, round end, break, Start, Equipment at 0:40 of round 2 left to expire then Start, second round to the end with Red ahead on judges 1, 2, 4 and Blue ahead on judge 3. Assert the exact sequence of `Sound` events (`PowerOn, RoundStart, LastSeconds×11, Stop, RoundStart, EquipmentEnd, LastSeconds×11, Stop`), the final `Outcome { Red, Votes }`, `votes == Votes { red: 3, draw: 0, blue: 1 }`, and that the number of `State` events equals the number of ticks-with-change plus accepted inputs (count both in the test).

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout emulator scenario` → compile errors.
- [ ] **Step 3: Implement** `emulator.rs`. `press`/`advance` push `State`/`Sound` outputs to `queue` only while `connected`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): on-screen judging emulator model`

---

### Task 13: Manual mode

**Files:**
- Create: `crates/champ-bout/src/manual.rs`
- Modify: `crates/champ-bout/src/engine.rs` (`Edit`, `Engine::edit`), `crates/champ-bout/src/lib.rs`

**Interfaces:**
- Consumes: Tasks 3–11.
- Produces:

```rust
// engine.rs
pub enum Edit { Timer(ClockTime), Points { side: Side, judge: JudgeId, value: u8 }, Remarks { side: Side, value: u8 }, Warnings { side: Side, value: u8 },
                Round(u8), DeclareWinner { winner: Side, by: WinBy } }
#[derive(thiserror::Error)] pub enum EditError { Finished, PointsAboveCap(u8), RoundOutOfRange(u8), TimerAboveRoundLength(ClockTime), PenaltiesWouldEndBout, NotDeclarable(WinBy) }
impl WinBy { pub fn is_operator_declared(self) -> bool; }   // the "chair" rows of the Task 6 table, plus Operator
impl Engine { pub fn edit(&mut self, edit: Edit) -> Result<Vec<Output>, EditError>; }
// manual.rs
pub enum ManualAction { Press(Input), Edit(Edit) }
pub struct ManualDevice { /* engine, queue, now */ }
impl ManualDevice {
    pub fn new(setup: BoutSetup) -> Result<ManualDevice, SetupError>;   // connected immediately; queues Link(Connected), State(blank)
    pub fn act(&mut self, action: ManualAction, at: Ticks) -> Result<Vec<Output>, EditError>;   // advance(at) then press or edit
    pub fn advance(&mut self, until: Ticks) -> Vec<Output>;  pub fn engine(&self) -> &Engine;
}
impl JudgingDevice for ManualDevice { /* info Manual; capabilities true/true; SetupBout allowed in any phase (operator's emergency tool: replaces the engine); RestoreState → engine.restore */ }
```

Edit rules: any `Edit` in `Finished` → `Err(Finished)`; `Points.value > MAX_POINTS` → `PointsAboveCap` (in tul-like modes the limit is `TUL_START_TENTHS`, and the edit sets `restored_deduction` and clears that judge's presses, so tul scores can be typed in, spec §5); `Round` outside `1..=setup.rounds` (or `1..=TEAM_EXTRA_BOUT_ROUND` in TeamSparring) → `RoundOutOfRange`; `Timer` above the current round length (break length in `Break`) → `TimerAboveRoundLength`; `Remarks` or `Warnings` whose value would make `penalty_disqualifies` true under `setup.rules` → `Err(PenaltiesWouldEndBout)` (the operator uses the handset 5 press so the normal rule fires); `DeclareWinner { by }` with `!by.is_operator_declared()` → `Err(NotDeclarable(by))`; otherwise `Finished`, `Outcome { winner, by }`, votes unchanged, `Sound(Stop)`. Every successful edit calls `decision::after_scoring_change` and emits `StateChanged`. The rule timers and `DisqualifyFighter` are `ManualAction::Press(Input::Operator(..))`.

- [ ] **Step 1: Write the failing tests** in `manual.rs`:

```rust
#[test] fn manual_presses_drive_same_engine() { /* act(Press(Start)); act(Press(judge 1 red 3)) → state red [3,0,0,0,0], phase Running */ }
#[test] fn edit_points_and_timer() {
    let mut m = ManualDevice::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
    m.act(ManualAction::Edit(Edit::Points { side: Side::Blue, judge: JudgeId::new(2).unwrap(), value: 7 }), Ticks(0)).unwrap();
    m.act(ManualAction::Edit(Edit::Timer(ClockTime { minutes: 0, seconds: 45 })), Ticks(0)).unwrap();
    assert_eq!(m.engine().state().blue.points[1], 7); assert_eq!(m.engine().state().timer, ClockTime { minutes: 0, seconds: 45 });
    assert_eq!(m.engine().state().votes, Votes { red: 0, draw: 3, blue: 1 });
}
#[test] fn edit_rejections() { /* Points 100 → PointsAboveCap(100); Round 3 → RoundOutOfRange(3); Timer 2:01 → TimerAboveRoundLength; Warnings 3 → PenaltiesWouldEndBout */ }
#[test] fn full_light_edit_cannot_skip_the_sum_rule() { /* FullLight: red.warnings 2, Edit::Remarks{Red, 3} → PenaltiesWouldEndBout; Remarks 2 → Ok */ }
#[test] fn tul_score_can_be_typed() { /* Mode::Tul: Edit::Points{Red, judge 1, 96} → points[0] 96; 101 → PointsAboveCap(101) */ }
#[test] fn declare_winner_finishes_bout() { /* DeclareWinner{Blue, Operator} → Finished, Outcome{Blue, Operator}, Sound(Stop); further Edit → Err(Finished) */ }
#[test] fn rule_timer_reasons_can_be_declared() { /* NoShow timer expires → DeclareWinner{Red, NoShow} → Outcome{Red, NoShow}; DeclareWinner{Red, Votes} earlier → Err(NotDeclarable(Votes)) */ }
#[test] fn setup_command_allowed_mid_bout_in_manual_mode() { /* Start, then command(SetupBout) → Ok, state blank */ }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout manual` → compile errors.
- [ ] **Step 3: Implement** `Engine::edit` and `manual.rs`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): manual mode with validated operator edits`

---

### Task 14: Snapshot diff

**Files:**
- Create: `crates/champ-bout/src/diff.rs`
- Modify: `crates/champ-bout/src/lib.rs`

**Interfaces:**
- Consumes: `BoutState`.
- Produces:

```rust
pub enum Change {
    Points { side: Side, judge: JudgeId, from: u8, to: u8 }, Remarks { side: Side, from: u8, to: u8 }, Warnings { side: Side, from: u8, to: u8 },
    Timer { from: ClockTime, to: ClockTime }, Round { from: u8, to: u8 }, RoundKind { from: RoundKind, to: RoundKind },
    Votes { from: Votes, to: Votes }, Flags { from: Flags, to: Flags }, Mode { from: Mode, to: Mode }, Team { from: Option<TeamTally>, to: Option<TeamTally> },
}
pub struct StateDiff { pub changes: Vec<Change> }   // fixed order: Mode, Timer, Points red j1..5, Remarks red, Warnings red, Points blue…, Round, RoundKind, Votes, Flags, Team
impl StateDiff { pub fn is_empty(&self) -> bool; pub fn touches_scoring(&self) -> bool; /* any Points/Remarks/Warnings/Round/RoundKind/Team, except a Round change between 9 and 0 (the first-technical display) */
                 pub fn timer_went_up(&self) -> bool; pub fn point_delta(&self, side: Side, judge: JudgeId) -> i16; }
pub fn diff(prev: &BoutState, next: &BoutState) -> StateDiff;
pub fn apply(prev: &BoutState, d: &StateDiff) -> BoutState;   // sets each `to`; ignores `from`
```

- [ ] **Step 1: Write the failing tests** in `diff.rs`:

```rust
#[test] fn diff_of_equal_states_is_empty() { let s = BoutState::blank(Mode::Sparring); assert!(diff(&s, &s).is_empty()); }
#[test] fn diff_lists_changed_fields_only() {
    let a = BoutState::blank(Mode::Sparring); let mut b = a.clone(); b.red.points[2] = 3; b.timer = ClockTime { minutes: 1, seconds: 59 };
    let d = diff(&a, &b);
    assert_eq!(d.changes, vec![Change::Timer { from: ClockTime::ZERO, to: ClockTime { minutes: 1, seconds: 59 } },
                               Change::Points { side: Side::Red, judge: JudgeId::new(3).unwrap(), from: 0, to: 3 }]);
    assert_eq!(d.point_delta(Side::Red, JudgeId::new(3).unwrap()), 3); assert!(d.touches_scoring());
}
#[test] fn timer_went_up_is_detected() {   // Review Focus 7
    let mut a = BoutState::blank(Mode::Sparring); a.timer = ClockTime { minutes: 0, seconds: 10 }; a.flags.main_timer_running = true;
    let mut b = a.clone(); b.timer = ClockTime { minutes: 2, seconds: 0 };
    let d = diff(&a, &b); assert!(d.timer_went_up()); assert!(!diff(&b, &a).timer_went_up());
}
#[test] fn first_technical_round_blink_is_not_scoring() {
    let mut a = BoutState::blank(Mode::Sparring); a.round = 9; let mut b = a.clone(); b.round = 0;
    assert!(!diff(&a, &b).touches_scoring()); b.round = 2; assert!(diff(&a, &b).touches_scoring());
}
```

Property in `tests/props.rs` (strategy `any_state()` generating every field, including `Option<TeamTally>`): `apply_diff_reproduces_next(a in any_state(), b in any_state())` → `apply(&a, &diff(&a, &b)) == b`; `diff_is_empty_iff_equal(a, b)` → `diff(&a,&b).is_empty() == (a == b)`.

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout diff` → compile errors.
- [ ] **Step 3: Implement** `diff.rs`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): state snapshot diff`

---

### Task 15: Journal model, recovery, protocol and replay

**Files:**
- Create: `crates/champ-bout/src/journal.rs`
- Modify: `crates/champ-bout/src/lib.rs`

**Interfaces:**
- Consumes: `BoutState`, `BoutSetup`, `StateDiff`, `WinBy`, `LinkEvent`, `SoundCue`, `ManualAction`, `effective`, `VOTING_JUDGES`, `rules::{derive, DerivedResult}`, `guesses::DEVICE_POINT_STORAGE`.
- Produces:

```rust
pub struct UnixMillis(pub i64);
pub enum OperatorAction { BoutSelected { bout_number: u16 }, WinnerConfirmed { winner: Side, by: WinBy }, ResultCancelled, Manual(ManualAction),
                          TulChosen { number: u8, name: String }, ExtraBoutFighters { red: String, blue: String } }
pub enum RecordBody { Setup(BoutSetup), Snapshot { state: BoutState, diff: StateDiff }, Operator(OperatorAction), Link(LinkEvent), Sound(SoundCue) }
pub struct JournalRecord { pub seq: u64, pub at: UnixMillis, pub body: RecordBody }   // seq starts at 1, +1 per record
pub struct Journal { /* records: Vec<JournalRecord> */ }
#[derive(thiserror::Error)] pub enum ReplayError { SeqGap { expected: u64, found: u64 }, SnapshotBeforeSetup { seq: u64 }, DiffMismatch { seq: u64 } }
impl Journal {
    pub fn new() -> Journal;
    pub fn record_setup(&mut self, at: UnixMillis, setup: BoutSetup) -> &JournalRecord;
    pub fn record_snapshot(&mut self, at: UnixMillis, state: BoutState) -> &JournalRecord;   // diff vs previous snapshot, or vs BoutState::blank(state.mode) for the first
    pub fn record_operator(&mut self, at: UnixMillis, action: OperatorAction) -> &JournalRecord;
    pub fn record_link(&mut self, at: UnixMillis, event: LinkEvent) -> &JournalRecord;
    pub fn record_sound(&mut self, at: UnixMillis, cue: SoundCue) -> &JournalRecord;
    pub fn records(&self) -> &[JournalRecord];  pub fn setup(&self) -> Option<&BoutSetup>;  pub fn last_state(&self) -> Option<&BoutState>;
    pub fn snapshots(&self) -> Vec<BoutState>;                                 // in seq order
    pub fn derived(&self) -> Option<DerivedResult>;                            // derive(setup, DEVICE_POINT_STORAGE, snapshots); None before setup
    pub fn protocol(&self) -> Protocol;
    pub fn replay(records: Vec<JournalRecord>) -> Result<Journal, ReplayError>;   // re-derives every Snapshot diff by applying the diff to the previous snapshot and recomputing; stored diff must equal recomputed
}
pub struct ProtocolRow { pub seq: u64, pub at: UnixMillis, pub round: u8, pub round_kind: RoundKind, pub time: ClockTime,
                         pub red: SideState, pub blue: SideState, pub red_total: i16, pub blue_total: i16, pub changes: Vec<Change> }
    // totals: sparring modes Σ effective over VOTING_JUDGES; tul-like Σ tenths over JudgeId::ALL (shown, never decides)
pub struct Protocol { pub setup: Option<BoutSetup>, pub rows: Vec<ProtocolRow>, pub outcome: Option<(Side, WinBy)> /* from the last WinnerConfirmed */, pub derived: Option<DerivedResult> }
```

Protocol rows: one per `Snapshot` whose `diff.touches_scoring()`, plus one for the first snapshot; `Operator`, `Link` and `Sound` records never make rows. Rows are in `seq` order regardless of `at`. `derived` shows the true result next to the device's even when the device clips; the winner stays whatever the operator confirmed.

- [ ] **Step 1: Write the failing tests** in `journal.rs` (`fn s(points_red_j1: u8, secs: u16) -> BoutState` helper):

```rust
#[test] fn first_snapshot_diffs_against_blank() { let mut j = Journal::new(); j.record_setup(UnixMillis(1), setup()); let r = j.record_snapshot(UnixMillis(2), s(2, 119)); match &r.body { RecordBody::Snapshot { diff, .. } => assert_eq!(diff.changes.len(), 2), _ => panic!() } }
#[test] fn seq_is_dense_and_last_state_is_latest() { /* setup, 3 snapshots, operator action → seqs 1..=5, last_state == third snapshot */ }
#[test] fn backwards_timestamp_is_kept_in_seq_order() {   // Review Focus 6
    let mut j = Journal::new(); j.record_setup(UnixMillis(1_000), setup());
    j.record_snapshot(UnixMillis(5_000), s(1, 110)); j.record_snapshot(UnixMillis(4_000), s(2, 109));
    assert_eq!(j.last_state().unwrap().red.points[0], 2);
    let p = j.protocol(); assert_eq!(p.rows.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![2, 3]); assert_eq!(p.rows[1].at, UnixMillis(4_000));
}
#[test] fn protocol_rows_only_for_scoring_changes() { /* snapshots: points change, timer-only change, remark change → 3 rows (first + 2 scoring), totals = Σ effective over judges 1–4 */ }
#[test] fn protocol_shows_true_result_when_device_clips() {
    /* setup, snapshot with red.warnings 1, all points 0, device votes {0,4,0} → p.rows.last().red_total == -4; p.derived.unwrap().votes == {0,0,4} */
}
#[test] fn derived_uses_the_setups_rule_set() { /* FullLight setup, snapshot blue 3 remarks 2 warnings → j.derived().prompts contains DisqualifyNow */ }
#[test] fn operator_records_tul_and_extra_bout_fighters() { /* TulChosen{2, "Дан-Гун"}, ExtraBoutFighters{invented names} round-trip, no protocol rows */ }
#[test] fn replay_reproduces_journal_and_rejects_tampering() {
    /* build journal with 4 snapshots; Journal::replay(records.clone()) == original;
       modify one stored diff → Err(DiffMismatch{seq}); drop record 3 → Err(SeqGap{expected: 3, found: 4}); snapshot before setup → Err(SnapshotBeforeSetup{seq: 1}) */
}
#[test] fn record_serde_round_trip() { /* every RecordBody variant through serde_json */ }
```

Property in `tests/props.rs`: `replay_reproduces_final_state(states in vec(any_state(), 1..30))` — record setup then each state; `Journal::replay(records)` succeeds and its `last_state()` equals the last generated state; and sequentially applying the stored diffs to `BoutState::blank(mode)` gives the same state (replay through the diff logic).

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-bout journal` → compile errors.
- [ ] **Step 3: Implement** `journal.rs`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-bout` → all passed.
- [ ] **Step 5: Commit** — `feat(bout): append-only bout journal with recovery, protocol and replay`

---

### Task 16: Journal file layer in `champ-store`

**Files:**
- Create: `crates/champ-store/src/bout_journal.rs`
- Modify: `crates/champ-store/Cargo.toml` (deps `champ-bout = { path = "../champ-bout" }`, `serde_json = "1"`, `crc32fast = "1"`; dev `tempfile = "3"`), `crates/champ-store/src/lib.rs`

**Interfaces:**
- Consumes: `JournalRecord`, `UnixMillis` from Task 15.
- Produces:

```rust
pub const JOURNAL_MAGIC: &[u8; 8] = b"CHTKJNL1";
pub fn journal_file_name(bout_number: u16, started: UnixMillis) -> String;   // "bout-00042-1762300000000.jnl"
pub struct JournalWriter { /* file */ }
impl JournalWriter {
    pub fn create(path: &Path) -> io::Result<JournalWriter>;       // writes magic; fails if the file exists
    pub fn open_append(path: &Path) -> io::Result<JournalWriter>;  // validates magic, truncates a torn tail, positions at end
    pub fn append(&mut self, rec: &JournalRecord) -> io::Result<()>;  // u32 LE len + u32 LE crc32(json) + json; write_all; sync_data
}
pub struct ReadReport { pub records: Vec<JournalRecord>, pub torn_tail: bool }
pub fn read(path: &Path) -> io::Result<ReadReport>;
```

Read rules: a record is torn when fewer than 8 header bytes remain, fewer than `len` body bytes remain, or the crc does not match; if the torn record is the last thing in the file → dropped, `torn_tail = true`; a crc mismatch followed by more bytes → `io::ErrorKind::InvalidData` (mid-file corruption is never silently skipped); bad magic → `InvalidData`. `len` above 16 MiB → `InvalidData`.

- [ ] **Step 1: Write the failing tests** in `bout_journal.rs` (`fn recs(n) -> Vec<JournalRecord>` builds `n` snapshot records via `Journal`):

```rust
#[test] fn append_then_read_round_trips() { /* create, append 5, read → 5 equal records, torn_tail false */ }
#[test] fn torn_last_record_is_dropped_earlier_kept() {   // Review Focus 1
    let d = tempfile::tempdir().unwrap(); let p = d.path().join("Ковёр 3").join("bout.jnl"); std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let mut w = JournalWriter::create(&p).unwrap(); for r in recs(3) { w.append(&r).unwrap(); } drop(w);
    let bytes = std::fs::read(&p).unwrap(); std::fs::write(&p, &bytes[..bytes.len() - 7]).unwrap();
    let rep = read(&p).unwrap(); assert_eq!(rep.records.len(), 2); assert!(rep.torn_tail);
    let mut w = JournalWriter::open_append(&p).unwrap(); w.append(&recs(4)[3]).unwrap(); drop(w);
    let rep = read(&p).unwrap(); assert_eq!(rep.records.len(), 3); assert!(!rep.torn_tail); assert_eq!(rep.records[2].seq, 4);
}
#[test] fn torn_header_only_is_dropped() { /* truncate to leave 3 bytes of the last header → 2 records, torn_tail */ }
#[test] fn mid_file_corruption_is_an_error() { /* flip one byte inside record 2 of 3 → read → Err(InvalidData) */ }
#[test] fn bad_magic_is_an_error() { /* write b"garbage" → Err(InvalidData) */ }
#[test] fn create_refuses_existing_file() { /* second create → Err(AlreadyExists) */ }
#[test] fn file_name_is_stable() { assert_eq!(journal_file_name(42, UnixMillis(1_762_300_000_000)), "bout-00042-1762300000000.jnl"); }
```

- [ ] **Step 2: Run to verify failure** — `cargo test -p champ-store` → compile errors.
- [ ] **Step 3: Implement** `bout_journal.rs`; `append` ends with `self.file.sync_data()`.
- [ ] **Step 4: Run to verify pass** — `cargo test -p champ-store` → 7 passed; `cargo deny check licenses` → ok (`crc32fast` is MIT/Apache-2.0).
- [ ] **Step 5: Commit** — `feat(store): append-only bout journal file with torn-tail recovery`

---

## Open questions for the owner / hardware capture

Each open item has a named default in `crates/champ-bout/src/guesses.rs`; changing one is a one-line edit after stage 0.5.

**Resolved**

- R1. Who votes: judges 1–4 in sparring, the fifth is the referee; all five in tul (owner). `VOTING_JUDGES`, Task 7.
- R2. Tul winner: votes on each judge's sum, no grand total; `WinBy::TulTotal` removed (owner, 09 §3.1). Tasks 7, 8.
- R3. Tul scale: 10.0, 0.2 per error, gross 0; one level individual, two levels team and traditional, up to 6 and up to 4 at 0.5 (09, manual). The device side of it stays open, see 6 and 7.
- R4. Control mapping for sparring: Старт starts each round, extra round two presses, first action one press with 9/0, Стоп cancels (manual). The button identity stays open, see 3.
- R5. Team match score: sum of votes, +4 on disqualification, tied match → extra bout of 2:00 then first action, `+15` cancelled since 01.03.2026 and not used (09 §5.2, К26). The old `TEAM_FIGHT_TIE_IS_DRAW` is gone: a tied fight simply adds its votes.
- R6. Missing member penalty: a setting, default 5 (spec §5).
- R7. Full-light and light-low, three remarks: the point is deducted every time; 6 remarks −2, 9 remarks −3; 9 remarks also disqualify (owner; 09 §2.4). A confirmed rule in `penalties.rs`, no constant in `guesses.rs`. Tests in Tasks 5 and 10. The [вывод] in 09 §2.4 and question 5 in 09 §10 can be closed.
- R8. Extra-round break: none; the system waits for the press (manual). `EXTRA_ROUND_HAS_BREAK` removed.
- R9. Ф keys: Ф1 durations, Ф2 modes, Ф3 extra timers, Ф4 break in sparring and level in tul-like modes, with indicator codes (manual). Ф3 cycle order follows the manual.
- R10. Extra-time regulation: draw → extra round → first action (spec §5 [З]). The cup variant uses the button. Traditional 60–75 s with stops at 75 (manual, T50).

**Open**

1. `SIDE_A_IS_RED` — which frame side is red (§4.3 [Г]). Only stage 2b reads it.
2. `PENALTY_HANDSET`, `REFEREE_REMARK_VALUE`, `REFEREE_WARNING_VALUE` — that remarks and warnings come from handset 5, and on which buttons. Also whether a handset has one set of 1/2/3 with a side selector or two sets. Capture; if they come from elsewhere only the routing in `penalties.rs` changes.
3. `START_IS_FIRMWARE_20H`, `START_SKIPS_BREAK`, `START_AFTER_FINISH_RESETS`, `TUL_ADVANCE_BUTTON`, `TUL_CLEAR_BUTTON` — the extract loses the icons. The older manual has green Пуск start the bout and Старт clear the board, so the two "same button" presses of the extra round may turn out to be two buttons. The engine models the press sequence; only labels change.
4. `ROUND_START_CUE` (`D5` [Г]), `ROUND_END_CUE` (`D4` at the end of every round or only of the bout), `TUL_REPEAT_CUE`, `TRADITIONAL_AUTOSTOP_CUE` (`DA`–`DD` [Г]), and whether `LastSeconds` also sounds at 0:00 (`LAST_SECONDS_BELOW`).
5. `TECH_PAUSE_SECONDS` — duration of the `ПАУЗА ТЕХ` timer (`D0`, default 1:00 [Г]) and whether it is used for anything beyond handset registration. `EXTRA_TIMER_DEFAULT_INDEX` — preset at power-on. Which firmware build is in the box (Ф4 exists only in `TW`, §1).
6. `TUL_FIRMWARE_START_TENTHS` — firmware constants 150 and 170 against the manual's and the rules' 10.0. **Not reconcilable from documents.** The engine uses 10.0; if a real device starts at 150 or 170, stage 2b must learn what those cells mean before `decide_tul` can be fed.
7. `TUL_BUTTON_EFFECTS` — increments per handset button per level, `INDIVIDUAL_TUL_LEVELS_CHANGE_SCORING`, the manual's third level with a repeated code in team tul and traditional sparring; `BC` block layout. **Handset labels 0.5, 1.0, 0 have no 0.2 button,** which only capture or the owner can explain.
8. `POINTS_ACCEPTED_WHEN_TIMER_STOPPED` — whether points pressed in `Ready`/`Break` are counted by the firmware (only "not during pause" is [Ф]).
9. `VOTES_UPDATED_LIVE`, `EXTRA_ROUND_DISPLAY_NUMBER`, `FIRST_TECHNICAL_TIMER_RUNS`, `FIRST_TECHNICAL_ZEROES_BOARD`, `FIRST_TECHNICAL_ROUND_TOGGLE_TICKS` — sequencing and display of the extra states.
10. `PENALTIES_CARRY_INTO_EXTRA_TIME` — rules say no (T40 a.v); does the device reset them? `derive` handles both. `DEVICE_POINT_STORAGE` — do device cells already include penalties, and where exactly does "система в минус не уходит" clip?
11. Tul memory on a real device and after restart: how frames show the two tuls and the shown total; how to split them for `decide_tul`; first-tul scores after a device restart in mid-second-tul must come from the journal. Stage 2b, after capture.
12. `TUL_TIEBREAK_COUNTS_ALONE` — does a tie-break tul count alone?
13. `TRADITIONAL_AUTOSTOP_ZEROES` — the manual says both "over 75 s zeroes" and "stops itself at 75 s"; does reaching 75 zero? Firmware seconds also shift the window by about 0.3–0.4 s from real time; accepted, the device is what the judges see.
14. `TEAM_FIGHTS_REDUCED_BY_MISSING`, `TEAM_EXTRA_BOUT_VOTES_ADDED` — how a team of 3–4 fights (09 §10 question 4).
15. Whether a second doctor/equipment press restarts or is ignored while one runs (`ExtraTimerActive` default: ignored).
16. Rule timers on a real device: firmware presets top out at 2:00 and do not accumulate, the rule is 3:00 cumulative. `RuleClock` runs on the laptop beside the device; stage 3 decides how the operator sees both.

## Done when

- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check` and `cargo deny check licenses` pass locally and in CI.
- `champ-bout` contains no use of `std::time`, `std::thread`, `std::fs`, `std::net` (Task 1 test), does not depend on `champ-core`, and `#![forbid(unsafe_code)]` is present in both crates. No stage 1 type changed.
- Every property test in `tests/props.rs` passes with `PROPTEST_CASES=2000`: points in range, tul values in range, timer monotonic while running and frozen while paused, bout always terminates (sparring and team sparring), `derive` agrees with the engine under all three rule sets, `apply(diff)` reproduces the next state, replay reproduces the final state.
- `tests/scenario_sparring.rs` passes with the exact sound-cue sequence listed in Task 12.
- Every line of "Review Focus" has its named test passing in the task it points to.
- Rule tests pass: `decide` on 1–3–0; 6 remarks −2 and 9 remarks −3 with disqualification at 9 in full-light and light-low; tul winner by votes with a lower total; the 7 : 6 team example; `fifteen_point_keys_do_nothing`; `true_result_is_shown_when_the_device_clips`.
- `WinBy::TulTotal`, `TkButton::Prepare`, `TkButton::Remark`, `TkButton::Warning` do not exist, and no code path awards 15 points.
- Every unconfirmed value used by the engine is a documented constant in `guesses.rs`, and the full-light remark rule is not among them; `grep -n "0x" crates/champ-bout/src` matches only `SoundCue::device_code`/`from_device_code` and their test.
- `Emulator` and `ManualDevice` both compile as `Box<dyn JudgingDevice>` and drive one `Engine` type; no byte-level or serial concept appears in `champ-bout`'s public API.
