# Stages 2b and 3 — Mat and Scoreboard Implementation Plan

**Goal:** A real bout on one laptop: the real «Рачок» on USB, the operator screen on the laptop, the scoreboard on a TV, sounds, a journal that survives a crash, and the result written into the bracket.

**Architecture:** Three layers, each testable without the next. `champ-rachok` turns bytes into `DeviceEvent` (the existing stage 2b plan). A new crate, `champ-mat`, owns one mat's work: bout selection, journal, result, recovery, and the data of each screen, all without Tauri. The desktop app is a thin shell over it: one worker thread, plain commands in, ready-made views out, two windows.

**Tech Stack:** Rust stable, Tauri 2, React 19 and TypeScript, i18next, SQLite through `champ-store`, `serialport` 4, `rodio` for sound, Vitest, proptest.

**Spec:** `docs/specs/2026-11-05-champtkd-design.md`, sections 4.4, 4.5, 6, 7, 8, 8а, 8б, 11. Device authority: `docs/legacy/10-rachok-capture.md`. Rules: `docs/legacy/09-judging-rules.md`.

**How the two stages join:** Part A is `docs/plans/2026-11-06-stage-2b-rachok-adapter.md`, Tasks 1 to 12, carried out as written. It is not repeated here. Part B continues from Task 14. All work with the real box and handsets comes at the very end, by the owner's decision: Task 13, then Task 31. Until then everything runs on the recordings and the emulator.

## Global Constraints

Everything in the Global Constraints of the stage 2b plan applies to all tasks. In addition:

- All repository text (commits, comments, docs, logs, signatures) is in the owner's name only, with no attribution lines. Git author stays `JellyfishKa`.
- `champ-rachok` is the only crate that knows protocol bytes. `champ-bout` and `champ-core` stay free of IO, threads and wall clock. `champ-mat` has no Tauri dependency.
- `#![forbid(unsafe_code)]` in `champ-mat`.
- Sides are fixed and not configurable: bracket, red on top of a pair; spectators' board, red right, blue left; operator and judges' side, red left, blue right.
- Spectators never see a pause reason: the board says only «ПАУЗА», with no doctor or equipment timer. The operator sees those timers.
- During a bout the time shown is the time in the device's frame, never the laptop's clock.
- Strings live in `apps/desktop/ui/src/locales` in Russian and English; `noHardcodedStrings.test.ts` must pass. An error says what happened, what it means for the tournament, and what to press.
- CSP stays `style-src 'self'`: CSS files only. React's `style` prop is allowed (it goes through CSSOM); `<style>` tags and inline `style=""` in static HTML are not. No web fonts and no CDN at runtime. The `docs/design` boards use a web font for preview only.
- Every Tauri command is `#[tauri::command(async)]` or returns at once: a sync command runs on the main thread and would freeze both windows.
- Animations use only `transform` and `opacity`, and a setting turns them off.
- Windows 10 and 11, `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`. New dependencies must pass `cargo deny check licenses`; regenerate `THIRD-PARTY-NOTICES.txt`.
- No real names anywhere in the repository, including fixtures, screenshots and training data.
- Out of scope here, and left for their stages: secretary screens and placing categories on mats (4), transfers and sync (5, spec 8.7а), the old-program look (8а.1), reports other than the bracket and call sheet (6), installer and built-in guide (7).
- Commands that must pass: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check`, `cargo deny check licenses`; in `apps/desktop/ui`: `npm run lint`, `npm run typecheck`, `npm test`.

## Review Focus

1. A second bout selected, or the window closed, while the box's timer runs: the running bout is never lost or closed silently. `select_refused_while_running`, Task 16; `close_asks_while_a_bout_runs`, Task 20.
2. The box still shows the last bout's scores when the next bout goes on the board: old cells must not count for the new bout. `stale_board_is_not_the_new_bout`, Task 16.
3. The program is killed in mid-bout and restarted, with the box still running: same bout on screen, the journal goes on, and no result is written twice. `restart_mid_bout_continues_the_journal`, `confirm_replayed_after_crash_changes_nothing`, Task 17.
4. The TV is unplugged and plugged back in during a round: no panic, the operator's work goes on, and the board returns to the current state. `board_placement_*`, Task 20; `board_view_after_reload_is_current`, Task 22.
5. The disk fills or the journal write fails during a bout: the board and the operator keep working, a banner says results are not being saved, and confirming a result is refused with a clear message. `journal_failure_keeps_the_board_and_blocks_the_result`, Task 17.
6. Doctor timer running on the box: the board keeps the main time and says only «ПАУЗА». `pause_reason_never_reaches_the_board`, Task 18.
7. Sixteen points a second on a slow disk: frames are not lost and the UI gets at most 20 updates a second, with the last state always delivered. `burst_is_coalesced_and_the_last_view_arrives`, Task 19.
8. A double click on «Подтвердить победителя», or a key held down: one result only. `double_confirm_is_one_result`, Task 16.
9. A 40-character name, or a name with `і`: it fits on the board at 20 to 30 metres and reaches the device safely. `fit_font_*`, Task 23; `b1_never_holds_a_frame_byte_in_a_field`, stage 2b Task 9.
10. A worker panic: the mat comes back by itself on the same bout, with the panic in the log. `worker_panic_restarts_from_recovery`, Task 19.

## File Structure

```
crates/champ-rachok/                 Part A, see the stage 2b plan
crates/champ-mat/
  Cargo.toml                         deps: champ-core, champ-bout, champ-store, serde, thiserror; dev: champ-rachok, tempfile, serde_json
  src/lib.rs                         forbid(unsafe_code); re-exports
  src/roster.rs                      entrant names and clubs for a division
  src/setup.rs                       Division and BoutKey to BoutSetup; category label
  src/bridge.rs                      journal and DerivedResult to Attempt, TulPass, TeamBout
  src/device_slot.rs                 Hardware, Emulator or Manual behind one pump
  src/session.rs                     MatSession: commands, frames, journal, result
  src/recovery.rs                    reopening after a crash
  src/views.rs                       OperatorView, BoardView and their builders
  src/runtime.rs                     worker thread, command channel, coalescing, panic restart
  src/training.rs                    training tournament, invented data only
  tests/training_run.rs              whole tournament on the emulator
  tests/replay_to_bracket.rs         recorded device frames through to the bracket
  tests/view_json.rs                 writes and checks UI fixtures
crates/champ-store/
  migrations/0003_mat.sql            mat_state, mat_outbox
  src/store.rs                       save_bout_result, outbox, mat state
