//! One mat's work: the bout selected, the bout on the board and its journal, the device's frames,
//! and the confirmed result written into the bracket with its outbox row.

use std::path::{Path, PathBuf};

use champ_bout::{
    BoutSetup, BoutState, ClockTime, DeviceCommand, DeviceError, DeviceEvent, Edit, EditError,
    Emulator, IgnoreReason, Input, Journal, JournalRecord, JudgingDevice, ManualAction,
    ManualDevice, Mode, OperatorAction, Outcome, Prompt, RemarkDeduction, RuleClock, RuleTimerKind,
    SetupDifference, Side, SoundCue, Ticks, TulMeeting, UnixMillis, WinBy, ROUND_PRESETS,
    TEAM_EXTRA_BOUT_ROUND, TUL_START_TENTHS,
};
use champ_core::{
    Attempt, BoutKey, Bracket, BracketError, Division, DivisionEntryId, DivisionId, EntryId,
    FlRemarkDeduction, Participant, RevertCause, StrikeResult, TeamBout, TeamExtraBout,
    TeamMatchStatus, TulMeetingStatus, TulName, TulPass, TulSelection, WinMethod,
};
use champ_store::bout_journal::{self, journal_file_name, JournalWriter};
use champ_store::{MatState, OutboxItem, Store, StoreError};
use serde::{Deserialize, Serialize};

use crate::bridge::{self, BridgeError};
use crate::device_slot::{DeviceChoice, DeviceSlot, HardwareFactory};
use crate::{bout_setup, Lang, Roster, SetupMapError};

const MILLIS_PER_TICK: i64 = 10;
const MILLIS_PER_SECOND: i64 = 1_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MatCommand {
    SelectDivision(DivisionId),
    SelectBout {
        division: DivisionId,
        key: BoutKey,
    },
    ShowOnBoard,
    ConfirmResult {
        winner: Side,
        by: WinBy,
    },
    UndoResult {
        confirmed: bool,
    },
    ReopenBout {
        key: BoutKey,
        confirmed: bool,
    },
    Press(Input),
    ManualEdit(Edit),
    RuleTimer {
        kind: RuleTimerKind,
        side: Side,
    },
    ChooseTul {
        pass_no: u8,
        tul: TulName,
        selection: TulSelection,
    },
    /// On the selected bout, before `ShowOnBoard`: the setup sent to the box carries the absent
    /// members. A match not started by then starts at the confirmation with the setup's values.
    StartTeamMatch {
        coin_winner: Option<Side>,
        first_out: Option<Side>,
        red_absent: u8,
        blue_absent: u8,
        absent_penalty: u16,
    },
    ExtraBoutFighters {
        red: String,
        blue: String,
    },
    SetStrike {
        division: DivisionId,
        entrant: DivisionEntryId,
        round_no: u16,
        strike_no: u8,
        result: StrikeResult,
    },
    SwitchDevice(DeviceChoice),
    TakeOverManually,
    SetTime(ClockTime),
    DismissPrompt(PromptId),
}