apps/desktop/src-tauri/
  src/mat.rs                         commands and event sink
  src/board_window.rs                monitor watch, pure placement rule
  src/sound.rs                       rodio player, bundled and override sounds
  sounds/*.wav                       own sounds, made by scripts/make-sounds.mjs
  tauri.conf.json, capabilities/     hidden board window
apps/desktop/ui/src/
  lib/view.ts, lib/useView.ts        view types, subscription with resync
  board/*                            scoreboard window screens
  operator/*                         operator screen
  equipment/*                        equipment check
  print/*                            bracket and call sheet print
  fixtures/*.json                    written by tests/view_json.rs
docs/design/                         BoardSparring, TulDraw, CallSheet boards, approved
```

---

## Part A: the Rachok adapter

### Tasks 1 to 12: as written in the stage 2b plan

Do them in order. Before Task 1, check the stage 2b plan's assumptions against `main` (`0088b0d` or later): stages 0, 1 and 2a are merged, and the plan was written against them.

- [ ] **Step 1:** Run stage 2b plan Tasks 1, 2, 3, 4, 5, 6, 7, 7b, 8, 9, 10, 11, 12. Its "Review Focus" and "Done when" lists hold here unchanged, except that Task 13 is not a condition of them.

The owner's answers to its two questions: O3, names on the line stay `name`, line feed, `club`, cut to 20 bytes, as the old program did. O5, the full 1.2 MB of anonymised fixtures enter the repository.

---

## Part B: the mat

### Task 14: `champ-mat`, roster and bout setup

**Files:** Create `crates/champ-mat/Cargo.toml`, `src/lib.rs`, `src/roster.rs`, `src/setup.rs`. Modify root `Cargo.toml`.

**Interfaces:**
- Consumes: `champ_core::{Division, Discipline, Mode, Bracket, BoutKey, DivisionEntryId, AthleteEntry, Team, Delegation, RoundRules}`, `champ_bout::{BoutSetup, Participant, RoundPreset, ROUND_PRESETS, RuleSet, TeamSetup}`.
- Produces:

```rust
pub enum Lang { Ru, En }   // the desktop's `Language` converts into it
pub struct Roster { /* DivisionEntryId to Participant */ }
impl Roster {
    pub fn build(d: &Division, entries: &[AthleteEntry], teams: &[Team], delegations: &[Delegation]) -> Roster;
    /// Unknown id: name "—", club empty, never a panic.
    pub fn participant(&self, id: DivisionEntryId) -> champ_bout::Participant;
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SetupMapError {
    #[error("the bout has no two entrants yet")] BoutNotReady,
    #[error("bout number {0} does not fit the device's field")] BoutNumberTooLarge(u32),
    #[error("a scored event has no bouts")] ScoredDivision,
    #[error(transparent)] Setup(#[from] champ_bout::SetupError),
    #[error(transparent)] Bracket(#[from] champ_core::BracketError),
}
pub fn device_mode(d: &Division) -> Result<champ_bout::Mode, SetupMapError>;
pub fn category_label(d: &Division, lang: Lang) -> String; // d.name, else from sex, age, qual, weight, discipline
pub fn bout_setup(d: &Division, b: &Bracket, key: BoutKey, roster: &Roster, lang: Lang) -> Result<BoutSetup, SetupMapError>;
```

Mode table: personal `Sparring(_)` to `Sparring`; team `Sparring(_)` to `TeamSparring`; personal `Tul` to `Tul`; team `Tul` to `TeamTul`; `Traditional` to `TraditionalSparring`; scored disciplines give `ScoredDivision`. `RuleSet` comes from `SparringVariant`. Time, rounds and break come from `round_rules`, else `ROUND_PRESETS[0]`. `tuls_per_meeting` comes from the division. Red is the bracket's upper slot of the pair. Only `BoutSetup::sparring` exists as a constructor: start from it and set the fields, and let `Engine::new` be the validity check in the tests.

- [ ] **Step 1: Write the failing tests** in `setup.rs`: `every_discipline_maps_to_its_mode`, `scored_division_has_no_setup`, `bye_is_not_ready` (one entrant gives `BoutNotReady`), `red_is_the_upper_slot`, `round_rules_reach_the_setup` (1:30 × 2 and break 0:30 appear in the setup), `bout_number_70000_is_refused`, `label_uses_name_when_set`.
- [ ] **Step 2:** Run `cargo test -p champ-mat`. Expected: compile errors for the missing functions.
- [ ] **Step 3:** Implement. Roster names are as stored; the club is the delegation's club or region.
- [ ] **Step 4:** Run `cargo test -p champ-mat`. Expected: PASS.
- [ ] **Step 5: Commit** — `feat(mat): crate, roster and bout setup from the bracket`.

### Task 15: From the journal to the bracket

**Files:** Create `crates/champ-mat/src/bridge.rs`.

**Interfaces:**
- Consumes: `Journal::{derived, derived_team_match, derived_tul}`, `DerivedResult`, `TeamMatchResult`, `Outcome`, `WinBy`, `Bracket::{record_attempt, decide, record_tul_pass, start_team_match, record_team_bout, record_team_extra}`, `Attempt`, `AttemptScores`, `SparringScores`, `TulPass`, `TeamBout`, `TeamBoutResult`.
- Produces:

```rust
pub fn core_side(s: champ_bout::Side) -> champ_core::Side;
pub fn win_method(by: champ_bout::WinBy) -> champ_core::WinMethod;   // exhaustive, no `_` arm
pub fn sparring_attempt(seq: u8, j: &Journal, winner: Option<Outcome>, duration_seconds: Option<u16>) -> Attempt;
pub fn tul_pass(j: &Journal, performance: &TulCards, red_tul: Option<TulName>, blue_tul: Option<TulName>, selection: TulSelection) -> TulPass;
pub fn team_bout(seq: u8, red_fighter: Option<EntryId>, blue_fighter: Option<EntryId>, j: &Journal) -> TeamBout; // TeamBoutResult::Voted from the closed fight
```

`win_method`: `Votes` to `JudgesVotes`, `ExtraRound` to `ExtraRound`, `FirstTechnical` to `FirstTechnique`, `Warnings` and `PenaltySum` to `OpponentAccumulatedPenalties`, `Disqualification` to `OpponentDisqualified`, `NoShow` to `OpponentNoShow`, `EquipmentNotReplaced` to `OpponentEquipmentNotReplaced`, `CoachNotReplaced` to `OpponentCoachNotReplaced`, `MedicalTimeExceeded` to `OpponentMedicalTimeExceeded`, `CannotContinueOpponentAtFault` to `InjuredByOpponentFault`, `CannotContinueOwnFault` to `OpponentUnableToContinue`, `BothInjuredOnPoints` to `BothInjuredPointsAtStop`, `RefusedOfficials` to `OpponentRefusedMedicalOrders`, `ProtestDecision` to `ProtestDecision`, `MatchScore` to `TeamVotes`, `Operator` to `ManualEntry`. A team win in the extra bout is recorded by `record_team_extra`, so core sets `TeamExtraBout` itself. The scores are the true points of `DerivedResult`, with penalties applied by the rules layer, not raw cells. `TeamTally` comes from `TeamMatchResult`, never from the judge-5 cell.

- [ ] **Step 1: Write the failing tests:** `sparring_attempt_passes_the_core_vote_check` (a derived 3-1 attempt is accepted by `record_attempt`); `penalties_are_in_the_scores`; `tied_period_is_a_tie_attempt`; `tul_pass_has_five_scores`; `gross_error_zeroes_the_whole_team_tul_score`; `team_bout_uses_computed_tally_not_the_cell`; `every_win_by_has_a_method`.
- [ ] **Step 2:** Run `cargo test -p champ-mat bridge`. Expected: FAIL.
- [ ] **Step 3:** Implement. If `check_votes` in core refuses a derived attempt, that is a real conflict between the two crates: stop and report it, and do not bend the numbers to pass.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** — `feat(mat): journal results into bracket attempts`.

### Task 16: Mat session, with a store for its results

**Files:** Create `crates/champ-mat/src/device_slot.rs`, `src/session.rs`; `crates/champ-store/migrations/0003_mat.sql`. Modify `crates/champ-store/src/store.rs`, `migrations.rs`.

**Interfaces:**
- Consumes: `JudgingDevice`, `Emulator`, `ManualDevice`, `JournalWriter`, `journal_file_name`, `Store`, Tasks 14 and 15. `champ-mat` never names `RachokDevice` outside tests: the desktop shell wraps it (Task 20).
- Produces in `champ-store`, schema version 3:

```rust
pub struct OutboxItem { pub id: String, pub at: UnixMillis, pub division: DivisionId, pub bout: BoutKey, pub attempt_seq: u8, pub payload_json: String }
pub struct MatState { pub division: DivisionId, pub bout: BoutKey, pub journal_path: PathBuf, pub on_board: bool }
impl Store {
    /// In one transaction. An item whose id is already stored changes nothing and is not an error.
    pub fn save_bout_result(&mut self, d: &Division, b: &Bracket, item: &OutboxItem) -> Result<(), StoreError>;
    pub fn load_outbox(&self) -> Result<Vec<OutboxItem>, StoreError>;
    pub fn save_mat_state(&mut self, s: Option<&MatState>) -> Result<(), StoreError>;
    pub fn load_mat_state(&self) -> Result<Option<MatState>, StoreError>;
}
```

The outbox id is `{division}-{round or 3rd}-{pair}-{attempt_seq}`, stable across a replay.

- Produces in `champ-mat`:

```rust
pub enum LinkLine { Searching, PortOpenSilent { port: String }, Connected { port: String } }
pub trait HardwareDevice: JudgingDevice + Send { fn link_line(&self) -> LinkLine; }
pub type HardwareFactory = Box<dyn FnMut() -> Box<dyn HardwareDevice> + Send>;
pub enum DeviceChoice { Auto, Hardware, Emulator, Manual }
pub enum DeviceSlot { Hardware(Box<dyn HardwareDevice>), Emulator(Emulator), Manual(ManualDevice) }
pub enum MatCommand {
    SelectDivision(DivisionId), SelectBout { division: DivisionId, key: BoutKey }, ShowOnBoard,
    ConfirmResult { winner: Side, by: WinBy }, UndoResult { confirmed: bool }, ReopenBout { key: BoutKey, confirmed: bool },
    Press(Input), ManualEdit(Edit), RuleTimer { kind: RuleTimerKind, side: Side },
    ChooseTul { pass_no: u8, tul: TulName, selection: TulSelection }, StartTeamMatch { coin_winner: Option<Side>, first_out: Option<Side>, red_absent: u8, blue_absent: u8, absent_penalty: u16 },
    ExtraBoutFighters { red: String, blue: String }, SetStrike { division: DivisionId, entrant: DivisionEntryId, round_no: u16, strike_no: u8, result: StrikeResult },
    SwitchDevice(DeviceChoice), TakeOverManually, SetTime(ClockTime), DismissPrompt(PromptId),
}
#[derive(thiserror::Error)] pub enum MatError { BoutRunning, NotOnBoard, NothingToConfirm, JournalNotWriting, NeedsConfirmation, Store(..), Setup(..), Bracket(..), Edit(..), Device(..) }
pub struct Pumped { pub sounds: Vec<SoundCue>, pub changed: bool }
pub struct MatSession { /* store, journals dir, slot, current bout, Journal, JournalWriter, RuleClock */ }
impl MatSession {
    pub fn open(store: Store, journals: PathBuf, slot: DeviceSlot, hardware: HardwareFactory, now: UnixMillis) -> Result<MatSession, MatError>;
    pub fn handle(&mut self, cmd: MatCommand, now: UnixMillis) -> Result<(), MatError>;
    /// Drains the device; advances emulator or manual ticks; never blocks except for the journal's flush.
    pub fn pump(&mut self, now: UnixMillis) -> Pumped;
}
```

Rules of the session:

- Selecting: the next pending bout of the first unfinished division is selected on open («следующий выбран заранее»). A selected bout has no journal yet.
- `ShowOnBoard`: builds the setup, creates the journal file at `journals/{division}/{journal_file_name}`, records `Setup`, sends `DeviceCommand::SetupBout` if `accepts_setup`, and saves `MatState`. Its failure on the device side is a hint, not an error.
- **Stale board gate.** After `ShowOnBoard`, frames are shown to the operator but not journaled until the first frame with all point cells zero (idle or start of a bout; a traditional idle's `64h` cells count as idle). Until then the operator sees a hint: «На приборе остался прошлый бой: очистите его кнопкой СТОП». Link and sound events are journaled regardless.
- `select` while a bout is `OnBoard` and the timer runs, or has any points: `BoutRunning`. With nothing played the operator may switch. A bout with points needs the bout finished or `UndoResult`.
- `ConfirmResult`: refused with `JournalNotWriting` if the writer has failed. Records `WinnerConfirmed`, writes the attempt through the bridge, and saves with `save_bout_result`. Then it closes the journal and selects the next bout. Repeating it for a bout already decided the same way changes nothing.
- `UndoResult` and `ReopenBout` need `confirmed: true`, or return `NeedsConfirmation`. They record `ResultCancelled`. A `LaterBoutPlayed` error reaches the operator as is.
- `Press` and `ManualEdit` work only with the emulator or manual slot. The hardware slot returns `Device(Unsupported)`.
- Prompts from `derive` are shown; none of them decides anything.

- [ ] **Step 1: Write the failing store tests:** `result_and_outbox_are_one_transaction`, `same_outbox_id_is_a_noop`, `schema_2_file_migrates_to_3`, `mat_state_round_trip`.
- [ ] **Step 2: Write the failing session tests** with a scripted `FakeDevice` queue and `Store::open_in_memory`: `next_bout_is_selected_on_open`, `show_on_board_writes_setup_first`, `stale_board_is_not_the_new_bout`, `select_refused_while_running`, `double_confirm_is_one_result`, `confirm_advances_the_winner_and_selects_next`, `undo_needs_confirmation`, `hardware_refuses_press`, `setup_refused_by_device_is_only_a_hint`, `tie_keeps_the_bout_open_for_the_extra_round`.
- [ ] **Step 3:** Run `cargo test -p champ-store -p champ-mat`. Expected: FAIL.
- [ ] **Step 4:** Implement.
- [ ] **Step 5:** Run. Expected: PASS.
- [ ] **Step 6: Commit** — `feat(mat): session from selection to the saved result`.

### Task 17: Recovery, link loss and power loss

**Files:** Create `crates/champ-mat/src/recovery.rs`. Modify `src/session.rs`.

**Interfaces:**
- Consumes: `Store::load_mat_state`, `bout_journal::{read, ReadReport}`, `JournalWriter::open_append`, `Journal::replay`, `Journal::state_before_restart`, `ManualDevice::take_over`, `DEVICE_APPLIES_RESTORE` through `Capabilities`.
- Produces: `MatSession::open` resumes when `MatState` is present; `OperatorView.banner: Option<Banner>` with `LinkLost`, `DeviceRestarted { last: BoutState }`, `JournalFailed`, `Resumed`.

Rules:

- Crash with the box alive: open the journal, drop a torn tail, go on appending. The next frame is journaled with its diff. Nothing is sent to the box.
- A corrupt journal (a bad record followed by more data) is never overwritten: rename it `*.damaged`, start a new one for the same bout, and show a banner. The bout goes on.
- `Link(Lost)`: journal it and show the banner. The bout stays. `Connected` clears the banner and frames go on.
- `Link(Restarted)`: banner «Прибор перезапустился. Продолжить бой вручную с последнего состояния». `TakeOverManually` swaps the slot for `ManualDevice::take_over(&journal)`. In `Sparring` and `TeamSparring` the operator is then asked to set the time, starting from the last journalled time, and `SetTime` sends `Edit::Timer`. Other modes are not asked. `accepts_restore` is read only through `Capabilities`.
- A failed journal append: the writer refuses from then on. The session reopens with `open_append` on the next pump after 1 s. Until then frames still reach the screens and `ConfirmResult` returns `JournalNotWriting`.

- [ ] **Step 1: Write the failing tests:** `restart_mid_bout_continues_the_journal`, `torn_tail_is_dropped_on_resume`, `corrupt_journal_is_kept_and_bout_goes_on`, `confirm_replayed_after_crash_changes_nothing` (crash between `WinnerConfirmed` and the state save), `link_lost_keeps_the_bout`, `restarted_offers_takeover_and_scores_return`, `time_is_asked_only_in_countdown_modes`, `journal_failure_keeps_the_board_and_blocks_the_result`, `journal_recovers_when_the_disk_returns`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** — `feat(mat): resume after a crash, link loss and power loss`.

### Task 18: Screen data

**Files:** Create `crates/champ-mat/src/views.rs`, `tests/view_json.rs`, `apps/desktop/ui/src/fixtures/*.json`.

**Interfaces:**
- Produces, all `Serialize`, with `#[serde(rename_all = "camelCase")]`:

```rust
pub struct BoardHeader { pub mat: Option<u16>, pub category: String, pub position: Option<BoutPositionView> } // «Полуфинал, бой 1 из 2»; no bout number, no discipline word
pub struct BoardSide { pub name: String, pub club: String, pub cells: Vec<Option<u16>>, pub remarks: u8, pub warnings: u8, pub total: Option<i16> }
#[serde(tag = "screen")]
pub enum BoardView {
    Waiting { tournament: String, next: Option<PairLine> },
    Sparring { header: BoardHeader, time: String, round: RoundLine, paused: bool, in_break: bool, red: BoardSide, blue: BoardSide, votes: Option<Votes>, winner: Option<Side> },
    Tul { header: BoardHeader, team: bool, tul_name: Option<String>, stage: TulStageView, red: BoardSide, blue: BoardSide, votes: Option<Votes>, winner: Option<Side> },
    Traditional { header: BoardHeader, time: String, stage: TraditionalStageView, red: BoardSide, blue: BoardSide, winner: Option<Side> },
    TeamSparring { header: BoardHeader, time: String, fight: u8, paused: bool, in_break: bool, red: BoardSide, blue: BoardSide, tally: TeamTally, fights: Vec<FightLine>, winner: Option<Side> },
    Leaders { header: BoardHeader, rows: Vec<LeaderRow> },
}
pub struct OperatorView {
    pub device: DeviceLine, pub banner: Option<Banner>, pub hints: Vec<Hint>,
    pub divisions: Vec<DivisionRow>, pub selected_division: Option<DivisionDetail>,
    pub bout: Option<BoutPanel>, pub prompts: Vec<PromptView>, pub rule_timers: RuleTimersView, pub primary_action: PrimaryAction,
}
pub struct DivisionDetail { pub id: DivisionId, pub label: String, pub bracket: Option<BracketView>, pub scored: Option<ScoredView> }
pub struct BracketView { pub rounds: Vec<Vec<BracketCell>> }
pub struct BracketCell { pub key: BoutKey, pub number: u32, pub red: Option<String>, pub blue: Option<String>, pub winner: Option<Side>, pub state: CellState } // Waiting, Ready, Selected, OnBoard, Played
impl MatSession { pub fn operator_view(&self) -> OperatorView; pub fn board_view(&self) -> BoardView; }
```

Rules:

- `paused` is true when `flags.extra_timer_running`, or when the main timer is stopped with time left outside a break. The word and the timer of the doctor exist only in `OperatorView.rule_timers`.
- While `extra_timer_running`, the board's `time` stays at the last value seen with that timer off. The frame may carry the second timer's time.
- Sparring cells: judges 1 to 4, `None` for the fifth. Team sparring's `tally` comes from the tracker's held value. The after-fight line shows differences by judges' points, `FightResult::judge_differences`, Red minus Blue. Tul cells show tenths and all five judges.
- Red and blue stay named fields. Only the UI decides left and right.
- `primary_action` is one of `ShowOnBoard`, `ConfirmWinner { winner, by }`, `NextBout`, `SetUpBox { mode, time }`, `None`, per spec 8.2: one main action on a screen.

- [ ] **Step 1: Write the failing tests:** `pause_reason_never_reaches_the_board` (serialize the board view during doctor and equipment: the JSON has no `doctor`, `medical` or `equipment`, and the time is unchanged); `board_has_no_bout_number_or_discipline`; `tally_hold_reaches_the_board`; `team_after_fight_shows_judge_differences`; `sparring_has_four_judges_tul_has_five`; `bracket_cell_red_is_upper`; `bye_cell_is_not_selectable`; `primary_action_follows_the_bout`; `view_json_matches_fixtures` (writes on `UPDATE_FIXTURES=1`, otherwise compares).
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement. Views are pure functions of session state.
- [ ] **Step 4:** Run with `UPDATE_FIXTURES=1`, read the fixtures for invented names only, then run without it. Expected: PASS.
- [ ] **Step 5: Commit** — `feat(mat): operator and board views with UI fixtures`.

### Task 19: Worker, training tournament and whole runs

**Files:** Create `crates/champ-mat/src/runtime.rs`, `src/training.rs`, `tests/training_run.rs`, `tests/replay_to_bracket.rs`.

**Interfaces:**

```rust
pub const PUMP_MS: u64 = 10;
pub const EMIT_MIN_MS: u64 = 50;          // at most 20 view updates a second
pub const COMMAND_TIMEOUT_MS: u64 = 2_000;
pub trait ViewSink: Send { fn operator(&self, v: &OperatorView); fn board(&self, v: &BoardView); fn sound(&self, c: SoundCue); fn panicked(&self, text: &str); }
pub trait Clock: Send { fn now(&self) -> UnixMillis; }
pub type SessionFactory = Box<dyn FnMut() -> Result<MatSession, MatError> + Send>;
pub struct MatHandle { /* command sender, Arc<Mutex<latest views>>, join */ }
impl MatHandle {
    pub fn spawn(factory: SessionFactory, sink: Box<dyn ViewSink>, clock: Box<dyn Clock>) -> MatHandle;
    pub fn command(&self, cmd: MatCommand) -> Result<(), MatError>;   // waits for the reply, at most COMMAND_TIMEOUT_MS
    pub fn operator_view(&self) -> OperatorView;                      // latest; for a window that just loaded
    pub fn board_view(&self) -> BoardView;
}
impl Drop for MatHandle { /* stop, join */ }
pub fn create_training_tournament(path: &Path, lang: Lang, seed: u64) -> Result<Store, MatError>;
```

The worker owns the session. Each loop: commands first, then `pump`. Sounds go to the sink at once. Views go out when changed and `EMIT_MIN_MS` has passed, and the last change is always sent. The pump runs in `catch_unwind(AssertUnwindSafe(..))`. On panic: report, drop the session, build a new one from the factory, which resumes through Task 17; back off 1 s if the factory fails.

Training tournament: invented names and clubs from a constant list in the code, drawn by `champ_core` with the seed: personal sparring 8 entrants, full-light 5, personal tul 6, team tul 4, traditional 4, team sparring 4, power meter 6, special technique 6.

- [ ] **Step 1: Write the failing tests** in `runtime.rs`: `burst_is_coalesced_and_the_last_view_arrives` (a fake device pushes 160 states in 1 s through a slowed journal; every state is journaled, the sink sees at most 21 boards, and the last one equals the last state); `sounds_are_not_coalesced`; `commands_answer_with_their_error`; `worker_panic_restarts_from_recovery`.
- [ ] **Step 2: Write the failing test** `tests/training_run.rs`: `whole_tournament_on_the_emulator`. It plays every bout of every division with deterministic ticks through `MatCommand` only, covering a tie to the extra round, a win by three warnings, a two-tul meeting, a team match with an extra bout and a missing member, and a traditional bout out of time. It asserts every division is finished, places exist, the outbox has one row per recorded attempt, and that killing and reopening the session halfway changes the final result in no way.
- [ ] **Step 3: Write the failing test** `tests/replay_to_bracket.rs`: `recorded_bouts_reach_the_bracket`. The stage 2b fixtures play through `RachokDevice::start_with` with scripted ports into a session and a confirmed result: `03-sparring-4` first technical won by Blue on 0-2-2, `04-tul-2` sums with judge 5 from the journal, `06-team` with votes 2-2-0 and 0-2-2.
- [ ] **Step 4:** Run. Expected: FAIL.
- [ ] **Step 5:** Implement.
- [ ] **Step 6:** Run `cargo test -p champ-mat` and `cargo clippy --workspace --all-targets -- -D warnings`. Expected: PASS.
- [ ] **Step 7: Commit** — `feat(mat): worker thread, training tournament and whole-run tests`.

### Task 20: Desktop shell: commands, two windows, monitors

**Files:** Create `apps/desktop/src-tauri/src/mat.rs`, `src/board_window.rs`. Modify `src/main.rs`, `src/commands.rs`, `src/settings.rs`, `src/paths.rs`, `tauri.conf.json`, `capabilities/default.json`, `Cargo.toml`.

**Interfaces:**
- Commands, each `#[tauri::command(async)]`: `mat_command(cmd: MatCommand) -> Result<(), String>`, `get_operator_view() -> OperatorView`, `get_board_view() -> BoardView`, `list_monitors() -> Vec<MonitorInfo>`, `choose_board_monitor(name: Option<String>)`, `show_board_preview(on: bool)`, `equipment_status() -> EquipmentStatus`, `test_sound(cue: SoundCue)`. Errors pass `sanitize_ui_message`.
- Events: `mat-operator` to `main`, `mat-board` to `board`, `mat-panic` to `main`. Sound goes straight to Task 21's player.
- Settings, with a schema step: `board_monitor: Option<String>`, `animations: bool` default true, `device: DeviceChoice` default `Auto`.
- Pure rule:

```rust
pub struct MonitorInfo { pub name: String, pub primary: bool, pub x: i32, pub y: i32, pub width: u32, pub height: u32 }
pub enum Placement { Hidden, On { name: String } }
/// Chosen monitor if connected; else the first non-primary; else Hidden, or the primary while a preview is on.
pub fn board_placement(monitors: &[MonitorInfo], chosen: Option<&str>, preview: bool) -> Placement;
```

`mat.rs` holds `struct Rachok(RachokDevice)`, which implements `JudgingDevice` by delegation and `HardwareDevice` from `link_status`, and passes the `HardwareFactory` to the session.

The `board` window is declared in `tauri.conf.json`: label `board`, URL `index.html#/board`, `visible: false`, `decorations: false`, `skipTaskbar: true`. A thread polls `available_monitors` every 2 s and applies a placement only when it changes: move, `set_fullscreen(true)`, show; `Hidden` hides. A close request on `board` is prevented, and it hides instead. A close request on `main` while a bout is on the board asks in plain words, with `rfd`, off the main thread. Exit drops `MatHandle` first, so the port is released.

`DeviceChoice::Auto`: hardware when a FTDI port exists or the settings say so; in a training tournament, otherwise the emulator; never the emulator in a real tournament without the setting (spec 6.1).