#[derive(Debug, thiserror::Error)]
pub enum MatError {
    #[error("a bout is in progress on the board: confirm its result or cancel it first")]
    BoutRunning,
    #[error("no bout is on the board")]
    NotOnBoard,
    #[error("no bout is selected")]
    NothingSelected,
    #[error("there is no result to confirm or cancel")]
    NothingToConfirm,
    #[error("the bout's journal is not being written, so its result cannot be saved")]
    JournalNotWriting,
    #[error("this needs the operator's confirmation")]
    NeedsConfirmation,
    #[error("the fighters of the extra bout are not named")]
    ExtraFightersMissing,
    #[error("{0} is not a member of the team")]
    UnknownFighter(String),
    #[error("the rule timer did not start: {0:?}")]
    RuleTimer(IgnoreReason),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Setup(#[from] SetupMapError),
    #[error(transparent)]
    Bracket(#[from] BracketError),
    #[error(transparent)]
    Edit(#[from] EditError),
    #[error(transparent)]
    Device(#[from] DeviceError),
    #[error(transparent)]
    Bridge(#[from] BridgeError),
    #[error("bout journal: {0}")]
    Journal(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PromptId(pub u32);

/// A prompt of the rules layer as the operator sees it. It never decides anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownPrompt {
    pub id: PromptId,
    pub prompt: Prompt,
}

/// What the operator is told beside the bout; none of it stops the work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Hint {
    /// «На приборе остался прошлый бой: очистите его кнопкой СТОП».
    StaleBoard,
    /// The device did not take the setup; `BoutInProgress` from the box is one of these.
    SetupNotSent(DeviceError),
    /// The idle box is set up otherwise than the bout: set it up by hand.
    SetUpTheBox(Vec<SetupDifference>),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pumped {
    pub sounds: Vec<SoundCue>,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ChosenTul {
    pass_no: u8,
    tul: TulName,
    selection: TulSelection,
}

/// The bout on the board, with its journal.
struct OnBoard {
    division: DivisionId,
    key: BoutKey,
    setup: BoutSetup,
    path: PathBuf,
    started: UnixMillis,
    journal: Journal,
    /// `None` once a write failed or the file could not be made: results are not saved.
    writer: Option<JournalWriter>,
    /// Frames are journaled only after the first idle frame: what the box showed before is the
    /// last bout's.
    gate_open: bool,
    extra_fighters: Option<(String, String)>,
}

impl OnBoard {
    fn write(&mut self, record: JournalRecord) {
        if let Some(writer) = &mut self.writer {
            if writer.append(&record).is_err() {
                self.writer = None;
            }
        }
    }

    fn record_operator(&mut self, at: UnixMillis, action: OperatorAction) {
        let record = self.journal.record_operator(at, action).clone();
        self.write(record);
    }

    /// Timer running, anything on the cards, or a tul tie not yet resolved.
    fn played(&self) -> bool {
        let Some(state) = self.journal.last_state() else {
            return false;
        };
        state.flags.main_timer_running
            || !board_idle(state)
            || self
                .journal
                .derived_tul()
                .is_some_and(|m| m.another_tul_due)
    }
}

/// The last result confirmed, for a repeated confirmation and for its undo.
struct Confirmed {
    division: DivisionId,
    key: BoutKey,
    winner: Side,
    by: WinBy,
    path: PathBuf,
    /// The bout's attempts above this number are this result's.
    base: u8,
}

struct Selected {
    division: DivisionId,
    key: Option<BoutKey>,
}

pub struct MatSession {
    store: Store,
    journals: PathBuf,
    slot: DeviceSlot,
    hardware: HardwareFactory,
    lang: Lang,
    deduction: RemarkDeduction,
    absent_penalty: u16,
    /// Time zero of the emulator's and manual entry's ticks.
    epoch: UnixMillis,
    selected: Option<Selected>,
    chosen_tuls: Vec<ChosenTul>,
    board: Option<OnBoard>,
    last_confirmed: Option<Confirmed>,
    frame: Option<BoutState>,
    hints: Vec<Hint>,
    prompts: Vec<ShownPrompt>,
    dismissed: Vec<Prompt>,
    next_prompt: u32,
    rule_clock: RuleClock,
    rule_second_at: Option<UnixMillis>,
}

impl MatSession {
    /// Selects the next pending bout of the first unfinished division («следующий выбран
    /// заранее»). The emulator in `slot` is used as it is: power it on before.
    pub fn open(
        store: Store,
        journals: PathBuf,
        slot: DeviceSlot,
        hardware: HardwareFactory,
        now: UnixMillis,
    ) -> Result<MatSession, MatError> {
        let (deduction, absent_penalty) = match store.load_settings() {
            Ok(s) => (
                match s.fl_remark_deduction {
                    FlRemarkDeduction::EachTime => RemarkDeduction::EachTime,
                    FlRemarkDeduction::Once => RemarkDeduction::Once,
                },
                s.team_absent_penalty,
            ),
            Err(StoreError::NotFound(_)) => (
                RemarkDeduction::default(),
                champ_core::DEFAULT_TEAM_ABSENT_PENALTY,
            ),
            Err(e) => return Err(e.into()),
        };
        let mut session = MatSession {
            store,
            journals,
            slot,
            hardware,
            lang: Lang::Ru,
            deduction,
            absent_penalty,
            epoch: now,
            selected: None,
            chosen_tuls: Vec::new(),
            board: None,
            last_confirmed: None,
            frame: None,
            hints: Vec::new(),
            prompts: Vec::new(),
            dismissed: Vec::new(),
            next_prompt: 1,
            rule_clock: RuleClock::new(),
            rule_second_at: None,
        };
        session.select_next()?;
        Ok(session)
    }

    // ---- what the screens read ----

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The selected bout: on the board or not.
    pub fn selected(&self) -> Option<(DivisionId, Option<BoutKey>)> {
        self.selected.as_ref().map(|s| (s.division, s.key))
    }

    pub fn on_board(&self) -> Option<(DivisionId, BoutKey)> {
        self.board.as_ref().map(|b| (b.division, b.key))
    }

    pub fn journal(&self) -> Option<&Journal> {
        self.board.as_ref().map(|b| &b.journal)
    }

    pub fn journal_path(&self) -> Option<&Path> {
        self.board.as_ref().map(|b| b.path.as_path())
    }

    /// False when the bout on the board cannot have its result saved.
    pub fn journal_writing(&self) -> bool {
        self.board.as_ref().is_none_or(|b| b.writer.is_some())
    }

    /// The last frame the device sent, journaled or not.
    pub fn frame(&self) -> Option<&BoutState> {
        self.frame.as_ref()
    }

    pub fn hints(&self) -> &[Hint] {
        &self.hints
    }

    pub fn prompts(&self) -> &[ShownPrompt] {
        &self.prompts
    }

    pub fn rule_clock(&self) -> &RuleClock {
        &self.rule_clock
    }

    pub fn device(&self) -> &DeviceSlot {
        &self.slot
    }

    // ---- commands ----

    pub fn handle(&mut self, cmd: MatCommand, now: UnixMillis) -> Result<(), MatError> {
        match cmd {
            MatCommand::SelectDivision(division) => {
                let key = self.next_bout_of(division)?;
                self.select(division, key)
            }
            MatCommand::SelectBout { division, key } => self.select(division, Some(key)),
            MatCommand::ShowOnBoard => self.show_on_board(now),
            MatCommand::ConfirmResult { winner, by } => self.confirm(winner, by, now),
            MatCommand::UndoResult { confirmed } => {
                if !confirmed {
                    return Err(MatError::NeedsConfirmation);
                }
                self.undo(now)
            }
            MatCommand::ReopenBout { key, confirmed } => {
                if !confirmed {
                    return Err(MatError::NeedsConfirmation);
                }
                self.reopen(key, now)
            }
            MatCommand::Press(input) => {
                let at = self.ticks(now);
                self.slot.press(input, at)?;
                Ok(())
            }
            MatCommand::ManualEdit(edit) => self.edit(edit, now),
            MatCommand::SetTime(time) => self.edit(Edit::Timer(time), now),
            MatCommand::RuleTimer { kind, side } => {
                self.rule_clock
                    .start(kind, side)
                    .map_err(MatError::RuleTimer)?;
                self.rule_second_at = Some(now);
                Ok(())
            }
            MatCommand::ChooseTul {
                pass_no,
                tul,
                selection,
            } => {
                if let Some(board) = &mut self.board {
                    board.record_operator(
                        now,
                        OperatorAction::TulChosen {
                            number: pass_no,
                            name: tul.0.clone(),
                        },
                    );
                }
                self.chosen_tuls.retain(|t| t.pass_no != pass_no);
                self.chosen_tuls.push(ChosenTul {
                    pass_no,
                    tul,
                    selection,
                });
                Ok(())
            }
            MatCommand::StartTeamMatch {
                coin_winner,
                first_out,
                red_absent,
                blue_absent,
                absent_penalty,
            } => {
                let (division, key) = self.selected_bout()?;
                let (d, mut b) = self.load_bracket(division)?;
                b.start_team_match(
                    key,
                    coin_winner.map(bridge::core_side),
                    first_out.map(bridge::core_side),
                    red_absent,
                    blue_absent,
                    absent_penalty,
                )?;
                self.store.save_division(&d, Some(&b), None)?;
                Ok(())
            }
            MatCommand::ExtraBoutFighters { red, blue } => {
                let board = self.board.as_mut().ok_or(MatError::NotOnBoard)?;
                board.record_operator(
                    now,
                    OperatorAction::ExtraBoutFighters {
                        red: red.clone(),
                        blue: blue.clone(),
                    },
                );
                board.extra_fighters = Some((red, blue));
                Ok(())
            }
            MatCommand::SetStrike {
                division,
                entrant,
                round_no,
                strike_no,
                result,
            } => {
                self.store
                    .set_strike(division, entrant, round_no, strike_no, result)?;
                Ok(())
            }
            MatCommand::SwitchDevice(choice) => self.switch_device(choice, now),
            MatCommand::TakeOverManually => self.take_over(now),
            MatCommand::DismissPrompt(id) => {
                if let Some(at) = self.prompts.iter().position(|p| p.id == id) {
                    let shown = self.prompts.remove(at);
                    self.dismissed.push(shown.prompt);
                }
                Ok(())
            }
        }
    }

    /// Drains the device; advances the emulator's or manual entry's clock and the rule timer;
    /// never blocks except for the journal's flush.
    pub fn pump(&mut self, now: UnixMillis) -> Pumped {
        let mut pumped = Pumped::default();
        let at = self.ticks(now);
        self.slot.advance(at);
        while let Some(started) = self.rule_second_at {
            if self.rule_clock.active().is_none() {
                self.rule_second_at = None;
                break;
            }
            if now.0 - started.0 < MILLIS_PER_SECOND {
                break;
            }
            self.rule_clock.on_second();
            self.rule_second_at = Some(UnixMillis(started.0 + MILLIS_PER_SECOND));
            pumped.changed = true;
        }
        while let Some(event) = self.slot.device().poll() {
            pumped.changed = true;
            match event {
                DeviceEvent::State(state) => self.on_frame(state, now),
                DeviceEvent::Sound(cue) => {
                    pumped.sounds.push(cue);
                    if let Some(board) = &mut self.board {
                        let record = board.journal.record_sound(now, cue).clone();
                        board.write(record);
                    }
                }
                DeviceEvent::Link(link) => {
                    if let Some(board) = &mut self.board {
                        let record = board.journal.record_link(now, link).clone();
                        board.write(record);
                    }
                }
                DeviceEvent::Raw(raw) => {
                    if let Some(board) = &mut self.board {
                        let record = board.journal.record_device_raw(now, raw).clone();
                        board.write(record);
                    }
                }
            }
        }
        if pumped.changed {
            self.refresh_prompts();
        }
        pumped
    }

    // ---- selection ----

    fn ticks(&self, now: UnixMillis) -> Ticks {
        Ticks(u64::try_from((now.0 - self.epoch.0) / MILLIS_PER_TICK).unwrap_or(0))
    }

    fn load_bracket(&self, division: DivisionId) -> Result<(Division, Bracket), MatError> {
        let (d, b, _) = self.store.load_division(division)?;
        let b =
            b.ok_or_else(|| StoreError::NotFound(format!("bracket of division {}", division.0)))?;
        Ok((d, b))
    }

    fn selected_bout(&self) -> Result<(DivisionId, BoutKey), MatError> {
        match &self.selected {
            Some(Selected {
                division,
                key: Some(key),
            }) => Ok((*division, *key)),
            _ => Err(MatError::NothingSelected),
        }
    }

    /// The pending bout with the lowest number; `None` for a division with none or no bracket.
    fn next_bout_of(&self, division: DivisionId) -> Result<Option<BoutKey>, MatError> {
        let (_, b, _) = self.store.load_division(division)?;
        Ok(b.and_then(|b| {
            b.pending_bouts()
                .into_iter()
                .min_by_key(|&key| b.bout(key).map_or(u32::MAX, |bout| bout.number))
        }))
    }

    /// The first division by its order that has a bout to play; nothing when all are finished.
    fn select_next(&mut self) -> Result<(), MatError> {
        let mut divisions = Vec::new();
        for id in self.store.list_divisions()? {
            let (d, _, _) = self.store.load_division(id)?;
            divisions.push((d.seq, id));
        }
        divisions.sort();
        for (_, id) in divisions {
            if let Some(key) = self.next_bout_of(id)? {
                self.set_selected(id, Some(key));
                return Ok(());
            }
        }
        self.selected = None;
        self.chosen_tuls.clear();
        Ok(())
    }

    fn set_selected(&mut self, division: DivisionId, key: Option<BoutKey>) {
        let same = self
            .selected
            .as_ref()
            .is_some_and(|s| s.division == division && s.key == key);
        if !same {
            self.chosen_tuls.clear();
        }
        self.selected = Some(Selected { division, key });
    }

    /// Takes the bout off the board unless something was played on it.
    fn leave_board(&mut self) -> Result<(), MatError> {
        if self.board.as_ref().is_some_and(OnBoard::played) {
            return Err(MatError::BoutRunning);
        }
        self.drop_board()
    }

    /// Closes the bout's journal and forgets what was shown with it.
    fn drop_board(&mut self) -> Result<(), MatError> {
        if self.board.take().is_some() {
            self.store.save_mat_state(None)?;
        }
        self.hints.clear();
        self.prompts.clear();
        self.dismissed.clear();
        Ok(())
    }

    fn select(&mut self, division: DivisionId, key: Option<BoutKey>) -> Result<(), MatError> {
        if let (Some(board), Some(key)) = (&self.board, key) {
            if board.division == division && board.key == key {
                return Ok(());
            }
        }
        self.leave_board()?;
        self.set_selected(division, key);
        Ok(())
    }

    // ---- the board ----

    fn build_setup(&self, division: DivisionId, key: BoutKey) -> Result<BoutSetup, MatError> {
        let (d, b) = self.load_bracket(division)?;
        let roster = Roster::build(
            &d,
            &self.store.load_entries()?,
            &self.store.load_teams()?,
            &self.store.load_delegations()?,
        );
        let mut setup = bout_setup(&d, &b, key, &roster, self.lang)?;
        setup.remark_deduction = self.deduction;
        if setup.mode == Mode::TeamSparring {
            let team = b.bout(key)?.team.as_ref();
            let penalty = team.map_or(self.absent_penalty, |t| t.absent_penalty);
            setup.team.missing_member_penalty = u8::try_from(penalty).unwrap_or(u8::MAX);
            setup.team.red_missing = team.map_or(0, |t| t.red_absent);
            setup.team.blue_missing = team.map_or(0, |t| t.blue_absent);
        }
        setup
            .validate()
            .map_err(|e| MatError::Setup(SetupMapError::Setup(e)))?;
        Ok(setup)
    }

    fn show_on_board(&mut self, now: UnixMillis) -> Result<(), MatError> {
        let (division, key) = self.selected_bout()?;
        if let Some(board) = &self.board {
            if board.division == division && board.key == key {
                return Ok(());
            }
        }
        let setup = self.build_setup(division, key)?;
        self.leave_board()?;

        let (path, started, writer) = create_journal(
            &self.journals.join(division.0.to_string()),
            setup.bout_number,
            now,
        );
        let mut board = OnBoard {
            division,
            key,
            setup: setup.clone(),
            path: path.clone(),
            started,
            journal: Journal::new(),
            writer,
            gate_open: false,
            extra_fighters: None,
        };
        let record = board.journal.record_setup(now, setup.clone()).clone();
        board.write(record);
        board.record_operator(
            now,
            OperatorAction::BoutSelected {
                bout_number: setup.bout_number,
            },
        );
        for chosen in &self.chosen_tuls {
            board.record_operator(
                now,
                OperatorAction::TulChosen {
                    number: chosen.pass_no,
                    name: chosen.tul.0.clone(),
                },
            );
        }
        self.board = Some(board);
        self.hints.clear();
        self.send_setup(&setup);
        // A box that is idle already shows the new bout's start: it opens the gate at once.
        if let Some(frame) = self.frame.clone() {
            self.on_frame(frame, now);
        } else {
            self.refresh_hints();
        }
        self.store.save_mat_state(Some(&MatState {
            division,
            bout: key,
            journal_path: path,
            on_board: true,
        }))?;
        Ok(())
    }

    /// A refusal by the device is a hint, never an error: the operator sets the box by hand.
    fn send_setup(&mut self, setup: &BoutSetup) {
        let device = self.slot.device();
        if !device.capabilities().accepts_setup {
            return;
        }
        if let Err(e) = device.command(DeviceCommand::SetupBout(setup.clone())) {
            self.hints.push(Hint::SetupNotSent(e));
        }
    }

    fn on_frame(&mut self, state: BoutState, now: UnixMillis) {
        if let Some(board) = &mut self.board {
            if !board.gate_open && board_idle(&state) {
                board.gate_open = true;
            }
            if board.gate_open && board.journal.last_state() != Some(&state) {
                let record = board.journal.record_snapshot(now, state.clone()).clone();
                board.write(record);
            }
        }
        self.frame = Some(state);
        self.refresh_hints();
    }

    fn refresh_hints(&mut self) {
        self.hints.retain(|h| matches!(h, Hint::SetupNotSent(_)));
        let Some(board) = &self.board else {
            return;
        };
        if !board.gate_open {
            self.hints.push(Hint::StaleBoard);
        }
        if let Some(frame) = &self.frame {
            let differences = champ_bout::setup_differences(&board.setup, frame);
            if !differences.is_empty() && !board.played() {
                self.hints.push(Hint::SetUpTheBox(differences));
            }
        }
    }

    /// The rules layer's prompts of the bout on the board, each once: `TulTotalDiffersFromDevice`
    /// has no side and comes twice for one judge. A prompt keeps its id while it stands.
    fn refresh_prompts(&mut self) {
        let mut fresh: Vec<Prompt> = Vec::new();
        if let Some(board) = &self.board {
            let j = &board.journal;
            let all = j
                .derived()
                .map(|d| d.prompts)
                .into_iter()
                .chain(j.derived_team_match().map(|m| m.prompts))
                .chain(j.derived_tul().map(|m| m.prompts))
                .flatten();
            for prompt in all {
                if !fresh.contains(&prompt) && !self.dismissed.contains(&prompt) {
                    fresh.push(prompt);
                }
            }
        }
        let mut shown = Vec::with_capacity(fresh.len());
        for prompt in fresh {
            let id = match self.prompts.iter().find(|p| p.prompt == prompt) {
                Some(p) => p.id,
                None => {
                    let id = PromptId(self.next_prompt);
                    self.next_prompt += 1;
                    id
                }
            };
            shown.push(ShownPrompt { id, prompt });
        }
        self.prompts = shown;
    }

    // ---- the device ----

    fn edit(&mut self, edit: Edit, now: UnixMillis) -> Result<(), MatError> {
        let at = self.ticks(now);
        self.slot.edit(edit, at)??;
        if let Some(board) = &mut self.board {
            board.record_operator(now, OperatorAction::Manual(ManualAction::Edit(edit)));
        }
        Ok(())
    }

    fn current_setup(&self) -> BoutSetup {
        self.board.as_ref().map_or_else(
            || BoutSetup::sparring(ROUND_PRESETS[0]),
            |b| b.setup.clone(),
        )
    }

    fn switch_device(&mut self, choice: DeviceChoice, now: UnixMillis) -> Result<(), MatError> {
        if self.board.as_ref().is_some_and(OnBoard::played) {
            return Err(MatError::BoutRunning);
        }
        let setup = self.current_setup();
        self.slot = match choice {
            DeviceChoice::Auto | DeviceChoice::Hardware => DeviceSlot::Hardware((self.hardware)()),
            DeviceChoice::Emulator => {
                let mut emulator = Emulator::new(setup.clone())
                    .map_err(|e| MatError::Setup(SetupMapError::Setup(e)))?;
                emulator.power_on(self.ticks(now));
                DeviceSlot::Emulator(emulator)
            }
            DeviceChoice::Manual => DeviceSlot::Manual(
                ManualDevice::new(setup.clone())
                    .map_err(|e| MatError::Setup(SetupMapError::Setup(e)))?,
            ),
        };
        self.hints.retain(|h| !matches!(h, Hint::SetupNotSent(_)));
        if self.board.is_some() {
            self.send_setup(&setup);
        }
        self.refresh_hints();
        Ok(())
    }

    /// Manual entry from the last journaled board, so the bout goes on by hand.
    fn take_over(&mut self, now: UnixMillis) -> Result<(), MatError> {
        let setup = self.current_setup();
        let mut manual =
            ManualDevice::new(setup).map_err(|e| MatError::Setup(SetupMapError::Setup(e)))?;
        manual.advance(self.ticks(now));
        if let Some(last) = self.journal().and_then(Journal::last_state) {
            manual.command(DeviceCommand::RestoreState(last.clone()))?;
        }
        self.slot = DeviceSlot::Manual(manual);
        Ok(())
    }

    // ---- results ----

    fn confirm(&mut self, winner: Side, by: WinBy, now: UnixMillis) -> Result<(), MatError> {
        let Some(board) = &self.board else {
            return match &self.last_confirmed {
                Some(last) if last.winner == winner && last.by == by => Ok(()),
                _ => Err(MatError::NothingToConfirm),
            };
        };
        if board.writer.is_none() {
            return Err(MatError::JournalNotWriting);
        }
        let (division, key) = (board.division, board.key);
        let (d, mut bracket) = self.load_bracket(division)?;
        let base = self.seq_base(division, key, board.started)?;
        let fighters = match &board.extra_fighters {
            Some((red, blue)) => Some(self.extra_fighters(&d, &bracket, key, red, blue)?),
            None => None,
        };
        let outcome = Outcome { winner, by };
        let board = self.board.as_ref().ok_or(MatError::NotOnBoard)?;
        let steps = results(
            &mut bracket,
            &d,
            key,
            board,
            &self.chosen_tuls,
            fighters,
            outcome,
            base,
        )?;

        let board = self.board.as_mut().ok_or(MatError::NotOnBoard)?;
        board.record_operator(now, OperatorAction::WinnerConfirmed { winner, by });
        if board.writer.is_none() {
            return Err(MatError::JournalNotWriting);
        }
        for (after, seq, payload) in steps {
            let item = OutboxItem {
                id: outbox_id(division, key, seq),
                at: now,
                division,
                bout: key,
                attempt_seq: seq,
                payload_json: payload,
            };
            self.store.save_bout_result(&d, &after, &item)?;
        }
        let path = board.path.clone();
        self.last_confirmed = Some(Confirmed {
            division,
            key,
            winner,
            by,
            path,
            base,
        });
        self.drop_board()?;
        self.select_next()
    }

    /// The highest attempt number of this bout's outbox rows written before this journal began:
    /// the bout's attempts go on from it, so that a result given again after an undo has rows of
    /// its own, while a replay of this journal finds the same number.
    fn seq_base(
        &self,
        division: DivisionId,
        key: BoutKey,
        started: UnixMillis,
    ) -> Result<u8, MatError> {
        Ok(self
            .store
            .load_outbox()?
            .iter()
            .filter(|i| i.division == division && i.bout == key && i.at < started)
            .map(|i| i.attempt_seq)
            .max()
            .unwrap_or(0))
    }

    /// The team members named for the extra bout, by their names as stored.
    fn extra_fighters(
        &self,
        d: &Division,
        b: &Bracket,
        key: BoutKey,
        red: &str,
        blue: &str,
    ) -> Result<(EntryId, EntryId), MatError> {
        let entries = self.store.load_entries()?;
        let teams = self.store.load_teams()?;
        let (red_entrant, blue_entrant) = b.bout_entrants(key)?;
        let member = |entrant: Option<DivisionEntryId>, name: &str| -> Result<EntryId, MatError> {
            let team = d
                .entrants
                .iter()
                .find(|e| Some(e.id) == entrant)
                .and_then(|e| match e.participant {
                    Participant::Team(id) => teams.iter().find(|t| t.id == id),
                    Participant::Athlete(_) => None,
                });
            team.into_iter()
                .flat_map(|t| &t.members)
                .map(|m| m.entry_id)
                .find(|id| entries.iter().any(|e| e.id == *id && e.full_name == name))
                .ok_or_else(|| MatError::UnknownFighter(name.to_string()))
        };
        Ok((member(red_entrant, red)?, member(blue_entrant, blue)?))
    }

    /// A bout played on the board is cancelled and taken off, its result never given. Else the
    /// last confirmed result is taken back, and an unplayed bout on the board makes way for it.
    fn undo(&mut self, now: UnixMillis) -> Result<(), MatError> {
        let played = self.board.as_ref().is_some_and(OnBoard::played);
        if played || (self.board.is_some() && self.last_confirmed.is_none()) {
            if let Some(board) = &mut self.board {
                board.record_operator(now, OperatorAction::ResultCancelled);
            }
            return self.drop_board();
        }
        let last = self
            .last_confirmed
            .take()
            .ok_or(MatError::NothingToConfirm)?;
        let result = self
            .leave_board()
            .and_then(|()| self.undo_confirmed(&last, now));
        if result.is_err() {
            self.last_confirmed = Some(last);
        }
        result
    }

    fn undo_confirmed(&mut self, last: &Confirmed, now: UnixMillis) -> Result<(), MatError> {
        let (d, mut b) = self.load_bracket(last.division)?;
        if b.bout(last.key)?.team.is_some() {
            b.reset_team_match(last.key)?;
        } else {
            while b
                .bout(last.key)?
                .attempts
                .last()
                .is_some_and(|a| a.seq > last.base)
            {
                b.undo_last_attempt(last.key)?;
            }
        }
        cancel_in_journal(&last.path, now)?;
        self.store.save_division(&d, Some(&b), None)?;
        self.set_selected(last.division, Some(last.key));
        Ok(())
    }

    fn reopen(&mut self, key: BoutKey, now: UnixMillis) -> Result<(), MatError> {
        let division = self
            .selected
            .as_ref()
            .map(|s| s.division)
            .ok_or(MatError::NothingSelected)?;
        if self.board.as_ref().is_some_and(OnBoard::played) {
            return Err(MatError::BoutRunning);
        }
        let (d, mut b) = self.load_bracket(division)?;
        let number = b.bout(key)?.number;
        b.reopen_bout(key, RevertCause::Correction)?;
        if let Some(path) = latest_journal(&self.journals.join(division.0.to_string()), number) {
            cancel_in_journal(&path, now)?;
        }
        self.store.save_division(&d, Some(&b), None)?;
        self.leave_board()?;
        if self
            .last_confirmed
            .as_ref()
            .is_some_and(|c| c.division == division && c.key == key)
        {
            self.last_confirmed = None;
        }
        self.set_selected(division, Some(key));
        Ok(())
    }
}

/// Idle or the start of a bout: every point cell zero and no penalties. A team sparring's judge-5
/// cell is the match tally, and a tul-like idle shows 100 tenths (`64h`) on every cell.
fn board_idle(state: &BoutState) -> bool {
    let cells = |points: &[u8]| -> Vec<u8> {
        if state.mode == Mode::TeamSparring {
            points[..4].to_vec()
        } else {
            points.to_vec()
        }
    };
    let both: Vec<u8> = cells(&state.red.points)
        .into_iter()
        .chain(cells(&state.blue.points))
        .collect();
    let all = |value: u8| both.iter().all(|&cell| cell == value);
    let cells_idle = all(0) || (state.mode.is_tul_like() && all(TUL_START_TENTHS));
    let no_penalties = [state.red, state.blue]
        .iter()
        .all(|s| s.remarks == 0 && s.warnings == 0);
    cells_idle && no_penalties
}

/// `{division}-{round}-{pair}-{seq}`, the third-place bout as `{division}-3rd-0-{seq}`.
fn outbox_id(division: DivisionId, key: BoutKey, seq: u8) -> String {
    match key {
        BoutKey::Main { round, pair } => format!("{}-{round}-{pair}-{seq}", division.0),
        BoutKey::ThirdPlace => format!("{}-3rd-0-{seq}", division.0),
    }
}

/// What an outbox row carries: the record the bracket took.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Payload<'a> {
    Attempt {
        attempt: &'a Attempt,
    },
    TulPass {
        seq: u8,
        pass: &'a TulPass,
    },
    TeamBout {
        bout: &'a TeamBout,
    },
    TeamExtra {
        extra: &'a TeamExtraBout,
    },
    Decided {
        side: champ_core::Side,
        method: WinMethod,
    },
}

/// The bracket after a step, the step's attempt number for the outbox, and its payload.
type Step = (Bracket, u8, String);

fn step(b: &Bracket, seq: u8, payload: &Payload) -> Result<Step, MatError> {
    let json = serde_json::to_string(payload).map_err(StoreError::from)?;
    Ok((b.clone(), seq, json))
}

/// Writes the bout's result into `b`, step by step, and returns each step for the outbox. Nothing
/// is saved here, so a refusal changes nothing.
#[allow(clippy::too_many_arguments)]
fn results(
    b: &mut Bracket,
    d: &Division,
    key: BoutKey,
    board: &OnBoard,
    tuls: &[ChosenTul],
    fighters: Option<(EntryId, EntryId)>,
    outcome: Outcome,
    base: u8,
) -> Result<Vec<Step>, MatError> {
    match board.setup.mode {
        Mode::Sparring => sparring_results(b, key, &board.journal, outcome, base),
        Mode::TeamSparring => team_results(b, key, board, fighters, outcome, base),
        Mode::Tul | Mode::TeamTul | Mode::TraditionalSparring => {
            tul_results(b, d, key, &board.journal, tuls, outcome, base)
        }
    }
}

/// Each period of the bout is an attempt: those the bout went on from were ties (the regular
/// rounds before an extra round, the extra round before a first technical), the last is the
/// confirmed winner's. A period runs from one change of the round kind to the next, as the rules
/// layer counts it.
fn sparring_results(
    b: &mut Bracket,
    key: BoutKey,
    j: &Journal,
    outcome: Outcome,
    base: u8,
) -> Result<Vec<Step>, MatError> {
    let states = j.snapshots();
    let ends: Vec<usize> = states
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0].round_kind != w[1].round_kind)
        .map(|(i, _)| i + 1)
        .collect();
    let mut steps = Vec::new();
    let mut seq = base;
    for end in ends {
        seq = seq.saturating_add(1);
        let tied = journal_until(j, &states[..end]);
        let attempt = bridge::sparring_attempt(seq, &tied, None, None);
        b.record_attempt(key, attempt.clone())?;
        steps.push(step(b, seq, &Payload::Attempt { attempt: &attempt })?);
    }
    seq = seq.saturating_add(1);
    let attempt = bridge::sparring_attempt(seq, j, Some(outcome), None);
    b.record_attempt(key, attempt.clone())?;
    steps.push(step(b, seq, &Payload::Attempt { attempt: &attempt })?);
    Ok(steps)
}

/// The journal's setup with only these boards: the bout as it stood at the end of a period.
fn journal_until(j: &Journal, states: &[BoutState]) -> Journal {
    let mut out = Journal::new();
    if let Some(setup) = j.setup() {
        out.record_setup(UnixMillis(0), setup.clone());
    }
    for (at, state) in (1..).zip(states) {
        out.record_snapshot(UnixMillis(at), state.clone());
    }
    out
}

/// The performances of a tul meeting that go into the bracket, as (attempt, performance) of
/// `derived_tul`, concluded attempts only. Every performance of the first attempt is a regular pass.
/// A later attempt is a tie-break, which counts alone: only its first performance is recorded, while
/// the operator sees the rules layer's sum of all its stages. Owner question open: on a two-tul
/// setup the device runs two stages inside a tie-break (`04-tul-2`); this is the default until the
/// owner answers.
pub fn performances_to_record(meeting: &TulMeeting) -> Vec<(usize, usize)> {
    meeting
        .attempts
        .iter()
        .enumerate()
        .filter(|(_, attempt)| attempt.concluded)
        .flat_map(|(a, attempt)| {
            let count = if a == 0 {
                attempt.performances.len()
            } else {
                attempt.performances.len().min(1)
            };
            (0..count).map(move |p| (a, p))
        })
        .collect()
}

fn tul_results(
    b: &mut Bracket,
    d: &Division,
    key: BoutKey,
    j: &Journal,
    tuls: &[ChosenTul],
    outcome: Outcome,
    base: u8,
) -> Result<Vec<Step>, MatError> {
    let traditional = d.discipline == champ_core::Discipline::Traditional;
    let mut steps = Vec::new();
    let mut seq = base;
    let mut status = None;
    let meeting = j.derived_tul();
    let order = meeting
        .as_ref()
        .map(performances_to_record)
        .unwrap_or_default();
    for (pass_no, (attempt, performance)) in (1u8..).zip(order) {
        let chosen = tuls.iter().find(|t| t.pass_no == pass_no);
        let tul = chosen.filter(|_| !traditional).map(|t| t.tul.clone());
        let selection = chosen.map_or(TulSelection::Manual, |t| t.selection);
        let pass = bridge::tul_pass(j, attempt, performance, tul.clone(), tul, selection);
        seq = seq.saturating_add(1);
        status = Some(b.record_tul_pass(key, seq, pass.clone(), d.tuls_per_meeting)?);
        steps.push(step(b, seq, &Payload::TulPass { seq, pass: &pass })?);
    }
    let winner = bridge::core_side(outcome.winner);
    let method = bridge::win_method(outcome.by);
    match status {
        Some(TulMeetingStatus::Decided { side, .. }) if side == winner => Ok(steps),
        Some(TulMeetingStatus::Decided { .. }) => {
            Err(BracketError::OutcomeContradictsVotes(key).into())
        }
        _ if method.needs_votes() => Err(BracketError::OutcomeContradictsVotes(key).into()),
        _ => {
            b.decide(key, winner, method)?;
            let seq = b.bout(key)?.attempts.last().map_or(seq, |a| a.seq);
            steps.push(step(
                b,
                seq,
                &Payload::Decided {
                    side: winner,
                    method,
                },
            )?);
            Ok(steps)
        }
    }
}

/// The outbox number of a team match decided outside its fights (a team that did not come, say):
/// after the extra bout's and the first technique's.
const TEAM_DECIDED_SEQ: u8 = bridge::TEAM_FIRST_TECHNIQUE_SEQ + 1;

/// Every closed fight up to the match's number of regular fights, then the extra bout and the
/// first technique after it, through `record_team_bout` and `record_team_extra`. The outbox
/// numbers are the fight numbers on the board above `base`.
fn team_results(
    b: &mut Bracket,
    key: BoutKey,
    board: &OnBoard,
    fighters: Option<(EntryId, EntryId)>,
    outcome: Outcome,
    base: u8,
) -> Result<Vec<Step>, MatError> {
    let j = &board.journal;
    if b.bout(key)?.team.is_none() {
        let team = &board.setup.team;
        b.start_team_match(
            key,
            None,
            None,
            team.red_missing,
            team.blue_missing,
            u16::from(team.missing_member_penalty),
        )?;
    }
    let regular = b
        .bout(key)?
        .team
        .as_ref()
        .map_or(0, champ_core::TeamMatch::regular_bouts);
    let m = j.derived_team_match();
    let numbers = m
        .as_ref()
        .map(|m| m.fight_numbers.clone())
        .unwrap_or_default();
    let mut steps = Vec::new();
    let mut fought: Vec<u8> = Vec::new();
    for n in numbers
        .iter()
        .copied()
        .filter(|&n| (1..=regular).contains(&n))
    {
        if fought.contains(&n) {
            continue;
        }
        fought.push(n);
    }
    fought.sort_unstable();
    for n in fought {
        let bout = bridge::team_bout(n, None, None, j)?;
        b.record_team_bout(key, bout.clone())?;
        steps.push(step(
            b,
            base.saturating_add(n),
            &Payload::TeamBout { bout: &bout },
        )?);
    }
    if numbers.contains(&TEAM_EXTRA_BOUT_ROUND) {
        let (red, blue) = fighters.ok_or(MatError::ExtraFightersMissing)?;
        for extra in bridge::team_extra_bouts(red, blue, j)? {
            b.record_team_extra(key, extra.clone())?;
            steps.push(step(
                b,
                base.saturating_add(extra.seq),
                &Payload::TeamExtra { extra: &extra },
            )?);
        }
    }
    let winner = bridge::core_side(outcome.winner);
    let method = bridge::win_method(outcome.by);
    match b.team_match_status(key)? {
        TeamMatchStatus::Decided { side, .. } if side == winner => Ok(steps),
        TeamMatchStatus::Decided { .. } => Err(BracketError::OutcomeContradictsVotes(key).into()),
        _ if method.needs_votes() || method == WinMethod::TeamVotes => {
            Err(BracketError::OutcomeContradictsVotes(key).into())
        }
        _ => {
            b.decide(key, winner, method)?;
            let seq = base.saturating_add(TEAM_DECIDED_SEQ);
            steps.push(step(
                b,
                seq,
                &Payload::Decided {
                    side: winner,
                    method,
                },
            )?);
            Ok(steps)
        }
    }
}

/// How many later milliseconds a new journal tries when its name is taken: the same bout shown
/// again within the same millisecond, after an undo.
const JOURNAL_NAME_TRIES: i64 = 1_000;

/// A new journal file for the bout, named by its start; the start moves on by a millisecond while
/// the name is taken. No writer when the file cannot be made: the bout goes on unsaved.
fn create_journal(
    dir: &Path,
    bout_number: u16,
    now: UnixMillis,
) -> (PathBuf, UnixMillis, Option<JournalWriter>) {
    let first = dir.join(journal_file_name(bout_number, now));
    if std::fs::create_dir_all(dir).is_err() {
        return (first, now, None);
    }
    for later in 0..JOURNAL_NAME_TRIES {
        let started = UnixMillis(now.0 + later);
        let path = dir.join(journal_file_name(bout_number, started));
        match JournalWriter::create(&path) {
            Ok(writer) => return (path, started, Some(writer)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return (path, started, None),
        }
    }
    (first, now, None)
}

/// Appends `ResultCancelled` to a closed journal file.
fn cancel_in_journal(path: &Path, now: UnixMillis) -> Result<(), MatError> {
    let report = bout_journal::read(path)?;
    let mut journal = Journal::replay(report.records)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
    let record = journal
        .record_operator(now, OperatorAction::ResultCancelled)
        .clone();
    JournalWriter::open_append(path)?.append(&record)?;
    Ok(())
}

/// The newest journal of bout `number` in a division's folder, by its start in the file name.
fn latest_journal(dir: &Path, number: u32) -> Option<PathBuf> {
    let prefix = format!("bout-{number:05}-");
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let started: i64 = name
                .strip_prefix(&prefix)?
                .strip_suffix(".jnl")?
                .parse()
                .ok()?;
            Some((started, entry.path()))
        })
        .max_by_key(|(started, _)| *started)
        .map(|(_, path)| path)
}