Startup: the last tournament path from the settings, else the start screen, whose only stage 3 action is «Начать учебный турнир». Stage 4 adds creating and opening tournaments.

- [ ] **Step 1: Write the failing tests** in `board_window.rs`: `board_placement_chosen_wins`, `board_placement_falls_back_to_second_screen`, `board_placement_one_screen_hides`, `board_placement_preview_uses_primary`, `board_placement_tv_returns_to_chosen`. In `settings.rs`: `old_settings_get_new_defaults`. In `mat.rs`: `bad_command_json_is_a_clean_error`.
- [ ] **Step 2:** Run `cargo test -p champtkd-desktop`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run tests, then `npm run tauri dev` in `apps/desktop` and check by hand: the main window opens; with a second monitor connected the board goes there; unplugging it leaves the main window working. Also check `close_asks_while_a_bout_runs` by hand: this one is a manual check, and the commit message says so.
- [ ] **Step 5: Commit** — `feat(desktop): mat commands, board window and monitor watch`.

### Task 21: Sounds

**Files:** Create `apps/desktop/src-tauri/src/sound.rs`, `scripts/make-sounds.mjs`, `apps/desktop/src-tauri/sounds/*.wav`. Modify `Cargo.toml`, `THIRD-PARTY-NOTICES.txt`.

**Interfaces:**

```rust
pub struct SoundPlayer { /* sender to a dedicated thread */ }
impl SoundPlayer {
    /// Never fails: with no output device it logs once and stays silent; `available()` says so.
    pub fn start(overrides_dir: PathBuf) -> SoundPlayer;
    pub fn play(&self, cue: SoundCue);       // SoundCue::Silence does nothing
    pub fn available(&self) -> bool;
}
pub fn sound_file_name(cue: SoundCue) -> &'static str;   // "round-start.wav", ...
```

`rodio` with `default-features = false, features = ["wav"]`, latest release at implementation time. Bundled sounds are `include_bytes!`. A file with the same name in `%APPDATA%\ChampTKD\sounds` wins, and a file that does not decode falls back to the bundled one (spec 7). A new cue cuts the one playing, as the device's own buzzer events are short. `make-sounds.mjs` synthesizes each cue as a 16-bit 22 kHz mono WAV from tones: own work, Apache-2.0, none from the old program.

- [ ] **Step 1: Write the failing tests:** `every_cue_has_a_bundled_file`, `every_bundled_wav_decodes`, `bad_override_falls_back`, `silence_plays_nothing`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement, generate the files and regenerate the notices.
- [ ] **Step 4:** Run `cargo test -p champtkd-desktop`, `cargo deny check licenses`, and `cargo check -p champtkd-desktop --target i686-pc-windows-msvc`. Expected: PASS.
- [ ] **Step 5: Commit** — `feat(desktop): own sounds played from the worker side`.

### Task 22: UI foundation

**Files:** Create `apps/desktop/ui/src/lib/view.ts`, `lib/useView.ts`, `lib/fixtures.test.ts`. Modify `App.tsx`, `api.ts`, `locales/*`.

**Interfaces:** `view.ts` holds TypeScript types for every view in Task 18, hand-written. `useOperatorView()` and `useBoardView()` subscribe to the event first, then fetch the current view, and ignore a fetch that returns after a newer event. `sendCommand(cmd: MatCommand): Promise<void>`. Routes by `window.location.hash`, with no router library: `#/board`, `#/equipment`, default operator.

- [ ] **Step 1: Write the failing tests:** `fixtures.test.ts` loads every fixture from Task 18 and assigns it to its type (typecheck is the test), with a runtime check of the `screen` tags; `board_view_after_reload_is_current` (a mocked event arriving during the fetch wins); `unknown_hash_opens_the_operator`.
- [ ] **Step 2:** Run `npm test`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `npm test`, `npm run typecheck`, `npm run lint`. Expected: PASS.
- [ ] **Step 5: Commit** — `feat(ui): views, subscription and routes`.

### Task 23: Scoreboard: sparring, team and waiting

**Files:** Create `apps/desktop/ui/src/board/Board.tsx`, `SparringBoard.tsx`, `TeamBoard.tsx`, `WaitingBoard.tsx`, `fitFont.ts`, `board.css`, tests.

Design: `docs/design/BoardSparring.dc.html` is approved: three columns, a row per judge, totals below, blue left and red right for spectators. Its markup is the reference for layout and colours; its animation shows the bout-change and win motion. Fonts: bundled or system, no web font. Spec section 7 decides the rest: the position line, no discipline word, «ПАУЗА» only.

**Interfaces:** `fitFont(text: string, boxWidth: number, maxPx: number, minPx: number, measure: (t: string, px: number) => number): number`. Layout scales with the viewport (`vw`, `vh`, `clamp`), checked at 1280×720 and 1920×1080. Readable at 20 to 30 metres: the time and totals are the largest things on the screen.

- [ ] **Step 1: Write the failing tests** from the fixtures: `blue_is_left_red_is_right` (DOM order), `sparring_shows_four_judge_rows`, `paused_says_only_pause`, `position_line_has_no_bout_number`, `winner_is_marked`, `team_shows_tally_and_differences`, `waiting_shows_next_pair`, `fit_font_shrinks_a_40_char_name`, `fit_font_keeps_a_short_name_at_max`, `fit_font_never_goes_below_min`, `animations_off_adds_no_motion_class`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement. Motion only on bout change and win, a soft highlight on a changed cell, and a calm last-seconds timer.
- [ ] **Step 4:** Run tests and lint. Open the board in `npm run dev` at both sizes, screenshot it, and compare with the design board.
- [ ] **Step 5: Commit** — `feat(ui): sparring, team and waiting boards`.

### Task 24: Scoreboard: tul, team tul, traditional and leaders

**Files:** Create `apps/desktop/ui/src/board/TulBoard.tsx`, `TraditionalBoard.tsx`, `LeadersBoard.tsx`, tests.

Design: `docs/design/TulDraw.dc.html` for the tul name on the board. Fields are no fewer than the old screens (`docs/legacy/02-tablo-protocol.md`, samples in `docs/legacy/tablo-sample-tul.xml`).

- [ ] **Step 1: Write the failing tests:** `tul_shows_five_judges_in_tenths` (100 reads 10.0), `two_tuls_show_the_sum`, `tie_break_tul_counts_alone`, `tul_stage_is_shown_in_words`, `traditional_runs_up_to_0_75`, `one_side_out_of_time_shows_zero`, `both_out_is_a_tie`, `team_tul_shows_the_round`, `leaders_are_sorted_and_update`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run tests and lint. Compare with the sample screens.
- [ ] **Step 5: Commit** — `feat(ui): tul, traditional and leaders boards`.

### Task 25: Operator screen: categories and bracket

**Files:** Create `apps/desktop/ui/src/operator/OperatorScreen.tsx`, `DivisionList.tsx`, `Bracket.tsx`, `operator.css`, tests.

Design: spec 8.7, in the old format as approved. Left, the mat's categories with state. Centre, the bracket of the selected one. Right, the small board and actions. The design artifact is the authority: by the owner's word, the Figma frames are almost the same but not fully, and the artifact is newer. It has no board of this screen yet, so before this task an `Operator` board is added to the design project in the artifact's style, with its bracket from `docs/design/Secretary.dc.html`, published for the owner, and copied to `docs/design/`. The work does not stop for the answer; corrections come back as changes. Figma (file `eYY2f63wX8N0jf9p5njHIr`, nodes `16:22`, `16:196`, `16:379`, `18:22`, `18:204`, `18:386`, `18:677`, `20:38`, `21:22`) is only a secondary reference, and only if its call limit allows. In stage 3 the mat's categories are all those in the tournament file, in `seq` order, since stage 4 adds placing.

Bracket: red on top, cells with number, name and region, Roman numerals for places as in the old program; horizontal and vertical scroll for large brackets, and the current bout scrolled into view. A click on a `Ready` cell sends `SelectBout`. A click on a `Played` cell opens its details.

- [ ] **Step 1: Write the failing tests:** `red_is_on_top_of_every_pair`, `click_on_ready_selects`, `click_on_waiting_does_nothing`, `bye_has_no_cell_action`, `played_opens_details`, `selected_and_on_board_are_marked`, `sixty_four_entrants_render` (under a render-time budget of 100 ms in the test environment), `division_list_shows_states`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run tests and lint.
- [ ] **Step 5: Commit** — `feat(ui): operator categories and bracket`.

### Task 26: Operator screen: running a bout

**Files:** Create `apps/desktop/ui/src/operator/BoutPanel.tsx`, `MiniBoard.tsx`, `Banner.tsx`, `PromptList.tsx`, `RuleTimers.tsx`, `useHotkeys.ts`, tests.

The mini board is the same picture as the hall's, with sides for the judges' side: **red left**. Primary action: one large button per `primaryAction`. «Вывести на табло», «Подтвердить победителя» showing the name and the method. A warning prompt never hides the button; it sits above it and the operator decides. Three warnings: the `DisqualifyNow` prompt, and the chair's decision is entered by the operator. Setup hint: when the device did not take the setup, «Поставьте на приборе: туль, 717», then checked by the frames.

Rule timers: medical and equipment per athlete, with their limits (3 minutes for medical per athlete per bout). Banners: big, plain words, per Task 17: link lost, device restarted with «Продолжить вручную», journal failed.

Hot keys, each shown on its button: `F4` opens the selected category's bracket, as in the old program; `Enter` is the primary action, only when no field or dialog has focus; `Ctrl+Z` undoes the last result, with a confirmation; `Esc` closes a dialog. Held keys repeat nothing: `event.repeat` is ignored.

- [ ] **Step 1: Write the failing tests:** `operator_red_is_left`, `primary_button_matches_action`, `held_enter_sends_one_command`, `enter_in_a_field_does_nothing`, `confirm_shows_name_and_method`, `differs_prompt_shows_both_votes_and_leaves_the_choice`, `three_warnings_prompt_shows`, `link_lost_banner_keeps_the_bout_visible`, `restart_banner_offers_takeover`, `time_dialog_starts_from_last_time`, `doctor_timer_is_visible_here`, `undo_asks_first`, `setup_hint_names_the_mode`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run tests and lint.
- [ ] **Step 5: Commit** — `feat(ui): running a bout from the operator screen`.

### Task 27: Tul draw, team match and scored events

**Files:** Create `apps/desktop/ui/src/operator/TulPicker.tsx`, `TeamMatchPanel.tsx`, `ScoredPanel.tsx`, tests.

- Tul: `tuls_for` and `plan_tul` give the choices. The picker is `docs/design/TulDraw.dc.html`: a draw or a manual choice, and the name goes to the board and into `TulChosen`. Traditional has no tul name. Red performs first.
- Team match: `StartTeamMatch` with the coin and the first side out, absent members with the penalty on top (default 5, from `DEFAULT_MISSING_MEMBER_PENALTY`), one member may fight again; the list of fights with the running tally; `ExtraBoutFighters` when due; the fight's result from `derive_team_match`.
- Scored events: the entry table per strike, re-round when `required_rerounds` says so, and a button that puts `Leaders` on the board. Time is not counted, per the owner's word: a later change.

- [ ] **Step 1: Write the failing tests:** `drawn_tul_reaches_the_board`, `manual_tul_is_recorded`, `traditional_asks_no_tul`, `absent_member_adds_the_penalty`, `more_than_two_absent_is_refused`, `extra_bout_asks_for_fighters`, `tally_runs_through_fights`, `strike_entry_updates_leaders`, `reround_is_offered`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement. Add any missing `MatCommand` to Task 16's enum with its session test.
- [ ] **Step 4:** Run `npm test`, `cargo test -p champ-mat`.
- [ ] **Step 5: Commit** — `feat(ui): tul choice, team match and scored events`.

### Task 28: On-screen handsets and manual mode

**Files:** Create `apps/desktop/ui/src/operator/EmulatorPanel.tsx`, `ManualPanel.tsx`, tests.

Spec 6.1: off and hidden unless the mat's setting is on; on by itself in a training tournament. The emulator panel has five handsets (four in sparring by default) and the timekeeper's console: Start, Stop, Pause, tech, equipment, doctor, F1 to F4, + and − per side. Manual: the same buttons plus typed cells and time through `Edit`, and it shows refused edits in words (`TimerIsTheStage` and so on). A clear strip reads «Учебный режим» or «Ручной режим», so nobody takes either for the real box.

- [ ] **Step 1: Write the failing tests:** `panel_hidden_on_real_tournament`, `panel_on_in_training`, `press_sends_input`, `strip_names_the_mode`, `manual_edit_refusal_is_in_words`, `tul_buttons_only_in_tul_modes`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run tests and lint. Then play one sparring bout in `npm run tauri dev` with the emulator, from selection to the next bout, on both screens.
- [ ] **Step 5: Commit** — `feat(ui): on-screen handsets and manual mode`.

### Task 29: Equipment check

**Files:** Create `apps/desktop/ui/src/equipment/EquipmentScreen.tsx`, tests. Modify `crates/champ-rachok/src/serial.rs`, `apps/desktop/src-tauri/src/mat.rs`.

**Interfaces:**

```rust
// champ-rachok::serial
/// Pure: does this pnputil output list a connected FTDI device (VID_0403)?
pub fn pnputil_lists_ftdi(output: &str) -> bool;
/// Runs `pnputil /enum-devices /connected` with no console window. False if it cannot run.
pub fn ftdi_connected_without_port() -> bool;
pub struct EquipmentStatus { pub link: LinkStatusView, pub driver_missing: bool, pub sound: bool, pub monitors: Vec<MonitorInfo>, pub board_on: Option<String>, pub port_override: Option<String> }
```

Screen (spec 6.2), in words a 40+ operator reads at once: «Прибор найден» / «порт найден, прибор молчит: нажмите кнопку Ф на приборе» / «нет драйвера» / «не подключён». Per-judge lamps light from the last frames' changes, as far as the box tells. Sound test. Board test: choose a monitor, show a test picture, «Показать табло в окне» for one screen. A simulated handset press goes through the program to the board and never into the score; it is off during a bout. Manual port choice hidden under «Дополнительно».

- [ ] **Step 1: Write the failing tests:** in Rust `pnputil_finds_ftdi`, `pnputil_ignores_other_devices`, `pnputil_works_on_russian_output`, `simulated_press_never_reaches_the_journal`. In UI `each_link_state_has_its_own_words`, `driver_missing_is_not_not_connected`, `lamp_lights_on_a_judges_change`, `simulation_off_during_a_bout`, `port_choice_is_under_more`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test --workspace`, `npm test`.
- [ ] **Step 5: Commit** — `feat(equipment): equipment check screen`.

### Task 30: Printing, call sheet and bout journal

**Files:** Create `apps/desktop/ui/src/print/PrintBracket.tsx`, `CallSheet.tsx`, `print.css`, `apps/desktop/ui/src/operator/BoutJournal.tsx`, tests. Modify `crates/champ-mat/src/views.rs`.

**Interfaces:** `MatSession::call_sheet(&self) -> CallSheetView` (next pairs with bout, round, red, blue, colour and kit, winner column, notes column, per `docs/design/CallSheet.dc.html`); `MatSession::bout_protocol(division, key) -> Protocol` reads the journal and `Journal::protocol`. Printing is `window.print()` with `@media print`.

- [ ] **Step 1: Write the failing tests:** `call_sheet_lists_next_pairs_in_order`, `call_sheet_marks_winners_and_who_advanced`, `print_keeps_red_on_top`, `protocol_shows_who_when_how_much` (from a journal with two changes), `protocol_of_a_damaged_journal_says_so`.
- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run tests and lint. Print a 16-person bracket to PDF and read it.
- [ ] **Step 5: Commit** — `feat(ui): print bracket and call sheet, bout journal`.

### Task 13: Hardware checks [needs the owner and the device]

Stage 2b plan Task 13, as written, with `rachok_monitor`. By the owner's decision this runs at the very end, after Task 30 and right before Task 31, in one sitting with the box and the handsets. Nothing before it waits for it: every check has a working default in `guesses.rs`. Results may change `DEVICE_APPLIES_RESTORE` and `DEVICE_SETUP_SETS_MODE_AND_TIME`, which Tasks 17 and 26 read through `Capabilities` and the setup hint, so those two need no code change beyond the constants. A check that shows the recordings misled the tracker is a bug to fix here, with a new fixture and golden test.

Add one run to its list: the frames while the doctor and equipment timers run, to confirm which time the frame carries. Until then Task 18's rule stands and its test uses a constructed frame.

### Task 31: Milestone: a real bout [needs the owner and the device]

**Files:** Modify `docs/legacy/10-rachok-capture.md` with the results, `README.md` with how to run a mat.

Nothing here runs in CI. Use the training tournament: invented names only. Note every problem as an issue or a fix, and repeat the failed item.

- [ ] **Sparring on the real box.** Select the bout, show it on the board, 4 handsets, two rounds: scores, votes, breaks, sounds, the winner confirmed, the next bout selected. On the TV, stand 20 to 30 metres away and read it.
- [ ] **Latency.** Film a handset and the board together. Target: under 100 ms from line to event (`rachok_monitor`), and clearly faster than the old program's 1 to 4 s with the board in the picture. Record the number.
- [ ] **Fast presses.** Tul with fast repeats from all five handsets: no frame lost in the journal, no lag that grows.
- [ ] **Other kinds.** One bout each: tul with two tuls, team tul, traditional with one side out of time, team sparring with a missing member, extra round into first technical, three warnings.
- [ ] **Failures.** Pull the USB in a round, plug it back. Kill the program in a round and start it. Power the box off in a round: scores return, time asked, finish by hand. Pull the TV's HDMI and plug it in. Doctor timer: the board says only «ПАУЗА».
- [ ] **Weak laptop.** If one is available: 4 GB, HDD, 32-bit Windows 10. A whole bout on the x86 installer, watching CPU, memory and animation smoothness.
- [ ] **Commit** — `docs: results of the first real bout`.

---

## Open items

**For the owner**

1. Look at the `Operator` board when it is published before Task 25.
2. The hardware runs at the very end: Task 13 and Task 31.

**Deferred on purpose**

- Time for strength and special technique: the owner's word, later.
- Sending forms and LDJ, batch corrections, placing on mats, the day plan: stage 4 (spec 8а).
- Read-only phone view for judges at the participants: later (spec 8а.6).
- The WebView2 failure dialog gap from stage 0: stage 7, with the installer.
- Automatic backups of the tournament file (spec 4.4): stage 4, where the secretary's steps give the moments to take them. Until then the journals and SQLite's WAL carry the mat.
- Board theme and logo (spec 7), an optional setting: stage 7.

## Done when

- All of Part A's "Done when" holds, except the hardware list.
- `cargo test --workspace`, clippy, fmt, `cargo deny check licenses`, and all UI checks pass locally and in CI; `cargo check` passes for both Windows targets; `THIRD-PARTY-NOTICES.txt` lists `serialport` and `rodio`.
- `whole_tournament_on_the_emulator` and `recorded_bouts_reach_the_bracket` pass.
- Every line of "Review Focus" has its named test passing, or the named manual check done.
- `grep -rn "champ_rachok\|serialport\|tauri" crates/champ-mat/src` shows nothing. `champ-rachok` appears only under `dev-dependencies` of `champ-mat`, and the desktop shell builds the `RachokDevice`.
- Board fixtures contain no doctor or equipment words and no bout number.
- Task 31 is signed off by the owner: this is the milestone of stage 3, and the stage is not finished without it.
