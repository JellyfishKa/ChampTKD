//! One mat's work: the bout selected, the bout on the board and its journal, the device's frames,
//! and the confirmed result written into the bracket with its outbox row.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use champ_bout::{
    BoutSetup, BoutState, ClockTime, DeviceCommand, DeviceError, DeviceEvent, DeviceKind, Edit,
    EditError, Emulator, IgnoreReason, Input, Journal, JournalRecord, JudgeId, JudgingDevice,
    LinkEvent, ManualAction, ManualDevice, Mode, OperatorAction, Outcome, Prompt, RecordBody,
    RemarkDeduction, RoundKind, RuleClock, RuleTimerKind, SetupDifference, Side, SoundCue, Ticks,
    TulCards, TulChoice, UnixMillis, WinBy, ROUND_PRESETS, TUL_RESULT_STAGE, TUL_START_TENTHS,
};
use champ_core::{
    AthleteEntry, BoutKey, Bracket, BracketError, Discipline, Division, DivisionEntryId,
    DivisionId, EntryId, FlRemarkDeduction, PlannedTul, ReroundBasis, RevertCause, StrikeResult,
    Team, TulName, TulSelection,
};
use champ_store::bout_journal::{self, journal_file_name, JournalWriter};
use champ_store::{MatState, OutboxItem, Store, StoreError};
use serde::{Deserialize, Serialize};

use crate::bridge::{self, BridgeError};
use crate::device_slot::{DeviceChoice, DeviceSlot, HardwareFactory, SetupStatus};
use crate::hybrid::{HybridConfig, HybridOverlay, JudgeSource, JudgeSourceChange};
use crate::recovery::{self, cancelled_ids, Banner, DamagedJournal, Found};
use crate::results::{results, ChosenTul, Payload, Played};
use crate::views::{BoardView, ViewData};
use crate::{bout_setup, Lang, Roster, SetupMapError};

#[path = "panel_resume.rs"]
mod panel_resume;
pub use panel_resume::PanelResumeOffer;

const MILLIS_PER_TICK: i64 = 10;
const MILLIS_PER_SECOND: i64 = 1_000;
/// How long a failed journal waits before the next try to reopen its file.
const JOURNAL_RETRY_MILLIS: i64 = 1_000;

/// A pending command must not keep an old seat alive after a kick or replacement.
/// Only the phone registry owns the strong reference. No credentials enter the mat.
#[derive(Clone, Debug)]
pub struct PhoneSeat(std::sync::Weak<()>);

impl PhoneSeat {
    pub fn from_owner(owner: &std::sync::Arc<()>) -> Self {
        Self(std::sync::Arc::downgrade(owner))
    }

    fn active(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl PartialEq for PhoneSeat {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

/// Identifies the exact division and bout a command targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoutTarget {
    pub revision: u64,
    pub division: DivisionId,
    pub key: BoutKey,
}

/// Which undo action the operator confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UndoScope {
    Board,
    LastConfirmed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MatCommand {
    /// While the bout on the board was played, refused with `NeedsConfirmation` unless `confirmed`;
    /// confirmed, the bout leaves the board with `ResultCancelled` in its journal, as `UndoResult` does.
    /// The operator is never held on a bout. The same holds for `SelectBout`.
    SelectDivision {
        division: DivisionId,
        confirmed: bool,
    },
    SelectBout {
        division: DivisionId,
        key: BoutKey,
        confirmed: bool,
    },
    ShowOnBoard,
    ConfirmResult {
        winner: Side,
        by: WinBy,
        #[serde(default)]
        target: Option<BoutTarget>,
    },
    AwardVictory {
        winner: Side,
        by: WinBy,
        #[serde(default)]
        target: Option<BoutTarget>,
    },
    SetWinnerDisplay {
        visible: bool,
    },
    UndoResult {
        confirmed: bool,
        #[serde(default)]
        scope: Option<UndoScope>,
        #[serde(default)]
        target: Option<BoutTarget>,
    },
    ReopenBout {
        key: BoutKey,
        confirmed: bool,
    },
    /// The screen's handsets: the emulator and manual entry; the box refuses it.
    Press(Input),
    /// Checked on the worker, after any earlier queued bout changes.
    PhonePress {
        #[serde(skip)]
        seat: Option<PhoneSeat>,
        attempt: u64,
        input: Input,
    },
    /// Manual entry only: the box and the emulator model a device with no such thing and refuse
    /// it with `Device(Unsupported)`. The same holds for `SetTime`.
    ManualEdit(Edit),
    RuleTimer {
        kind: RuleTimerKind,
        side: Side,
    },
    SetRuleTimerPaused {
        paused: bool,
    },
    StopRuleTimer,
    CaptureTul,
    ChooseTul {
        pass_no: u8,
        tul: TulName,
        selection: TulSelection,
    },
    DrawTul {
        pass_no: u8,
        seed: u64,
    },
    PreviewTulDraw {
        pass_no: u8,
        seed: u64,
    },
    ConfirmTulDraw {
        pass_no: u8,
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
    /// Name or correct a regular fight of the team match currently on the board.
    TeamBoutFighters {
        fight: u8,
        red: EntryId,
        blue: EntryId,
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
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    OpenReround {
        division: DivisionId,
        contested_place: u16,
        basis: ReroundBasis,
        target_boards: Option<u8>,
    },
    SetScoredClosed {
        division: DivisionId,
        closed: bool,
    },
    ShowLeaders {
        division: DivisionId,
    },
    SwitchDevice(DeviceChoice),
    /// Overrides a single judge seat (1..=5) to accept phone/screen presses even while Rachok
    /// hardware runs the rest of the mat, or returns it to the primary device.
    SetJudgeSource {
        judge: JudgeId,
        source: JudgeSource,
    },
    ConfirmJudgeSource(JudgeSourceChange),
    /// Internal phone-server event. If scores differ keep the card until the operator
    /// reviews it or closes this bout. Do not silently leave a vacant seat in the next bout.
    #[serde(skip)]
    PhoneDisconnected(Option<JudgeId>),
    RetryPanelSetup {
        attempt: u64,
    },
    ClearHybridOverrides,
    TakeOverManually,
    /// Reuse the physical handsets, only after confirming the fresh, stopped board.
    ResumePanel {
        attempt: u64,
    },
    /// Manual entry only, as `ManualEdit`.
    SetTime(ClockTime),
    DismissPrompt(PromptId),
    /// The tournament file was changed from outside the mat (the secretary): the screens read it
    /// again. The session's own writes refresh them by themselves.
    Refresh,
}

#[derive(Debug, thiserror::Error)]
pub enum MatError {
    #[error("a bout is in progress on the board: confirm its result or cancel it first")]
    BoutRunning,
    #[error("no bout is on the board")]
    NotOnBoard,
    #[error("{0}")]
    PhoneRejected(&'static str),
    #[error("review the changed scores for each judge before switching sources")]
    JudgeScoreChanged,
    #[error("the panel is displaying a tul result, wait for the next performance")]
    JudgeSourceLocked,
    #[error("the panel settings can no longer be sent for this attempt")]
    SetupRetryUnavailable,
    #[error("the panel changed or is not ready to resume with the saved scores")]
    PanelResumeUnavailable,
    #[error("the bout on the mat changed; refresh and repeat if needed")]
    StaleTarget,
    #[error("no bout is selected")]
    NothingSelected,
    #[error("there is no result to confirm or cancel")]
    NothingToConfirm,
    #[error("the category belongs to another mat")]
    AssignedElsewhere,
    #[error("there is no confirmed winner to display")]
    WinnerDisplayUnavailable,
    #[error("this reason cannot be used to award a victory")]
    InvalidVictoryReason,
    #[error("the bout's journal is not being written, so its result cannot be saved")]
    JournalNotWriting,
    #[error("the result is saved, but its journal is behind: it is written when the disk is back")]
    JournalBehind,
    #[error("the box still shows the last bout: clear it with STOP before a result by the cards")]
    BoardNotCleared,
    #[error("this needs the operator's confirmation")]
    NeedsConfirmation,
    #[error("the fighters of the extra bout are not named")]
    ExtraFightersMissing,
    #[error("{0} is not a member of the team")]
    UnknownFighter(String),
    #[error("this tul cannot be chosen for the selected bout")]
    TulUnavailable,
    #[error("no new tul performance is ready to save")]
    TulCaptureUnavailable,
    #[error("select a scored event before showing its leaders")]
    ScoredNotSelected,
    #[error("set up the team match before showing it on the board")]
    TeamSetupUnavailable,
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
    /// The worker did not answer within `runtime::COMMAND_TIMEOUT_MS`, or it has stopped.
    #[error("the mat did not answer in time: the command may not have been carried out")]
    NoAnswer,
    /// The worker is opening the mat again after a fault; nothing was done.
    #[error("the mat is starting again after a fault: try again in a moment")]
    Restarting,
    /// The session panicked inside the command: it may have been carried out before the fault.
    #[error("the mat stopped on a fault during the command, which may have been carried out: check the screen before you press it again")]
    CommandFault,
    #[error("a file is already at {0}: the training tournament is made in a new file")]
    FileExists(PathBuf),
    #[error("the training tournament could not be made: {0}")]
    TrainingFile(std::io::Error),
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
    PhoneDisconnected {
        judge: JudgeId,
    },
    PanelSetup {
        status: SetupStatus,
        retry: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        category: Option<crate::PanelCategory>,
    },
    /// The idle box is set up otherwise than the bout: set it up by hand.
    SetUpTheBox(Vec<SetupDifference>),
    /// After a manual take-over of a sparring or a team sparring: «Установите время», starting
    /// from the last journaled time. `SetTime` answers it.
    SetTheTime {
        from: ClockTime,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pumped {
    pub sounds: Vec<SoundCue>,
    pub changed: bool,
    /// The device has more events than one `pump_within` takes: pump again soon.
    pub more: bool,
}

// A process restart also invalidates all phone sessions. Within a process a new
// board, including a replay or a restored session, must never reuse an identifier.
fn next_phone_attempt() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The bout on the board, with its journal.
struct OnBoard {
    phone_attempt: u64,
    division: DivisionId,
    key: BoutKey,
    setup: BoutSetup,
    path: PathBuf,
    journal: Journal,
    /// `None` once a write failed or the file could not be made: results are not saved. The
    /// journal in memory goes on, and the file is reopened a second after `failed_at`.
    writer: Option<JournalWriter>,
    failed_at: Option<UnixMillis>,
    /// Frames are journaled only after the first idle frame: what the box showed before is the
    /// last bout's.
    gate_open: bool,
    extra_fighters: Option<(String, String)>,
    /// Put back on the board after a restart of the program.
    resumed: bool,
    /// An earlier file of this bout's journal, kept and never written again.
    damaged: Option<DamagedJournal>,
}

impl OnBoard {
    fn write(&mut self, record: JournalRecord) {
        if let Some(writer) = &mut self.writer {
            if writer.append(&record).is_err() {
                self.writer = None;
                self.failed_at = Some(record.at);
            }
        }
    }

    /// The file back after a failure, holding every record of the journal; another second's wait
    /// when it is not.
    fn retry_writer(&mut self, now: UnixMillis) -> bool {
        let due = self
            .failed_at
            .is_some_and(|failed| now.0.saturating_sub(failed.0) >= JOURNAL_RETRY_MILLIS);
        if self.writer.is_some() || !due {
            return false;
        }
        match recovery::reopen_writer(&self.path, &self.journal) {
            Ok((writer, kept)) => {
                self.writer = Some(writer);
                self.failed_at = None;
                if let Some(kept) = kept {
                    self.damaged = Some(DamagedJournal {
                        kept,
                        lost_from: None,
                    });
                }
                true
            }
            Err(_) => {
                self.failed_at = Some(now);
                false
            }
        }
    }

    fn record_operator(&mut self, at: UnixMillis, action: OperatorAction) {
        let record = self.journal.record_operator(at, action).clone();
        self.write(record);
    }

    /// Timer running, anything on the cards, a tul tie not yet resolved, or a traditional run ended
    /// on a board that reads idle (nothing taken from anyone).
    fn started_sparring(&self) -> bool {
        self.journal.records().iter().any(|record| {
            matches!(&record.body, RecordBody::Snapshot { state, .. } if recovery::going_on(state))
        })
    }

    fn played(&self) -> bool {
        let Some(state) = self.journal.last_state() else {
            return false;
        };
        self.started_sparring()
            || recovery::going_on(state)
            || self.journal.captured_tuls().next().is_some()
            || self
                .journal
                .derived_tul()
                .is_some_and(|m| m.another_tul_due || m.runs_ended > 0)
    }
}

/// A bout's journal as `MatSession::bout_journal` finds it.
pub(crate) enum FoundJournal<'a> {
    Held(&'a Journal),
    File(PathBuf),
}

/// The last result confirmed, for a repeated confirmation and for its undo. After a restart it is
/// found again in the outbox, and its winner and ground in its journal (`None` when unreadable).
struct Confirmed {
    division: DivisionId,
    key: BoutKey,
    outcome: Option<(Side, WinBy)>,
    path: PathBuf,
    /// The bout's attempts above this number are this result's.
    base: u8,
}

struct Selected {
    division: DivisionId,
    key: Option<BoutKey>,
}

struct FinishedBoard {
    view: BoardView,
    winner_visible: bool,
}

pub struct MatSession {
    explicit_hardware_tul: bool,
    store: Store,
    journals: PathBuf,
    slot: DeviceSlot,
    hybrid: HybridOverlay,
    /// Same monotonic sequence as the board. A source change invalidates taps
    /// from this seat only, even when it immediately returns to the phone.
    judge_source_attempts: [u64; 5],
    hardware: HardwareFactory,
    lang: Lang,
    deduction: RemarkDeduction,
    absent_penalty: u16,
    /// Time zero of the emulator's and manual entry's ticks.
    epoch: UnixMillis,
    selected: Option<Selected>,
    queue_plan: crate::queue::Selection,
    chosen_tuls: Vec<ChosenTul>,
    tul_draw_preview: Option<(DivisionId, BoutKey, ChosenTul)>,
    board: Option<OnBoard>,
    off_board_revision: u64,
    last_confirmed: Option<Confirmed>,
    frame: Option<BoutState>,
    hints: Vec<Hint>,
    prompts: Vec<ShownPrompt>,
    dismissed: Vec<Prompt>,
    next_prompt: u32,
    rule_clock: RuleClock,
    rule_paused_at: Option<UnixMillis>,
    rule_second_at: Option<UnixMillis>,
    link_lost: bool,
    /// The board before the box's power went and the index of its `Restarted` in the journal,
    /// while the operator has not taken over (`recovery::pending_restart`).
    restarted: Option<(BoutState, usize)>,
    panel_resume: panel_resume::PanelResume,
    /// Bouts off the board whose result is saved and whose journal file is behind: written when
    /// the disk is back.
    behind: Vec<OnBoard>,
    /// The mat's number in the board's header, set by the shell.
    mat: Option<u16>,
    queue_mat: Option<u16>,
    /// An all-mats secretary view may read a paired mat's draw but cannot run it.
    remote_owner: Option<Box<dyn Fn(u16) -> bool + Send>>,
    /// What the views read from the store, read again after the session's own writes. A read
    /// that fails keeps the last good data: the hall's board never changes for it.
    view_data: std::sync::Arc<ViewData>,
    /// The last confirmed bout stays on the board while the operator controls its winner overlay.
    finished_board: Option<FinishedBoard>,
    leaders_on_board: Option<DivisionId>,
}

impl MatSession {
    /// With a bout on the board in the stored `MatState`, resumes it (`resume`). Else selects the
    /// next pending bout of the first unfinished division («следующий выбран заранее»). The
    /// emulator in `slot` is used as it is: power it on before. The last result confirmed is found
    /// again for its undo.
    pub fn open(
        store: Store,
        journals: PathBuf,
        slot: DeviceSlot,
        hardware: HardwareFactory,
        now: UnixMillis,
    ) -> Result<MatSession, MatError> {
        Self::open_on_mat(store, journals, slot, hardware, now, None)
    }

    pub fn open_on_mat(
        store: Store,
        journals: PathBuf,
        slot: DeviceSlot,
        hardware: HardwareFactory,
        now: UnixMillis,
        queue_mat: Option<u16>,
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
            explicit_hardware_tul: false,
            store,
            journals,
            slot,
            hybrid: HybridOverlay::default(),
            judge_source_attempts: [0; 5],
            hardware,
            lang: Lang::Ru,
            deduction,
            absent_penalty,
            epoch: now,
            selected: None,
            queue_plan: crate::queue::Selection::default(),
            chosen_tuls: Vec::new(),
            tul_draw_preview: None,
            board: None,
            off_board_revision: next_phone_attempt(),
            last_confirmed: None,
            frame: None,
            hints: Vec::new(),
            prompts: Vec::new(),
            dismissed: Vec::new(),
            next_prompt: 1,
            rule_clock: RuleClock::new(),
            rule_paused_at: None,
            rule_second_at: None,
            link_lost: false,
            restarted: None,
            panel_resume: Default::default(),
            behind: Vec::new(),
            mat: queue_mat,
            queue_mat,
            remote_owner: None,
            view_data: Default::default(),
            finished_board: None,
            leaders_on_board: None,
        };
        session.complete_journals(now)?;
        session.last_confirmed = session.recover_last_confirmed()?;
        match session.store.load_mat_state()? {
            Some(state) if state.on_board && session.division_ids()?.contains(&state.division) => {
                session.resume(state, now)?
            }
            _ => session.select_next(now)?,
        }
        session.refresh_views();
        Ok(session)
    }

    // ---- what the screens read ----

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Use the operator's capture control for newly opened individual hardware tul bouts.
    pub fn with_explicit_hardware_tul(mut self) -> Self {
        self.explicit_hardware_tul = true;
        self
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

    /// Where bout `number` of a division has its journal: in memory while it is on the board or
    /// its file is behind, else the newest file of that number.
    pub(crate) fn bout_journal(
        &self,
        division: DivisionId,
        key: BoutKey,
        number: u32,
    ) -> Result<Option<FoundJournal<'_>>, MatError> {
        if let Some(board) = self
            .board
            .as_ref()
            .filter(|b| b.division == division && b.key == key)
        {
            return Ok(Some(FoundJournal::Held(&board.journal)));
        }
        let mut outbox = self.store.load_outbox()?;
        outbox.retain(|row| row.division == division && row.bout == key);
        let standing = recovery::last_result(&outbox);
        // The former result remains in its archive, but a protest has no new device scorecard.
        if standing.is_some_and(|row| row.id.starts_with("protest-"))
            || (standing.is_none()
                && outbox
                    .last()
                    .is_some_and(|row| row.id.starts_with("protest-")))
        {
            return Ok(None);
        }
        if let Some(held) = self
            .behind
            .iter()
            .rev()
            .find(|b| b.division == division && b.key == key)
        {
            return Ok(Some(FoundJournal::Held(&held.journal)));
        }
        if let Some(row) = standing.filter(|row| !row.journal.is_empty()) {
            // Local and LAN rows use filenames; a path or Windows stream name cannot be read here.
            if journal_start(&row.journal, &format!("bout-{number:05}-")).is_none() {
                return Ok(None);
            }
            return Ok(Some(FoundJournal::File(self.journal_path_of(row))));
        }
        Ok(
            latest_journal(&self.journals.join(division.0.to_string()), number)
                .map(FoundJournal::File),
        )
    }

    /// False when the bout on the board cannot have its result saved.
    pub fn journal_writing(&self) -> bool {
        self.board.as_ref().is_none_or(|b| b.writer.is_some())
    }

    /// The first that holds of a journal not written, a box restarted, a link lost and a resumed
    /// bout.
    pub fn banner(&self) -> Option<Banner> {
        if !self.journal_writing() || !self.behind.is_empty() {
            return Some(Banner::JournalFailed);
        }
        if let Some((last, _)) = &self.restarted {
            return Some(Banner::DeviceRestarted { last: last.clone() });
        }
        if self.link_lost {
            return Some(Banner::LinkLost);
        }
        let board = self.board.as_ref()?;
        if board.resumed {
            return Some(Banner::Resumed {
                damaged: board.damaged.clone(),
            });
        }
        board.damaged.clone().map(Banner::JournalDamaged)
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

    /// The mat's number on the board's header; `None` shows none.
    pub fn set_mat(&mut self, mat: Option<u16>) {
        self.mat = mat;
    }

    pub(crate) fn mat(&self) -> Option<u16> {
        self.mat
    }

    pub(crate) fn lang(&self) -> Lang {
        self.lang
    }

    /// False while the box still shows the last bout: its frames are not the bout on the board's.
    pub(crate) fn gate_open(&self) -> bool {
        self.board.as_ref().is_some_and(|b| b.gate_open)
    }

    /// The tul chosen for pass `pass_no` of the selected bout.
    pub(crate) fn chosen_tul(&self, pass_no: u8) -> Option<&TulName> {
        if self.board.is_some() {
            return self
                .chosen_tuls
                .iter()
                .find(|t| t.pass_no == pass_no)
                .map(|t| &t.tul);
        }
        let (division, Some(key)) = self.selected()? else {
            return None;
        };
        self.view_data
            .planned_tuls(division, key)?
            .iter()
            .find(|t| t.pass_no == pass_no)
            .map(|t| &t.tul)
    }

    pub(crate) fn absent_penalty(&self) -> u16 {
        self.absent_penalty
    }

    pub(crate) fn selected_extra_fighters(&self) -> Option<(&str, &str)> {
        let (red, blue) = self.board.as_ref()?.extra_fighters.as_ref()?;
        Some((red, blue))
    }

    /// The board before the box's power went, while nobody has taken over.
    pub(crate) fn restarted_board(&self) -> Option<&BoutState> {
        self.restarted.as_ref().map(|(state, _)| state)
    }

    /// Something was played on the bout on the board: it cannot be left without its result.
    pub(crate) fn bout_played(&self) -> bool {
        self.restarted.is_some() || self.board.as_ref().is_some_and(OnBoard::played)
    }

    /// `UndoResult` has something to take back.
    pub(crate) fn can_undo(&self) -> bool {
        self.last_confirmed.is_some() || self.board.is_some()
    }

    /// The setup of the bout on the board.
    pub(crate) fn board_setup(&self) -> Option<&BoutSetup> {
        self.board.as_ref().map(|b| &b.setup)
    }

    pub(crate) fn view_data(&self) -> &ViewData {
        &self.view_data
    }

    pub(crate) fn shared_view_data(&self) -> std::sync::Arc<ViewData> {
        self.view_data.clone()
    }

    pub(crate) fn finished_board(&self) -> Option<(&BoardView, bool)> {
        self.finished_board
            .as_ref()
            .map(|board| (&board.view, board.winner_visible))
    }

    pub(crate) fn leaders_on_board(&self) -> Option<DivisionId> {
        self.leaders_on_board
    }

    /// Results saved whose journal file is behind them.
    pub(crate) fn results_behind(&self) -> usize {
        self.behind.len()
    }

    pub fn result_revision(&self) -> u64 {
        self.phone_attempt().unwrap_or(self.off_board_revision)
    }

    pub(crate) fn last_result_target(&self) -> Option<BoutTarget> {
        self.last_confirmed.as_ref().map(|last| BoutTarget {
            revision: self.result_revision(),
            division: last.division,
            key: last.key,
        })
    }

    pub(crate) fn phone_attempt(&self) -> Option<u64> {
        self.board.as_ref().map(|board| board.phone_attempt)
    }

    pub(crate) fn judge_attempt(&self, judge: JudgeId) -> Option<u64> {
        self.phone_attempt()
            .map(|base| base.max(self.judge_source_attempts[judge.index()]))
    }

    pub(crate) fn judge_locked(&self) -> bool {
        self.judge_block().is_some()
    }

    fn judge_block(&self) -> Option<&'static str> {
        let Some(board) = &self.board else {
            return Some("no_bout");
        };
        if board.writer.is_none() {
            return Some("journal_unavailable");
        }
        let phase = match &self.slot {
            DeviceSlot::Manual(d) => Some(d.engine().phase()),
            DeviceSlot::Emulator(d) => Some(d.phase()),
            DeviceSlot::Hardware(_) => None,
        };
        if let Some(phase) = phase {
            use champ_bout::Phase;
            return match phase {
                Phase::Paused { .. } => Some("scoring_paused"),
                Phase::Break => Some("round_break"),
                Phase::Finished => Some("bout_finished"),
                Phase::Awaiting(_) => Some("awaiting_decision"),
                _ => None,
            };
        }
        if self.link_lost {
            return Some("panel_disconnected");
        }
        if self.restarted.is_some() {
            return Some("panel_restarted");
        }
        let Some(frame) = &self.frame else {
            return Some("panel_no_frame");
        };
        if frame.mode != board.setup.mode {
            return Some("wrong_mode");
        }
        if !board.gate_open {
            return Some("panel_not_ready");
        }
        if frame.flags.extra_timer_running {
            return Some("extra_timer_active");
        }
        if frame.flags.in_break {
            return Some("round_break");
        }
        match frame.mode {
            Mode::Sparring | Mode::TeamSparring => {
                // First technical starts after the alternating 9/0 settles. There
                // is no countdown or blinking timer during that round.
                if crate::views::rules_winner(frame.mode, &board.journal).is_some() {
                    return Some("bout_finished");
                }
                (frame.round_kind != RoundKind::FirstTechnical
                    && (!frame.flags.main_timer_running || frame.timer == ClockTime::ZERO))
                    .then_some("clock_stopped")
            }
            Mode::Tul | Mode::TeamTul => {
                // 717 can score without a running timer, including on stage zero.
                if frame.timer.minutes != 0 || frame.timer.seconds >= TUL_RESULT_STAGE {
                    return Some("tul_finished");
                }
                board.journal.captured_tuls().next()?;
                let fresh = available_tul_capture(board).is_some()
                    || (frame.timer.seconds <= 1
                        && crate::views::zero_stage_tul_restarted(&board.journal));
                if board
                    .journal
                    .derived_tul()
                    .is_some_and(|m| m.winner.is_some())
                {
                    return Some("bout_finished");
                }
                (!fresh).then_some("tul_saved")
            }
            Mode::TraditionalSparring => crate::views::rules_winner(frame.mode, &board.journal)
                .is_some()
                .then_some("bout_finished"),
        }
    }

    // ---- commands ----

    pub fn handle(&mut self, cmd: MatCommand, now: UnixMillis) -> Result<(), MatError> {
        // Recheck on the mat thread, after any earlier commands have run.
        match &cmd {
            MatCommand::ConfirmResult {
                target: Some(t), ..
            }
            | MatCommand::AwardVictory {
                target: Some(t), ..
            }
            | MatCommand::UndoResult {
                target: Some(t), ..
            } if t.revision != self.result_revision() => return Err(MatError::StaleTarget),
            _ => {}
        }
        let writes = matches!(
            cmd,
            MatCommand::ConfirmResult { .. }
                | MatCommand::UndoResult { .. }
                | MatCommand::AwardVictory { .. }
                | MatCommand::ReopenBout { .. }
                | MatCommand::StartTeamMatch { .. }
                | MatCommand::SetStrike { .. }
                | MatCommand::OpenReround { .. }
                | MatCommand::SetScoredClosed { .. }
                | MatCommand::ChooseTul { .. }
                | MatCommand::DrawTul { .. }
                | MatCommand::PreviewTulDraw { .. }
                | MatCommand::ConfirmTulDraw { .. }
        );
        let done = self.apply(cmd, now);
        // A refusal may come after a write: `JournalBehind` follows a saved result.
        if writes {
            self.refresh_views();
        }
        done
    }

    /// The store as the views read it, again; a failed read keeps the last good data.
    fn refresh_views(&mut self) {
        match self
            .division_ids()
            .and_then(|ids| ViewData::load(&self.store, ids, self.queue_mat))
        {
            Ok(data) => {
                if self.last_confirmed.as_ref().is_some_and(|last| {
                    data.bout_winner(last.division, last.key)
                        != last.outcome.map(|(winner, _)| winner)
                }) {
                    self.finished_board = None;
                    self.last_confirmed = None;
                }
                self.view_data = data.into();
            }
            Err(e) => {
                tracing::warn!("the screens keep their last data: the store could not be read: {e}")
            }
        }
    }

    fn apply_input(&mut self, input: Input, now: UnixMillis, phone: bool) -> Result<(), MatError> {
        if self.slot.kind() == DeviceKind::Hardware {
            if let Input::Judge { judge, button } = &input {
                if self.hybrid.is_overridden(*judge) {
                    self.expire_phone_points(now);
                    let merged = match self.hybrid.try_press(*judge, button.clone()) {
                        Ok(merged) => merged,
                        Err(reason) if phone => return Err(MatError::PhoneRejected(reason)),
                        Err(_) => return Ok(()),
                    };
                    if let Some(board) = &mut self.board {
                        board.record_operator(
                            now,
                            OperatorAction::Manual(ManualAction::Press(input)),
                        );
                    }
                    self.apply_merged_frame(merged, now);
                    return Ok(());
                }
                if phone {
                    return Err(MatError::PhoneRejected("judge_not_phone"));
                }
            }
            if phone {
                return Err(MatError::PhoneRejected("rachok_controls_timer"));
            }
        }
        let at = self.ticks(now);
        let manual = self.slot.kind() == DeviceKind::Manual;
        if phone {
            let output = self.slot.press_with_output(input.clone(), at)??;
            if let Some(reason) = output.iter().find_map(|o| match o {
                champ_bout::Output::Ignored { reason, .. } => Some(reason),
                _ => None,
            }) {
                // A delivered tap can still be refused by the rules. Don't
                // journal it as a manual action or consume the phone's sequence.
                return Err(MatError::PhoneRejected(match reason {
                    IgnoreReason::Paused => "scoring_paused",
                    IgnoreReason::Finished => "bout_finished",
                    IgnoreReason::NotInThisPhase => "wrong_phase",
                    IgnoreReason::NotInThisMode => "wrong_mode",
                    IgnoreReason::NotInTheseRules => "wrong_rules",
                    IgnoreReason::CancelledByRules => "cancelled_by_rules",
                    IgnoreReason::NothingToCancel => "nothing_to_cancel",
                    IgnoreReason::AtCap => "score_limit",
                    IgnoreReason::ExtraTimerActive => "extra_timer_active",
                    IgnoreReason::RuleTimerExhausted => "timer_exhausted",
                    IgnoreReason::BadValue => "bad_value",
                }));
            }
        } else {
            self.slot.press(input.clone(), at)??;
        }
        if manual {
            if let Some(board) = &mut self.board {
                board.record_operator(now, OperatorAction::Manual(ManualAction::Press(input)));
            }
        }
        Ok(())
    }

    pub fn with_remote_owner(mut self, paired: impl Fn(u16) -> bool + Send + 'static) -> Self {
        self.remote_owner = Some(Box::new(paired));
        self
    }

    fn owns_results(&self, division: DivisionId) -> Result<bool, MatError> {
        if self.queue_mat.is_none() && self.remote_owner.is_none() {
            return Ok(true);
        }
        let assigned = self.store.division_mat(division)?;
        Ok((self.queue_mat.is_none() || self.queue_mat == assigned)
            && !assigned
                .is_some_and(|mat| self.remote_owner.as_ref().is_some_and(|paired| paired(mat))))
    }

    fn apply(&mut self, cmd: MatCommand, now: UnixMillis) -> Result<(), MatError> {
        // Selection and the previous confirmation can outlive a LAN release.
        // Recheck the stored assignment even before the next view refresh.
        let writing = match &cmd {
            MatCommand::ShowOnBoard
            | MatCommand::ResumePanel { .. }
            | MatCommand::AwardVictory { .. }
            | MatCommand::ReopenBout { .. }
            | MatCommand::StartTeamMatch { .. }
            | MatCommand::ChooseTul { .. }
            | MatCommand::DrawTul { .. }
            | MatCommand::ConfirmTulDraw { .. } => self.selected().map(|(id, _)| id),
            MatCommand::SetStrike { division, .. }
            | MatCommand::OpenReround { division, .. }
            | MatCommand::SetScoredClosed { division, .. } => Some(*division),
            _ => None,
        };
        if let Some(division) = writing {
            if !self.owns_results(division)? {
                return Err(MatError::AssignedElsewhere);
            }
        }
        if let MatCommand::SelectDivision { division, .. }
        | MatCommand::SelectBout { division, .. }
        | MatCommand::ShowLeaders { division } = &cmd
        {
            if self.queue_mat.is_some() && !self.division_ids()?.contains(division) {
                return Err(
                    StoreError::NotFound(format!("division {} on this mat", division.0)).into(),
                );
            }
        }
        match cmd {
            MatCommand::SelectDivision {
                division,
                confirmed,
            } => {
                let key = self.next_bout_of(division)?;
                self.select(division, key, confirmed, now)
            }
            MatCommand::SelectBout {
                division,
                key,
                confirmed,
            } => self.select(division, Some(key), confirmed, now),
            MatCommand::ShowOnBoard => self.show_on_board(now),
            MatCommand::ConfirmResult { winner, by, target } => {
                self.confirm(winner, by, target, now)
            }
            MatCommand::AwardVictory { winner, by, target } => {
                self.award_victory(winner, by, target, now)
            }
            MatCommand::SetWinnerDisplay { visible } => {
                let finished = self
                    .finished_board
                    .as_mut()
                    .ok_or(MatError::WinnerDisplayUnavailable)?;
                finished.winner_visible = visible;
                Ok(())
            }
            MatCommand::UndoResult {
                confirmed,
                scope,
                target,
            } => {
                if !confirmed {
                    return Err(MatError::NeedsConfirmation);
                }
                self.undo(scope, target, now)?;
                self.finished_board = None;
                Ok(())
            }
            MatCommand::ReopenBout { key, confirmed } => {
                if !confirmed {
                    return Err(MatError::NeedsConfirmation);
                }
                self.reopen(key, now)?;
                self.finished_board = None;
                Ok(())
            }
            MatCommand::PhonePress {
                seat,
                attempt,
                input,
            } => {
                if seat.is_some_and(|s| !s.active()) {
                    return Err(MatError::PhoneRejected("seat_released"));
                }
                let active = match &input {
                    Input::Judge { judge, .. } => self.judge_attempt(*judge),
                    _ => self.phone_attempt(),
                }
                .ok_or(MatError::NotOnBoard)?;
                if active != attempt {
                    return Err(MatError::PhoneRejected("stale_attempt"));
                }
                if matches!(input, Input::Judge { .. }) {
                    if let Some(reason) = self.judge_block() {
                        return Err(MatError::PhoneRejected(reason));
                    }
                }
                self.apply_input(input, now, true)?;
                // A failed append can follow an already-applied press. The
                // phone must neither display success nor automatically retry.
                if !self.journal_writing() {
                    return Err(MatError::PhoneRejected("press_uncertain"));
                }
                Ok(())
            }
            MatCommand::Press(input) => self.apply_input(input, now, false),
            MatCommand::ManualEdit(edit) => self.edit(edit, now),
            MatCommand::SetTime(time) => {
                self.edit(Edit::Timer(time), now)?;
                self.hints.retain(|h| !matches!(h, Hint::SetTheTime { .. }));
                Ok(())
            }
            MatCommand::RuleTimer { kind, side } => {
                self.rule_clock
                    .start(kind, side)
                    .map_err(MatError::RuleTimer)?;
                self.rule_second_at = Some(now);
                self.rule_paused_at = None;
                self.persist_rule_clock();
                Ok(())
            }
            MatCommand::SetRuleTimerPaused { paused } => {
                if paused && !self.rule_clock.paused() && self.rule_clock.active().is_some() {
                    self.pump(now);
                    self.rule_paused_at = Some(now);
                } else if !paused {
                    if let (Some(paused_at), Some(started)) =
                        (self.rule_paused_at.take(), self.rule_second_at)
                    {
                        self.rule_second_at = Some(UnixMillis(
                            started
                                .0
                                .saturating_add(now.0.saturating_sub(paused_at.0).max(0)),
                        ));
                    }
                }
                self.rule_clock.set_paused(paused);
                self.persist_rule_clock();
                Ok(())
            }
            MatCommand::StopRuleTimer => {
                self.pump(now);
                self.rule_clock.stop();
                self.rule_second_at = None;
                self.rule_paused_at = None;
                self.persist_rule_clock();
                Ok(())
            }
            MatCommand::CaptureTul => self.capture_tul(now),
            MatCommand::ChooseTul {
                pass_no,
                tul,
                selection,
            } => self.choose_tul(pass_no, tul, selection, now),
            MatCommand::DrawTul { pass_no, seed } => {
                let options = self
                    .tul_picker()
                    .into_iter()
                    .find(|choice| choice.pass_no == pass_no)
                    .ok_or(MatError::TulUnavailable)?;
                let draw = champ_core::draw_meeting_tul(&options.available, &[], seed)
                    .ok_or(MatError::TulUnavailable)?;
                self.choose_tul(pass_no, draw.tul, TulSelection::Drawn { seed }, now)
            }
            MatCommand::PreviewTulDraw { pass_no, seed } => {
                let (division, key) = self.selected_bout()?;
                let options = self
                    .tul_picker()
                    .into_iter()
                    .find(|choice| choice.pass_no == pass_no)
                    .ok_or(MatError::TulUnavailable)?;
                let draw = champ_core::draw_meeting_tul(&options.available, &[], seed)
                    .ok_or(MatError::TulUnavailable)?;
                self.tul_draw_preview = Some((
                    division,
                    key,
                    ChosenTul {
                        pass_no,
                        tul: draw.tul,
                        selection: TulSelection::Drawn { seed },
                    },
                ));
                Ok(())
            }
            MatCommand::ConfirmTulDraw { pass_no } => {
                let draw = self
                    .previewed_tul(pass_no)
                    .cloned()
                    .ok_or(MatError::TulUnavailable)?;
                self.choose_tul(pass_no, draw.tul, draw.selection, now)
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
                if self.board.is_some() || crate::device_mode(&d)? != Mode::TeamSparring {
                    return Err(MatError::TeamSetupUnavailable);
                }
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
            MatCommand::TeamBoutFighters { fight, red, blue } => {
                let board = self.board.as_ref().ok_or(MatError::NotOnBoard)?;
                if board.setup.mode != Mode::TeamSparring
                    || !(1..=champ_core::TEAM_REGULAR_BOUTS).contains(&fight)
                {
                    return Err(MatError::TeamSetupUnavailable);
                }
                if board.writer.is_none() {
                    return Err(MatError::JournalNotWriting);
                }
                let (d, bracket) = self.load_bracket(board.division)?;
                self.check_team_pair(&d, &bracket, board.key, red, blue)?;
                if board.journal.team_bout_fighters(fight) == Some((red.0, blue.0)) {
                    return Ok(());
                }
                let board = self.board.as_mut().ok_or(MatError::NotOnBoard)?;
                board.record_operator(
                    now,
                    OperatorAction::TeamBoutFighters {
                        fight,
                        red: red.0,
                        blue: blue.0,
                    },
                );
                if board.writer.is_none() {
                    return Err(MatError::JournalNotWriting);
                }
                Ok(())
            }
            MatCommand::ExtraBoutFighters { red, blue } => {
                let board = self.board.as_mut().ok_or(MatError::NotOnBoard)?;
                if board.setup.mode != Mode::TeamSparring {
                    return Err(MatError::TeamSetupUnavailable);
                }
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
                expected_revision,
            } => {
                let payload = Payload::Strike {
                    entrant,
                    round_no,
                    strike_no,
                    result: &result,
                }
                .json()?;
                let prefix = format!("{}-strike-{round_no}-{}-{strike_no}", division.0, entrant.0);
                let head = format!("{prefix}-");
                let existing_rows: Vec<OutboxItem> = self
                    .store
                    .load_outbox()?
                    .into_iter()
                    .filter(|row| {
                        row.id
                            .strip_prefix(&head)
                            .is_some_and(|n| n.parse::<u32>().is_ok())
                    })
                    .collect();
                if let Some(exp) = expected_revision {
                    let cur = existing_rows.len() as u64;
                    if exp < cur {
                        if existing_rows
                            .last()
                            .is_some_and(|last| last.payload_json == payload)
                        {
                            return Ok(());
                        }
                        return Err(MatError::StaleTarget);
                    }
                }
                let id = match existing_rows.last() {
                    Some(last) if last.payload_json == payload => last.id.clone(),
                    _ => format!("{head}{}", existing_rows.len() + 1),
                };
                let row = scored_row(id, division, strike_no, payload, now);
                self.store.set_strike(
                    division,
                    entrant,
                    round_no,
                    strike_no,
                    result,
                    Some(&row),
                )?;
                Ok(())
            }
            MatCommand::OpenReround {
                division,
                contested_place,
                basis,
                target_boards,
            } => {
                let payload = Payload::Reround {
                    contested_place,
                    basis: &basis,
                    target_boards,
                }
                .json()?;
                let prefix = format!("{}-reround-{contested_place}", division.0);
                let id = self.scored_row_id(&prefix, &payload)?;
                let row = scored_row(id, division, 0, payload, now);
                self.store.open_scored_reround(
                    division,
                    contested_place,
                    basis,
                    target_boards,
                    Some(&row),
                )?;
                Ok(())
            }
            MatCommand::SetScoredClosed { division, closed } => {
                let payload = Payload::ScoredClosed { closed }.json()?;
                let prefix = format!("{}-scored-closed", division.0);
                let id = self.scored_row_id(&prefix, &payload)?;
                let row = scored_row(id, division, 0, payload, now);
                self.store.set_scored_closed(division, closed, Some(&row))?;
                Ok(())
            }
            MatCommand::ShowLeaders { division } => {
                if self.selected() != Some((division, None)) || !self.view_data.is_scored(division)
                {
                    return Err(MatError::ScoredNotSelected);
                }
                self.finished_board = None;
                self.leaders_on_board = Some(division);
                Ok(())
            }
            MatCommand::SwitchDevice(choice) => self.switch_device(choice, now),
            MatCommand::RetryPanelSetup { attempt } => self.retry_panel_setup(attempt),
            MatCommand::SetJudgeSource { judge, source } => {
                self.change_source(judge, source, None, now)
            }
            MatCommand::ConfirmJudgeSource(change) => {
                self.change_source(change.judge, change.source, Some(change), now)
            }
            MatCommand::PhoneDisconnected(seat) => {
                for judge in JudgeId::ALL {
                    if seat.is_some_and(|id| id != judge) || !self.hybrid.is_overridden(judge) {
                        continue;
                    }
                    match self.change_source(judge, JudgeSource::Default, None, now) {
                        Err(MatError::JudgeScoreChanged) => {
                            let hint = Hint::PhoneDisconnected { judge };
                            if !self.hints.contains(&hint) {
                                self.hints.push(hint);
                            }
                        }
                        other => other?,
                    }
                }
                Ok(())
            }
            MatCommand::ClearHybridOverrides => {
                // Preflight every seat before mutating any of them, including on server shutdown.
                if self
                    .source_changes()
                    .iter()
                    .any(|change| change.source == JudgeSource::Default)
                {
                    tracing::warn!("hybrid reset blocked: scores differ, review each seat");
                    return Err(MatError::JudgeScoreChanged);
                }
                for judge in JudgeId::ALL {
                    self.change_source(judge, JudgeSource::Default, None, now)?;
                }
                Ok(())
            }
            MatCommand::TakeOverManually => self.take_over(now),
            MatCommand::ResumePanel { attempt } => self.resume_panel(attempt, now),
            MatCommand::Refresh => {
                self.refresh_views();
                let local = self.division_ids()?;
                if let Some(last) = &self.last_confirmed {
                    // A received ruling may replace the confirmation even if the winner's
                    // side is the same. Keep Undo tied to its original journal.
                    if !local.contains(&last.division)
                        || !self.owns_results(last.division)?
                        || self
                            .standing_rows(
                                last.division,
                                last.key,
                                Some(&journal_name(&last.path)),
                            )?
                            .is_empty()
                    {
                        self.finished_board = None;
                        self.last_confirmed = None;
                    }
                }
                if self.board.is_none() {
                    let allowed = match self.selected() {
                        Some((division, key)) => {
                            let owns = local.contains(&division) && self.owns_results(division)?;
                            if !owns {
                                false
                            } else if let Some(bout_key) = key {
                                self.load_bracket(division).ok().is_some_and(|(_, b)| {
                                    b.bout(bout_key).is_ok_and(|bout| bout.winner.is_none())
                                        && matches!(
                                            b.bout_entrants(bout_key),
                                            Ok((Some(_), Some(_)))
                                        )
                                })
                            } else {
                                true
                            }
                        }
                        None => false,
                    };
                    if !allowed {
                        self.select_next(now)?;
                    } else {
                        // A transferred semi-final can bring in a clock even if
                        // this mat had no rest period before synchronization.
                        self.queue_plan = self.next_selection(now)?;
                    }
                }
                Ok(())
            }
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
    /// reopens a failed journal a second after the failure; never blocks except for the journal's
    /// flush. A device that sends faster than the session journals keeps it here: the worker
    /// pumps with `pump_within`.
    pub fn pump(&mut self, now: UnixMillis) -> Pumped {
        self.pump_within(now, None)
    }

    /// As `pump`, the device's events taken for at most `budget` (at least one); `Pumped::more`
    /// says when some wait for the next call.
    pub fn pump_within(&mut self, now: UnixMillis, budget: Option<std::time::Duration>) -> Pumped {
        let mut pumped = Pumped::default();
        let began = std::time::Instant::now();
        if let Some(board) = &mut self.board {
            pumped.changed |= board.retry_writer(now);
        }
        let waiting = self.behind.len();
        self.behind.retain_mut(|b| !b.retry_writer(now));
        pumped.changed |= self.behind.len() != waiting;
        let at = self.ticks(now);
        pumped.changed |= self.expire_phone_points(now);
        self.slot.advance(at);
        let mut rule_steps = 0u32;
        while let Some(started) = self.rule_second_at {
            if self.rule_clock.paused() {
                break;
            }
            if self.rule_clock.active().is_none() {
                self.rule_second_at = None;
                break;
            }
            if now.0.saturating_sub(started.0) < MILLIS_PER_SECOND {
                break;
            }
            self.rule_clock.on_second();
            self.rule_second_at = Some(UnixMillis(started.0.saturating_add(MILLIS_PER_SECOND)));
            pumped.changed = true;
            rule_steps += 1;
            // Guard against wall-clock jumps forward spinning forever.
            if rule_steps >= 600 {
                self.rule_second_at = Some(now);
                break;
            }
        }
        if rule_steps > 0 {
            self.persist_rule_clock();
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
                    let was_lost = self.link_lost;
                    match link {
                        LinkEvent::Lost => self.link_lost = true,
                        LinkEvent::Connected(_) => self.link_lost = false,
                        LinkEvent::Restarted => {}
                    }
                    let restarted = link == LinkEvent::Restarted;
                    if restarted || link == LinkEvent::Lost {
                        self.panel_resume.fresh = None;
                        self.panel_resume.after_loss = true;
                    }
                    if let Some(board) = &mut self.board {
                        if restarted || was_lost != self.link_lost {
                            board.phone_attempt = next_phone_attempt();
                        }
                        let record = board.journal.record_link(now, link).clone();
                        board.write(record);
                    }
                    if restarted {
                        self.on_restart();
                    }
                }
                DeviceEvent::Raw(raw) => {
                    if let Some(board) = &mut self.board {
                        let record = board.journal.record_device_raw(now, raw).clone();
                        board.write(record);
                    }
                }
            }
            if budget.is_some_and(|budget| began.elapsed() >= budget) {
                pumped.more = true;
                break;
            }
        }
        pumped.changed |= self.sync_panel_status();
        if pumped.changed {
            self.refresh_prompts();
        }
        pumped
    }

    // ---- selection ----

    fn ticks(&self, now: UnixMillis) -> Ticks {
        Ticks(u64::try_from(now.0.saturating_sub(self.epoch.0) / MILLIS_PER_TICK).unwrap_or(0))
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

    pub(crate) fn previewed_tul(&self, pass_no: u8) -> Option<&ChosenTul> {
        let (division, key) = self.selected_bout().ok()?;
        let (draft_division, draft_key, draw) = self.tul_draw_preview.as_ref()?;
        (division == *draft_division && key == *draft_key && pass_no == draw.pass_no)
            .then_some(draw)
    }

    fn choose_tul(
        &mut self,
        pass_no: u8,
        tul: TulName,
        selection: TulSelection,
        now: UnixMillis,
    ) -> Result<(), MatError> {
        let (division, key) = self.selected_bout()?;
        let (d, mut bracket) = self.load_bracket(division)?;
        if d.discipline != Discipline::Tul
            || !self
                .tul_picker()
                .iter()
                .any(|choice| choice.pass_no == pass_no && choice.available.contains(&tul))
        {
            return Err(MatError::TulUnavailable);
        }
        if let Some(board) = &mut self.board {
            board.record_operator(
                now,
                OperatorAction::TulChosen {
                    number: pass_no,
                    name: tul.0.clone(),
                    selection: tul_choice(selection),
                },
            );
            self.chosen_tuls.retain(|t| t.pass_no != pass_no);
            self.chosen_tuls.push(ChosenTul {
                pass_no,
                tul,
                selection,
            });
        } else {
            bracket.plan_tul(
                key,
                PlannedTul {
                    pass_no,
                    tul,
                    selection,
                },
            )?;
            self.store.save_division(&d, Some(&bracket), None)?;
        }
        if self.previewed_tul(pass_no).is_some() {
            self.tul_draw_preview = None;
        }
        Ok(())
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

    fn division_ids(&self) -> Result<Vec<DivisionId>, StoreError> {
        match self.queue_mat {
            Some(mat) => self.store.list_divisions_on_mat(mat),
            None => self.store.list_divisions(),
        }
    }

    fn next_selection(&self, now: UnixMillis) -> Result<crate::queue::Selection, StoreError> {
        crate::queue::plan(
            &self.store,
            &self.division_ids()?,
            self.queue_mat,
            self.selected.as_ref().map(|s| s.division),
            now,
            self.remote_owner.as_deref(),
        )
    }

    fn select_next(&mut self, now: UnixMillis) -> Result<(), MatError> {
        self.queue_plan = self.next_selection(now)?;
        if let Some((id, key)) = self.queue_plan.next {
            self.set_selected(id, Some(key));
        } else {
            self.selected = None;
            self.tul_draw_preview = None;
            self.chosen_tuls.clear();
            self.leaders_on_board = None;
        }
        Ok(())
    }

    fn update_rest_after_correction(&mut self, now: UnixMillis) {
        // The bracket was already committed. A failed refresh must not cause
        // a second attempt to cancel the same result.
        self.queue_plan = match self.next_selection(now) {
            Ok(next) => next,
            Err(error) => {
                tracing::warn!("could not recalculate rest after correction: {error}");
                crate::queue::Selection::default()
            }
        };
    }

    pub(crate) fn extra_pair(&self) -> Option<crate::queue::ExtraPair> {
        let (id, key) = self.queue_plan.next?;
        if self.board.is_none() && self.selected() == Some((id, Some(key))) {
            self.queue_plan.extra
        } else {
            None
        }
    }

    pub(crate) fn final_recovery(&self) -> Option<crate::queue::FinalRecovery> {
        let plan = self.queue_plan.recovery?;
        let (id, key) = self.selected()?;
        if self.board.is_some() {
            return None;
        }
        ((id == plan.division && key == Some(plan.final_bout))
            || (plan.interlude == Some(id) && key == plan.interlude_bout))
            .then_some(plan)
    }

    fn set_selected(&mut self, division: DivisionId, key: Option<BoutKey>) {
        let same = self
            .selected
            .as_ref()
            .is_some_and(|s| s.division == division && s.key == key);
        if !same {
            self.off_board_revision = next_phone_attempt();
            self.tul_draw_preview = None;
            self.chosen_tuls.clear();
            self.leaders_on_board = None;
        }
        self.selected = Some(Selected { division, key });
    }

    /// Takes the bout off the board unless something was played on it.
    fn leave_board(&mut self) -> Result<(), MatError> {
        if self.bout_played() {
            return Err(MatError::BoutRunning);
        }
        self.drop_board()
    }

    /// Closes the bout's journal and forgets what was shown with it.
    fn drop_board(&mut self) -> Result<(), MatError> {
        self.off_board_revision = next_phone_attempt();
        self.cancel_panel_setup();
        for hint in &self.hints {
            if let Hint::PhoneDisconnected { judge } = hint {
                self.hybrid.set_source(*judge, JudgeSource::Default);
                tracing::info!(
                    judge = judge.number(),
                    "disconnected phone released at bout close"
                );
            }
        }
        if self.board.take().is_some() {
            self.store.save_mat_state(None)?;
        }
        self.hints.clear();
        self.prompts.clear();
        self.dismissed.clear();
        self.restarted = None;
        self.panel_resume = Default::default();
        Ok(())
    }

    fn select(
        &mut self,
        division: DivisionId,
        key: Option<BoutKey>,
        confirmed: bool,
        now: UnixMillis,
    ) -> Result<(), MatError> {
        if let (Some(board), Some(key)) = (&self.board, key) {
            if board.division == division && board.key == key {
                return Ok(());
            }
        }
        // Validate the target division and bout before dropping the active board (MAT-04).
        if let Some(target_key) = key {
            let (_, bracket) = self.load_bracket(division)?;
            let bout = bracket.bout(target_key)?;
            if self.board.is_some()
                && bout.winner.is_none()
                && !matches!(bracket.bout_entrants(target_key)?, (Some(_), Some(_)))
            {
                return Err(MatError::Setup(SetupMapError::BoutNotReady));
            }
        }
        match &mut self.board {
            Some(board) if self.restarted.is_some() || board.played() => {
                if !confirmed {
                    return Err(MatError::NeedsConfirmation);
                }
                board.record_operator(now, OperatorAction::ResultCancelled);
                self.drop_board()?;
            }
            _ => self.leave_board()?,
        }
        self.set_selected(division, key);
        Ok(())
    }

    // ---- the board ----

    fn build_setup(&self, division: DivisionId, key: BoutKey) -> Result<BoutSetup, MatError> {
        let (d, b) = self.load_bracket(division)?;
        if b.bout(key)?.winner.is_some() {
            return Err(champ_core::BracketError::AlreadyDecided(key).into());
        }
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
        if self.queue_mat.is_some() && !self.division_ids()?.contains(&division) {
            return Err(
                StoreError::NotFound(format!("division {} on this mat", division.0)).into(),
            );
        }
        if let Some(board) = &self.board {
            if board.division == division && board.key == key {
                return Ok(());
            }
        }
        let setup = self.build_setup(division, key)?;
        self.leave_board()?;

        if matches!(setup.mode, Mode::Tul | Mode::TeamTul) {
            let (_, bracket) = self.load_bracket(division)?;
            let mut plans: Vec<_> = bracket.bout(key)?.planned_tuls.iter().collect();
            plans.sort_by_key(|plan| plan.pass_no);
            let mut reserved = HashSet::new();
            self.chosen_tuls = plans
                .into_iter()
                .filter(|plan| reserved.insert(plan.tul.0.to_lowercase()))
                .map(|plan| ChosenTul {
                    pass_no: plan.pass_no,
                    tul: plan.tul.clone(),
                    selection: plan.selection,
                })
                .collect();
        }

        let board = self.new_board(division, key, setup.clone(), now);
        let path = board.path.clone();
        self.rule_clock = RuleClock::new();
        self.rule_second_at = None;
        self.rule_paused_at = None;
        let _ = self.store.save_rule_clock(None);
        self.board = Some(board);
        // The tracker does not repeat unchanged ready frames. Reuse an
        // idle hybrid board from the raw panel, never the merged phone cards.
        let initial = if self.slot.kind() == DeviceKind::Hardware && self.hybrid.any_overridden() {
            self.hybrid.last_base().filter(|base| {
                self.frame
                    .as_ref()
                    .is_some_and(|shown| shown.mode == base.mode && board_idle(shown))
            })
        } else {
            self.frame.as_ref()
        }
        .cloned();
        self.hybrid.reset_bout();
        self.finished_board = None;
        self.leaders_on_board = None;
        self.hints.clear();
        self.send_setup(&setup);
        if let Some(frame) = initial {
            self.on_frame(frame, now);
        } else {
            self.refresh_hints();
        }
        self.save_on_board(division, key, path)
    }

    /// A new journal for the bout: its setup, the selection and the tuls chosen for it.
    fn new_board(
        &self,
        division: DivisionId,
        key: BoutKey,
        setup: BoutSetup,
        now: UnixMillis,
    ) -> OnBoard {
        let mut journal = Journal::new();
        journal.record_setup(now, setup.clone());
        journal.record_operator(
            now,
            OperatorAction::BoutSelected {
                bout_number: setup.bout_number,
            },
        );
        // Seats paired before ShowOnBoard (or retained from the previous bout)
        // have no in-bout source change for crash recovery to replay.
        for judge in JudgeId::ALL {
            if self.hybrid.is_overridden(judge) {
                journal.record_operator(
                    now,
                    OperatorAction::JudgeSourceChanged {
                        judge,
                        phone: true,
                        before: None,
                        after: None,
                    },
                );
            }
        }
        if self.explicit_hardware_tul
            && setup.mode == Mode::Tul
            && self.slot.kind() == DeviceKind::Hardware
        {
            journal.record_operator(now, OperatorAction::TulCaptureStarted);
        }
        for chosen in &self.chosen_tuls {
            journal.record_operator(
                now,
                OperatorAction::TulChosen {
                    number: chosen.pass_no,
                    name: chosen.tul.0.clone(),
                    selection: tul_choice(chosen.selection),
                },
            );
        }
        self.start_board(division, key, setup, journal, now)
    }

    /// The bout on the board in a new journal file, which gets every record of `journal` first.
    fn start_board(
        &self,
        division: DivisionId,
        key: BoutKey,
        setup: BoutSetup,
        journal: Journal,
        now: UnixMillis,
    ) -> OnBoard {
        let (path, writer) = create_journal(
            &self.journals.join(division.0.to_string()),
            setup.bout_number,
            now,
        );
        let failed_at = writer.is_none().then_some(now);
        let mut board = OnBoard {
            phone_attempt: next_phone_attempt(),
            division,
            key,
            setup,
            path,
            gate_open: journal.last_state().is_some(),
            extra_fighters: named_extra_fighters(&journal),
            journal: Journal::new(),
            writer,
            failed_at,
            resumed: false,
            damaged: None,
        };
        board.journal = journal;
        let records = board.journal.records().to_vec();
        for record in records {
            board.write(record);
        }
        board
    }

    fn persist_rule_clock(&mut self) {
        if self.board.is_none() {
            return;
        }
        if let Ok(json) = serde_json::to_string(&self.rule_clock) {
            let _ = self.store.save_rule_clock(Some(&json));
        }
    }

    fn save_on_board(
        &mut self,
        division: DivisionId,
        key: BoutKey,
        journal_path: PathBuf,
    ) -> Result<(), MatError> {
        // Relative to the journals folder, so that a tournament moved to another laptop resumes
        // (spec 4.4); absolute only for a journal outside it.
        let journal_path = journal_path
            .strip_prefix(&self.journals)
            .map(Path::to_path_buf)
            .unwrap_or(journal_path);
        self.store.save_mat_state(Some(&MatState {
            division,
            bout: key,
            journal_path,
            on_board: true,
        }))?;
        Ok(())
    }

    /// The journal a stored `MatState` names: relative to the journals folder; an absolute one
    /// that is not there (stored before paths were relative, the folder since moved) is looked
    /// for by its name in the division's folder.
    fn stored_journal(&self, division: DivisionId, stored: &Path) -> PathBuf {
        if stored.is_relative() {
            return self.journals.join(stored);
        }
        let in_folder = stored
            .file_name()
            .map(|name| self.journals.join(division.0.to_string()).join(name));
        match in_folder {
            Some(path) if !stored.exists() && path.exists() => path,
            _ => stored.to_path_buf(),
        }
    }

    // ---- after a restart of the program ----

    fn journal_path_of(&self, row: &OutboxItem) -> PathBuf {
        self.journals
            .join(row.division.0.to_string())
            .join(&row.journal)
    }

    /// Every standing result whose journal the confirmation never reached (a crash inside the
    /// confirmation, or a journal left behind by a failed write) gets it from its row. A journal
    /// that cannot be written now stays behind, retried by `pump`, and the mat opens all the same.
    fn complete_journals(&mut self, now: UnixMillis) -> Result<(), MatError> {
        let outbox = self.store.load_outbox()?;
        // A cancellation is saved before its journal record: a crash between the two leaves the
        // journal confirmed while the outbox has taken the result back.
        for row in recovery::cancelled_journals(&outbox) {
            let path = self.journal_path_of(row);
            if let Err(e) = recovery::complete_cancellation(&path, now) {
                tracing::warn!(
                    "the journal {} lacks its cancellation and cannot be written now: {e}",
                    path.display()
                );
            }
        }
        for row in recovery::standing_results(&outbox) {
            let Some(outcome) = recovery::confirmation_of(&row.payload_json) else {
                continue;
            };
            let path = self.journal_path_of(row);
            let Err((journal, e)) = recovery::complete_confirmation(&path, outcome, now) else {
                continue;
            };
            tracing::warn!(
                "the journal {} lacks its confirmation and cannot be written now: {e}",
                path.display()
            );
            let Some(setup) = journal.setup().cloned() else {
                continue;
            };
            self.behind.push(OnBoard {
                phone_attempt: next_phone_attempt(),
                division: row.division,
                key: row.bout,
                setup,
                path,
                journal,
                writer: None,
                failed_at: Some(now),
                gate_open: true,
                extra_fighters: None,
                resumed: false,
                damaged: None,
            });
        }
        Ok(())
    }

    /// The newest result of the outbox that still stands, with its journal; the winner and ground
    /// from the journal, or from the row when the journal lacks them.
    fn recover_last_confirmed(&self) -> Result<Option<Confirmed>, MatError> {
        let mut outbox = self.store.load_outbox()?;
        if self.queue_mat.is_some() {
            let ids = self.division_ids()?;
            outbox.retain(|row| ids.contains(&row.division));
        }
        let Some(row) = recovery::last_result(&outbox).filter(|row| {
            // A secretary's award has no device journal or locally undoable confirmation.
            !row.id.starts_with("protest-")
        }) else {
            return Ok(None);
        };
        let path = self.journal_path_of(row);
        let has_local_journal =
            !row.journal.is_empty() && !row.journal.contains(['/', '\\', ':']) && path.is_file();
        if !has_local_journal && self.store.is_foreign_result_receipt(&row.id)? {
            return Ok(None);
        }
        let carried = recovery::confirmation_of(&row.payload_json);
        Ok(Some(Confirmed {
            division: row.division,
            key: row.bout,
            outcome: recovery::confirmed_in(&path).or(carried),
            base: self.seq_base(row.division, row.bout, &row.journal)?,
            path,
        }))
    }

    /// The bout of `state` back on the board, nothing sent to the box:
    /// - its result saved (outbox rows of its journal: the crash came inside the confirmation):
    ///   not put back, the mat state cleared; cancelled in the journal: not put back either;
    /// - its journal read: appended to from the next frame, a torn tail dropped, a power cut not
    ///   taken over offered again;
    /// - its journal damaged (kept under a new name) or missing: a new journal for the bout from
    ///   the good records before the damage. The gate stays as those records leave it.
    fn resume(&mut self, state: MatState, now: UnixMillis) -> Result<(), MatError> {
        let (division, key) = (state.division, state.bout);
        let path = self.stored_journal(division, &state.journal_path);
        let name = journal_name(&path);
        let saved = self
            .store
            .load_outbox()?
            .iter()
            .any(|i| i.division == division && i.bout == key && i.journal == name);
        if saved {
            // `complete_journals`, run first by `open`, has given the journal its confirmation.
            self.store.save_mat_state(None)?;
            return self.select_next(now);
        }
        let found = recovery::find_journal(&path);
        let cancelled = match &found {
            Found::Read { journal, .. } | Found::Damaged { journal, .. } => {
                recovery::last_word(journal) == Some(None)
            }
            Found::Missing => false,
        };
        if cancelled {
            self.store.save_mat_state(None)?;
            self.set_selected(division, Some(key));
            return Ok(());
        }
        let (journal, writer) = match found {
            Found::Read { journal, writer } => (journal, writer),
            Found::Damaged { journal, damaged } => {
                return self.resume_anew(division, key, journal, Some(damaged), now)
            }
            Found::Missing => {
                let missing = DamagedJournal {
                    kept: path,
                    lost_from: Some(0),
                };
                return self.resume_anew(division, key, Journal::new(), Some(missing), now);
            }
        };
        let Some(setup) = journal.setup().cloned() else {
            return self.resume_anew(division, key, Journal::new(), None, now);
        };
        let (writer, failed_at) = match writer {
            Ok(writer) => (Some(writer), None),
            Err(_) => (None, Some(now)),
        };
        let board = OnBoard {
            phone_attempt: next_phone_attempt(),
            division,
            key,
            setup,
            path,
            gate_open: journal.last_state().is_some(),
            extra_fighters: named_extra_fighters(&journal),
            journal,
            writer,
            failed_at,
            resumed: true,
            damaged: None,
        };
        self.put_back(board, now)
    }

    /// The bout in a new journal after its own was lost: the good records of the old one, or a
    /// fresh start when they hold no setup.
    fn resume_anew(
        &mut self,
        division: DivisionId,
        key: BoutKey,
        kept: Journal,
        damaged: Option<DamagedJournal>,
        now: UnixMillis,
    ) -> Result<(), MatError> {
        let Ok(setup) = self.build_setup(division, key) else {
            // The bout is no longer there to be played.
            self.store.save_mat_state(None)?;
            return self.select_next(now);
        };
        let mut board = match kept.setup().cloned() {
            Some(setup) => self.start_board(division, key, setup, kept, now),
            None => self.new_board(division, key, setup, now),
        };
        board.resumed = true;
        board.damaged = damaged;
        let path = board.path.clone();
        self.put_back(board, now)?;
        self.save_on_board(division, key, path)
    }

    /// The resumed bout on the board, with the device going on from its journal: the box's
    /// tracker seeded with it, manual entry taking over, the emulator restored. A power cut the
    /// journal holds and nobody took over is offered again.
    fn put_back(&mut self, board: OnBoard, now: UnixMillis) -> Result<(), MatError> {
        let setup = board.setup.clone();
        let tuls = chosen_tuls(&board.journal);
        let pending = recovery::pending_restart(&board.journal);
        self.panel_resume = panel_resume::PanelResume::replay(&board.journal);
        if self.slot.kind() == DeviceKind::Hardware {
            self.hybrid = HybridOverlay::replay(&board.journal);
        }
        self.frame = board.journal.last_state().cloned();
        self.set_selected(board.division, Some(board.key));
        self.chosen_tuls = tuls;
        self.board = Some(board);
        if let Ok(Some(raw)) = self.store.load_rule_clock() {
            if let Ok(clock) = serde_json::from_str::<RuleClock>(&raw) {
                if clock.active().is_some() {
                    self.rule_second_at = Some(now);
                    self.rule_paused_at = clock.paused().then_some(now);
                } else {
                    self.rule_second_at = None;
                    self.rule_paused_at = None;
                }
                self.rule_clock = clock;
            }
        }
        // After a cut not taken over, the journal's last board is the blank power-on board: the
        // board to go on from is the one before the cut.
        let last = match &pending {
            Some((state, _)) => Some(state.clone()),
            None => self.journal().and_then(Journal::last_state).cloned(),
        };
        self.restarted = pending;
        match self.slot.kind() {
            // The offer stands as it did before the program stopped.
            DeviceKind::Hardware => {
                for judge in JudgeId::ALL {
                    if self.hybrid.is_overridden(judge) {
                        self.hints.push(Hint::PhoneDisconnected { judge });
                    }
                }
                self.open_hardware(&setup)?;
            }
            // Taken over from the board before the cut, which answers the offer.
            DeviceKind::Manual => self.take_over(now)?,
            // The emulator takes a restore, as `on_restart` sends a box that takes one: no offer.
            DeviceKind::Emulator => {
                let mut emulator = Emulator::new(setup).map_err(setup_error)?;
                emulator.power_on(self.ticks(now));
                drain(&mut emulator);
                if let Some(last) = last {
                    emulator.command(DeviceCommand::RestoreState(last))?;
                }
                self.slot = DeviceSlot::Emulator(emulator);
                self.restarted = None;
                self.settle_device(now);
            }
        }
        self.refresh_hints();
        Ok(())
    }

    /// A device just put in the slot: its link news are taken, and only its last board is shown
    /// and journaled, so that the blank board a new device starts with never comes between the
    /// bout's boards.
    fn settle_device(&mut self, now: UnixMillis) {
        let mut last = None;
        for event in drain(self.slot.device()) {
            match event {
                DeviceEvent::State(state) => last = Some(state),
                DeviceEvent::Link(LinkEvent::Lost) => self.link_lost = true,
                DeviceEvent::Link(LinkEvent::Connected(_)) => self.link_lost = false,
                DeviceEvent::Link(LinkEvent::Restarted)
                | DeviceEvent::Sound(_)
                | DeviceEvent::Raw(_) => {}
            }
        }
        if let Some(state) = last {
            self.on_frame(state, now);
        }
    }

    /// A refusal by the device is a hint, never an error: the operator sets the box by hand.
    fn send_setup(&mut self, setup: &BoutSetup) {
        self.hints
            .retain(|hint| !matches!(hint, Hint::SetupNotSent(_) | Hint::PanelSetup { .. }));
        let device = self.slot.device();
        if !device.capabilities().accepts_setup {
            return;
        }
        if let Err(e) = device.command(DeviceCommand::SetupBout(setup.clone())) {
            self.hints.push(Hint::SetupNotSent(e));
        }
        self.sync_panel_status();
    }

    fn cancel_panel_setup(&mut self) {
        if let DeviceSlot::Hardware(panel) = &self.slot {
            panel.cancel_setup();
        }
        self.hints
            .retain(|hint| !matches!(hint, Hint::PanelSetup { .. }));
    }

    /// Driver events (including write failures) can arrive without a single incoming frame.
    fn panel_status(&self) -> Option<Hint> {
        let board = self.board.as_ref()?;
        let DeviceSlot::Hardware(panel) = &self.slot else {
            return None;
        };
        let status = panel.setup_status();
        if status == SetupStatus::Idle {
            return None;
        }
        let failed = matches!(
            status,
            SetupStatus::WriteFailed | SetupStatus::Uncertain | SetupStatus::Refused
        );
        let retry =
            (failed && self.restarted.is_none() && !board.played() && !board.started_sparring())
                .then_some(board.phone_attempt);
        if status == SetupStatus::Written && board.played() {
            return None;
        }
        Some(Hint::PanelSetup {
            status,
            retry,
            category: panel.setup_category(),
        })
    }

    fn sync_panel_status(&mut self) -> bool {
        let current = self.panel_status();
        if self
            .hints
            .iter()
            .find(|h| matches!(h, Hint::PanelSetup { .. }))
            == current.as_ref()
        {
            return false;
        }
        self.hints.retain(|h| !matches!(h, Hint::PanelSetup { .. }));
        if let Some(hint) = current {
            self.hints.retain(|h| !matches!(h, Hint::SetupNotSent(_)));
            self.hints.push(hint);
        }
        true
    }

    fn retry_panel_setup(&mut self, attempt: u64) -> Result<(), MatError> {
        if !matches!(self.panel_status(), Some(Hint::PanelSetup { retry: Some(active), .. }) if active == attempt)
        {
            return Err(MatError::SetupRetryUnavailable);
        }
        // Never replay cached bytes, a previous selection, or the default setup.
        let board = self.board.as_mut().ok_or(MatError::NotOnBoard)?;
        let setup = board.setup.clone();
        board.phone_attempt = next_phone_attempt();
        self.send_setup(&setup);
        Ok(())
    }

    pub fn hybrid_config(&self) -> HybridConfig {
        self.hybrid.config()
    }

    fn tul_result_on_panel(&self) -> bool {
        self.board.is_some()
            && self.slot.kind() == DeviceKind::Hardware
            && self.hybrid.last_base().is_some_and(|s| {
                matches!(s.mode, Mode::Tul | Mode::TeamTul)
                    && s.timer.minutes == 0
                    && s.timer.seconds >= TUL_RESULT_STAGE
            })
    }

    fn source_change(&self, judge: JudgeId, source: JudgeSource) -> Option<JudgeSourceChange> {
        let attempt = self.judge_attempt(judge)?;
        if self.slot.kind() != DeviceKind::Hardware
            || (source == JudgeSource::Phone && self.tul_result_on_panel())
        {
            return None;
        }
        let mut preview = self.hybrid.clone();
        let next = preview.set_source(judge, source)?;
        // A mode selector can temporarily display an unrelated frame in self.frame.
        // Compare only the live card belonging to this bout with its proposed replacement.
        let current = self.hybrid.merge_current()?;
        let i = judge.index();
        let before = [current.red.points[i], current.blue.points[i]];
        let after = [next.red.points[i], next.blue.points[i]];
        (before != after).then_some(JudgeSourceChange {
            attempt,
            judge,
            source,
            before,
            after,
            tul: next.mode.is_tul_like(),
        })
    }

    pub(crate) fn source_changes(&self) -> Vec<JudgeSourceChange> {
        JudgeId::ALL
            .into_iter()
            .filter_map(|judge| {
                let source = if self.hybrid.is_overridden(judge) {
                    JudgeSource::Default
                } else {
                    JudgeSource::Phone
                };
                self.source_change(judge, source)
            })
            .collect()
    }

    fn change_source(
        &mut self,
        judge: JudgeId,
        source: JudgeSource,
        confirmed: Option<JudgeSourceChange>,
        now: UnixMillis,
    ) -> Result<(), MatError> {
        if self.hybrid.config().judges[judge.index()] == source {
            self.hints
                .retain(|hint| *hint != Hint::PhoneDisconnected { judge });
            return Ok(());
        }
        if self.slot.kind() == DeviceKind::Hardware && self.hybrid.restoring() {
            return Err(MatError::JudgeScoreChanged);
        }
        // A two-performance total cannot seed a single performance's phone card.
        if source == JudgeSource::Phone && self.tul_result_on_panel() {
            return Err(MatError::JudgeSourceLocked);
        }
        let change = self.source_change(judge, source);
        if change != confirmed {
            tracing::warn!(
                judge = judge.number(),
                ?source,
                ?change,
                "judge source change blocked: confirm current scores"
            );
            return Err(MatError::JudgeScoreChanged);
        }
        let i = judge.index();
        let points = |s: &BoutState| [s.red.points[i], s.blue.points[i]];
        let before = self
            .hybrid
            .merge_current()
            .as_ref()
            .or(self.frame.as_ref())
            .map(points);
        let merged = self.hybrid.set_source(judge, source);
        self.judge_source_attempts[i] = next_phone_attempt();
        self.hints
            .retain(|hint| *hint != Hint::PhoneDisconnected { judge });
        let after = merged.as_ref().map(points).or(before);
        tracing::info!(
            judge = judge.number(),
            ?source,
            ?before,
            ?after,
            attempt = ?self.judge_attempt(judge),
            "judge source changed"
        );
        if let Some(board) = &mut self.board {
            board.record_operator(
                now,
                OperatorAction::JudgeSourceChanged {
                    judge,
                    phone: source == JudgeSource::Phone,
                    before,
                    after,
                },
            );
        }
        if let Some(merged) = merged {
            if self.slot.kind() == DeviceKind::Hardware
                && self.frame.as_ref().is_some_and(|s| s.mode == merged.mode)
            {
                self.apply_merged_frame(merged, now);
            }
        }
        Ok(())
    }

    fn on_frame(&mut self, state: BoutState, now: UnixMillis) {
        let state = if self.slot.kind() == DeviceKind::Hardware {
            let Some(state) = self.resume_frame(state, now) else {
                return;
            };
            if let Some(board) = self.board.as_mut().filter(|b| b.setup.mode != state.mode) {
                // A mode selector can pass through several disciplines.
                // Keep those frames out of the bout and the phone overlay.
                if !board.started_sparring() {
                    board.gate_open = false;
                }
                if self
                    .frame
                    .as_ref()
                    .is_some_and(|prev| prev.mode != state.mode)
                {
                    board.phone_attempt = next_phone_attempt();
                }
                self.frame = Some(state);
                self.refresh_hints();
                return;
            }
            // The box cannot see the agreeing phone vote. Its lone physical
            // cell times out even though the combined cards decided the bout.
            // A real clear leaves FirstTechnical and still passes through.
            if state.round_kind == RoundKind::FirstTechnical
                && self
                    .frame
                    .as_ref()
                    .is_some_and(|prev| prev.mode == state.mode)
                && self.hybrid.any_overridden()
                && self.first_technical_decided()
            {
                return;
            }
            self.hybrid.apply_base(state)
        } else {
            state
        };
        if let (Some(board), Some(prev)) = (&mut self.board, &self.frame) {
            let boundary = match state.mode {
                Mode::Tul | Mode::TeamTul => {
                    // The initial 0:00 -> 0:01 does not discard live deductions.
                    let stage = |s: &BoutState| s.timer.seconds.max(1);
                    // The result is locked. Rotate when the next performance opens.
                    (stage(&state) < TUL_RESULT_STAGE && stage(prev) != stage(&state))
                        || ((prev.red.points != [0; 5] || prev.blue.points != [0; 5])
                            && state.red.points == [0; 5]
                            && state.blue.points == [0; 5])
                }
                Mode::Sparring | Mode::TeamSparring => {
                    prev.round_kind != state.round_kind
                        || prev.round != state.round
                        || prev.flags.in_break != state.flags.in_break
                        || prev.flags.extra_timer_running != state.flags.extra_timer_running
                        || prev.flags.main_timer_running != state.flags.main_timer_running
                        || (prev.timer == ClockTime::ZERO) != (state.timer == ClockTime::ZERO)
                }
                Mode::TraditionalSparring => false,
            };
            if prev.mode != state.mode || boundary {
                board.phone_attempt = next_phone_attempt();
            }
        }
        self.apply_merged_frame(state, now);
    }

    fn first_technical_decided(&self) -> bool {
        self.board.as_ref().is_some_and(|board| {
            board.journal.last_state().is_some_and(|last| {
                last.round_kind == RoundKind::FirstTechnical
                    && crate::views::rules_winner(last.mode, &board.journal).is_some()
            })
        })
    }

    // The device may be silent during first technical. Advance phone windows
    // before processing a new frame or button, but keep a decided bout intact.
    fn expire_phone_points(&mut self, now: UnixMillis) -> bool {
        let at = self.ticks(now);
        if self.slot.kind() != DeviceKind::Hardware
            || !self.hybrid.windows_due(at)
            || self.first_technical_decided()
        {
            return false;
        }
        if let Some(merged) = self.hybrid.expire_windows(at) {
            self.apply_merged_frame(merged, now);
            return true;
        }
        false
    }

    fn apply_merged_frame(&mut self, state: BoutState, now: UnixMillis) {
        if self.slot.kind() == DeviceKind::Hardware {
            self.hybrid
                .track_windows(self.frame.as_ref(), &state, self.ticks(now));
        }
        let verify_setup = self.must_verify_hardware_settings();
        if let Some(board) = &mut self.board {
            let stale_zero = matches!(state.mode, Mode::Sparring | Mode::TeamSparring)
                && state.timer == ClockTime::ZERO;
            let starts = board_idle(&state)
                && !stale_zero
                && state.round_kind == RoundKind::Regular
                && !state.flags.main_timer_running
                && !state.flags.extra_timer_running
                && !state.flags.in_break
                && state.mode == board.setup.mode;
            if starts {
                if verify_setup && !board.started_sparring() {
                    // Discard frames from a bout started with the wrong settings, even if a
                    // preceding idle frame did agree before the operator changed the box again.
                    board.gate_open =
                        champ_bout::setup_differences(&board.setup, &state).is_empty();
                } else {
                    board.gate_open = true;
                }
            }
            if board.gate_open && board.journal.last_state() != Some(&state) {
                let record = board.journal.record_snapshot(now, state.clone()).clone();
                board.write(record);
            }
        }
        self.frame = Some(state);
        self.refresh_hints();
    }

    /// The box's power went. A box that takes a restore is sent the board before the cut; else
    /// the operator is offered to go on by hand. Nothing to offer when nothing was played. A
    /// second restart before the take-over (a flicker) keeps the board of the first.
    fn on_restart(&mut self) {
        if self.restarted.is_some() {
            return;
        }
        let Some(board) = &self.board else {
            return;
        };
        let Some((last, at)) = recovery::pending_restart(&board.journal) else {
            return;
        };
        let device = self.slot.device();
        if device.capabilities().accepts_restore {
            if device
                .command(DeviceCommand::RestoreState(last.clone()))
                .is_ok()
            {
                return;
            }
            tracing::warn!(
                command = "B2",
                "restore request refused, offering manual recovery"
            );
        } else {
            tracing::info!(
                command = "B2",
                "restore not supported, skipping write and offering manual recovery"
            );
        }
        self.restarted = Some((last, at));
        self.panel_resume.carry = None;
    }

    fn must_verify_hardware_settings(&self) -> bool {
        self.slot.kind() == DeviceKind::Hardware
            && self.board.as_ref().is_some_and(|board| {
                board.setup.mode == Mode::Sparring
                    && self
                        .view_data
                        .has_configured_rounds(board.division, board.key)
            })
    }

    fn refresh_hints(&mut self) {
        let verify_setup = self.must_verify_hardware_settings();
        let waiting_for_setup =
            verify_setup && self.board.as_ref().is_some_and(|board| !board.gate_open);
        let differences =
            self.board
                .as_ref()
                .zip(self.frame.as_ref())
                .and_then(|(board, frame)| {
                    if board.played() || (verify_setup && board.started_sparring()) {
                        return None;
                    }
                    // Individual and team mode are distinct for a configured sparring bout.
                    if waiting_for_setup
                        && frame.mode == Mode::TeamSparring
                        && board_idle(frame)
                        && frame.round_kind == RoundKind::Regular
                        && !frame.flags.main_timer_running
                        && !frame.flags.extra_timer_running
                        && !frame.flags.in_break
                    {
                        return Some(vec![SetupDifference::Mode {
                            expected_code: board.setup.mode.indicator(),
                            shown: frame.mode,
                        }]);
                    }
                    let differences = champ_bout::setup_differences(&board.setup, frame);
                    (!differences.is_empty()).then_some(differences)
                });
        self.hints.retain(|h| {
            matches!(
                h,
                Hint::SetupNotSent(_)
                    | Hint::SetTheTime { .. }
                    | Hint::PanelSetup { .. }
                    | Hint::PhoneDisconnected { .. }
            ) || (waiting_for_setup && differences.is_none() && matches!(h, Hint::SetUpTheBox(_)))
        });
        if let Some(board) = &self.board {
            if !board.gate_open {
                self.hints.push(Hint::StaleBoard);
            }
        }
        if let Some(differences) = differences {
            self.hints.push(Hint::SetUpTheBox(differences));
        }
    }

    /// The rules layer's prompts of the bout on the board, each once. A prompt keeps its id while
    /// it stands.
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
        if self.bout_played() {
            return Err(MatError::BoutRunning);
        }
        let setup = self.current_setup();
        self.cancel_panel_setup();
        self.restarted = None;
        self.panel_resume = Default::default();
        self.link_lost = false;
        self.frame = None;
        self.hybrid.reset_bout();
        self.hints.retain(|h| !matches!(h, Hint::SetTheTime { .. }));
        match choice {
            DeviceChoice::Auto | DeviceChoice::Hardware => self.open_hardware(&setup)?,
            DeviceChoice::Emulator => {
                let mut emulator = Emulator::new(setup.clone()).map_err(setup_error)?;
                emulator.power_on(self.ticks(now));
                self.slot = DeviceSlot::Emulator(emulator);
            }
            DeviceChoice::Manual => {
                self.slot =
                    DeviceSlot::Manual(ManualDevice::new(setup.clone()).map_err(setup_error)?);
            }
        }
        self.hints.retain(|h| !matches!(h, Hint::SetupNotSent(_)));
        let recreate_tul = self.board.as_ref().is_some_and(|board| {
            self.slot.kind() != DeviceKind::Hardware && board.journal.uses_tul_capture()
        });
        if recreate_tul {
            if let Some((division, key)) = self.board.as_ref().map(|b| (b.division, b.key)) {
                let board = self.new_board(division, key, setup.clone(), now);
                let path = board.path.clone();
                self.save_on_board(division, key, path)?;
                self.board = Some(board);
                self.send_setup(&setup);
            }
        } else if let Some(board) = &mut self.board {
            board.phone_attempt = next_phone_attempt();
            if self.explicit_hardware_tul
                && setup.mode == Mode::Tul
                && self.slot.kind() == DeviceKind::Hardware
                && !board.journal.uses_tul_capture()
            {
                board.record_operator(now, OperatorAction::TulCaptureStarted);
            }
            self.send_setup(&setup);
        }
        self.refresh_hints();
        Ok(())
    }

    /// The box opened by the factory with the journal of the bout on the board. A box in the slot
    /// goes first: it holds the port.
    fn open_hardware(&mut self, setup: &BoutSetup) -> Result<(), MatError> {
        if self.slot.kind() == DeviceKind::Hardware {
            self.slot = DeviceSlot::Manual(ManualDevice::new(setup.clone()).map_err(setup_error)?);
        }
        let journal = self.board.as_ref().map(|b| &b.journal);
        self.slot = DeviceSlot::Hardware((self.hardware)(journal));
        Ok(())
    }

    /// Manual entry from the board before the box's power went (`ManualDevice::take_over` on the
    /// journal up to the pending cut, or the whole journal), so the bout goes on by hand. In the
    /// countdown modes the operator is then asked for the time.
    fn take_over(&mut self, now: UnixMillis) -> Result<(), MatError> {
        let until = self.restarted.as_ref().map(|(_, at)| *at);
        let cut = self.board.as_ref().map(|b| {
            recovery::journal_for_take_over(&b.journal, until.unwrap_or(b.journal.records().len()))
        });
        let mut manual = match cut.as_ref().and_then(ManualDevice::take_over) {
            Some(made) => made,
            None => ManualDevice::new(self.current_setup()),
        }
        .map_err(setup_error)?;
        manual.advance(self.ticks(now));
        self.cancel_panel_setup();
        self.slot = DeviceSlot::Manual(manual);
        self.restarted = None;
        self.end_carry(now);
        self.panel_resume = Default::default();
        self.hints
            .retain(|h| !matches!(h, Hint::SetupNotSent(_) | Hint::SetTheTime { .. }));
        let countdown = self
            .board
            .as_ref()
            .is_some_and(|b| matches!(b.setup.mode, Mode::Sparring | Mode::TeamSparring));
        let last = cut.as_ref().and_then(Journal::last_state);
        if let Some(last) = last.filter(|_| countdown) {
            self.hints.push(Hint::SetTheTime { from: last.timer });
        }
        self.settle_device(now);
        Ok(())
    }

    // ---- results ----

    fn capture_tul(&mut self, now: UnixMillis) -> Result<(), MatError> {
        if !self
            .tul_capture_status()
            .is_some_and(|status| status.can_capture)
        {
            return Err(MatError::TulCaptureUnavailable);
        }
        let board = self.board.as_mut().ok_or(MatError::NotOnBoard)?;
        let (stage, cards) = available_tul_capture(board).ok_or(MatError::TulCaptureUnavailable)?;
        board.record_operator(now, OperatorAction::TulCaptured { stage, cards });
        board.phone_attempt = next_phone_attempt();
        self.hybrid.mark_tul_captured();
        if board.writer.is_none() {
            return Err(MatError::JournalNotWriting);
        }
        Ok(())
    }

    pub(crate) fn tul_capture_status(&self) -> Option<crate::views::TulCaptureStatus> {
        let board = self.board.as_ref()?;
        if !board.journal.uses_tul_capture() {
            return None;
        }
        let captured = u8::try_from(board.journal.captured_tuls().count()).unwrap_or(u8::MAX);
        let required = board.setup.tuls_per_meeting;
        let meeting = board.journal.derived_tul()?;
        let link_ok = self.slot.kind() != DeviceKind::Hardware
            || matches!(
                self.slot.link_line(),
                Some(crate::device_slot::LinkLine::Connected { .. })
            );
        Some(crate::views::TulCaptureStatus {
            captured,
            required,
            can_capture: captured < u8::MAX
                && meeting.winner.is_none()
                && board.gate_open
                && board.writer.is_some()
                && link_ok
                && self.restarted.is_none()
                && available_tul_capture(board).is_some(),
        })
    }

    fn award_victory(
        &mut self,
        winner: Side,
        by: WinBy,
        target: Option<BoutTarget>,
        now: UnixMillis,
    ) -> Result<(), MatError> {
        if !by.is_operator_declared() {
            return Err(MatError::InvalidVictoryReason);
        }
        let (division, key) = self.selected_bout()?;
        if target.is_some_and(|t| (t.division, t.key) != (division, key)) {
            return Err(MatError::StaleTarget);
        }
        if let Some(board) = &self.board {
            if (board.division, board.key) != (division, key) {
                return Err(MatError::BoutRunning);
            }
            if matches!(board.setup.mode, Mode::TeamSparring | Mode::TeamTul) {
                return Err(MatError::TeamSetupUnavailable);
            }
            return self.confirm(winner, by, target, now);
        }
        let setup = self.build_setup(division, key)?;
        if matches!(setup.mode, Mode::TeamSparring | Mode::TeamTul) {
            return Err(MatError::TeamSetupUnavailable);
        }
        self.board = Some(self.new_board(division, key, setup, now));
        let result = self.confirm(winner, by, target, now);
        if result.is_err() && self.board.is_some() {
            self.drop_board()?;
        }
        result
    }

    fn confirm(
        &mut self,
        winner: Side,
        by: WinBy,
        target: Option<BoutTarget>,
        now: UnixMillis,
    ) -> Result<(), MatError> {
        if self.restarted.is_some() && by_votes(by) {
            return Err(MatError::PanelResumeUnavailable);
        }
        let Some(board) = &self.board else {
            return match &self.last_confirmed {
                Some(last) => {
                    if target.is_some_and(|t| (t.division, t.key) != (last.division, last.key)) {
                        return Err(MatError::StaleTarget);
                    }
                    if last.outcome == Some((winner, by)) {
                        Ok(())
                    } else {
                        Err(MatError::NothingToConfirm)
                    }
                }
                None => Err(MatError::NothingToConfirm),
            };
        };
        if target.is_some_and(|t| (t.division, t.key) != (board.division, board.key)) {
            return Err(MatError::StaleTarget);
        }
        if !self.owns_results(board.division)? {
            return Err(MatError::AssignedElsewhere);
        }
        if board.writer.is_none() {
            return Err(MatError::JournalNotWriting);
        }
        // Before the box was cleared nothing is journaled, so there are no cards to vote on.
        if !board.gate_open && by_votes(by) {
            return Err(MatError::BoardNotCleared);
        }
        if board.journal.uses_tul_capture()
            && by_votes(by)
            && board
                .journal
                .derived_tul()
                .and_then(|meeting| meeting.winner)
                != Some(winner)
        {
            return Err(MatError::TulCaptureUnavailable);
        }
        let (division, key) = (board.division, board.key);
        let journal = journal_name(&board.path);
        let (d, mut bracket) = self.load_bracket(division)?;
        let base = self.seq_base(division, key, &journal)?;
        let fighters = match &board.extra_fighters {
            Some((red, blue)) => Some(self.extra_fighters(&d, &bracket, key, red, blue)?),
            None => None,
        };
        let played = Played {
            setup: &board.setup,
            journal: &board.journal,
            tuls: &self.chosen_tuls,
            fighters,
        };
        let steps = results(&mut bracket, &d, key, &played, Outcome { winner, by }, base)?;
        // A recovered journal may refer to a roster edited since it was written.
        // Only completed fights produced by results() are part of the decision.
        if let Some(team) = &bracket.bout(key)?.team {
            if team
                .bouts
                .iter()
                .any(|bout| bout.red_fighter.is_some() && bout.blue_fighter.is_some())
            {
                let entries = self.store.load_entries()?;
                let teams = self.store.load_teams()?;
                for bout in &team.bouts {
                    if let (Some(red), Some(blue)) = (bout.red_fighter, bout.blue_fighter) {
                        check_team_pair_in(&d, &bracket, key, &entries, &teams, red, blue)?;
                    }
                }
            }
        }
        let mut items = Vec::with_capacity(steps.len());
        for (seq, payload) in steps {
            items.push(OutboxItem {
                id: outbox_id(division, key, seq),
                at: now,
                division,
                bout: key,
                attempt_seq: seq,
                journal: journal.clone(),
                payload_json: recovery::with_confirmation(&payload, winner, by)
                    .map_err(StoreError::from)?,
            });
        }
        self.store.save_bout_result(&d, &bracket, &items)?;
        self.finished_board = self.bout_screen().map(|view| FinishedBoard {
            view: crate::views::with_winner(view, winner),
            winner_visible: false,
        });

        let board = self.board.as_mut().ok_or(MatError::NotOnBoard)?;
        board.record_operator(now, OperatorAction::WinnerConfirmed { winner, by });
        let behind = board.writer.is_none();
        let path = board.path.clone();
        self.off_board_revision = next_phone_attempt();
        self.last_confirmed = Some(Confirmed {
            division,
            key,
            outcome: Some((winner, by)),
            path,
            base,
        });
        if behind {
            // The journal in memory holds the confirmation; the retry writes it.
            if let Some(board) = self.board.take() {
                self.behind.push(board);
                self.store.save_mat_state(None)?;
            }
        }
        self.drop_board()?;
        self.select_next(now)?;
        if behind {
            return Err(MatError::JournalBehind);
        }
        Ok(())
    }

    /// The highest attempt number of this bout's outbox rows from other journals: the bout's
    /// attempts go on from it, so that a result given again after an undo has rows of its own,
    /// while a replay of this journal finds the same number.
    fn seq_base(&self, division: DivisionId, key: BoutKey, journal: &str) -> Result<u8, MatError> {
        Ok(self
            .store
            .load_outbox()?
            .iter()
            .filter(|i| i.division == division && i.bout == key && i.journal != journal)
            .map(|i| i.attempt_seq)
            .max()
            .unwrap_or(0))
    }

    /// `{prefix}-{n}`, n counting the rows of this strike or re-round from 1: a strike set again
    /// gets a row of its own, while the same payload as the last row repeats its id (a replay).
    fn scored_row_id(&self, prefix: &str, payload: &str) -> Result<String, MatError> {
        let head = format!("{prefix}-");
        let rows: Vec<OutboxItem> = self
            .store
            .load_outbox()?
            .into_iter()
            .filter(|row| {
                row.id
                    .strip_prefix(&head)
                    .is_some_and(|n| n.parse::<u32>().is_ok())
            })
            .collect();
        Ok(match rows.last() {
            Some(last) if last.payload_json == payload => last.id.clone(),
            _ => format!("{head}{}", rows.len() + 1),
        })
    }

    /// A row that takes back `rows` of this bout, saved with the bracket after the change. With
    /// nothing to take back only the bracket is saved.
    fn save_cancellation(
        &mut self,
        d: &Division,
        b: &Bracket,
        key: BoutKey,
        rows: &[OutboxItem],
        journal: String,
        now: UnixMillis,
    ) -> Result<(), MatError> {
        let items: Vec<OutboxItem> = cancellation(d.id, key, rows, journal, now)?
            .into_iter()
            .collect();
        self.save_cancellations(d, b, &items)
    }

    /// The bracket after the change with the rows that take back its results, in one transaction.
    fn save_cancellations(
        &mut self,
        d: &Division,
        b: &Bracket,
        items: &[OutboxItem],
    ) -> Result<(), MatError> {
        if items.is_empty() {
            self.store.save_division(d, Some(b), None)?;
        } else {
            self.store.save_bout_result(d, b, items)?;
        }
        Ok(())
    }

    /// This bout's result rows not taken back yet, of one journal or of all.
    fn standing_rows(
        &self,
        division: DivisionId,
        key: BoutKey,
        journal: Option<&str>,
    ) -> Result<Vec<OutboxItem>, MatError> {
        let rows: Vec<(OutboxItem, Option<Vec<String>>)> = self
            .store
            .load_outbox()?
            .into_iter()
            .filter(|i| i.division == division && i.bout == key)
            .map(|i| {
                let cancels = cancelled_ids(&i.payload_json);
                (i, cancels)
            })
            .collect();
        let cancelled: Vec<&String> = rows.iter().flat_map(|(_, c)| c.iter().flatten()).collect();
        Ok(rows
            .iter()
            .filter(|(r, c)| c.is_none() && !cancelled.contains(&&r.id))
            .map(|(r, _)| r)
            .filter(|r| journal.is_none_or(|j| r.journal == j))
            .cloned()
            .collect())
    }

    fn check_team_pair(
        &self,
        division: &Division,
        bracket: &Bracket,
        key: BoutKey,
        red: EntryId,
        blue: EntryId,
    ) -> Result<(), MatError> {
        let entries = self.store.load_entries()?;
        let teams = self.store.load_teams()?;
        check_team_pair_in(division, bracket, key, &entries, &teams, red, blue)
    }

    /// Old journals contain names. The current roster disambiguates namesakes with their IDs.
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
            let entrant = entrant.ok_or(MatError::TeamSetupUnavailable)?;
            // Older journals added the ID only for namesakes on the
            // same team. A bare name still has to identify one teammate.
            let mut candidates = crate::views::team_members_in(d, entrant, &entries, &teams)
                .filter(|e| e.full_name == name || format!("{} #{}", e.full_name, e.id.0) == name);
            match (candidates.next(), candidates.next()) {
                (Some(member), None) => Ok(member.id),
                _ => Err(MatError::UnknownFighter(name.to_string())),
            }
        };
        let pair = (member(red_entrant, red)?, member(blue_entrant, blue)?);
        check_team_pair_in(d, b, key, &entries, &teams, pair.0, pair.1)?;
        Ok(pair)
    }

    /// A bout played on the board is cancelled and taken off, its result never given. Else the
    /// last confirmed result is taken back, and an unplayed bout on the board makes way for it.
    fn undo(
        &mut self,
        scope: Option<UndoScope>,
        target: Option<BoutTarget>,
        now: UnixMillis,
    ) -> Result<(), MatError> {
        match scope {
            Some(UndoScope::Board) => {
                let board = self.board.as_mut().ok_or(MatError::StaleTarget)?;
                if target.is_some_and(|t| (t.division, t.key) != (board.division, board.key)) {
                    return Err(MatError::StaleTarget);
                }
                board.record_operator(now, OperatorAction::ResultCancelled);
                return self.drop_board();
            }
            Some(UndoScope::LastConfirmed) => {
                if self.bout_played() {
                    return Err(MatError::StaleTarget);
                }
                if let Some(last) = &self.last_confirmed {
                    if target.is_some_and(|t| (t.division, t.key) != (last.division, last.key)) {
                        return Err(MatError::StaleTarget);
                    }
                    if !self.owns_results(last.division)? {
                        return Err(MatError::AssignedElsewhere);
                    }
                } else {
                    return Err(MatError::StaleTarget);
                }
            }
            None => {
                let played = self.bout_played();
                if played || (self.board.is_some() && self.last_confirmed.is_none()) {
                    if let Some(board) = &mut self.board {
                        board.record_operator(now, OperatorAction::ResultCancelled);
                    }
                    return self.drop_board();
                }
                if let Some(last) = &self.last_confirmed {
                    if !self.owns_results(last.division)? {
                        return Err(MatError::AssignedElsewhere);
                    }
                }
            }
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
        let journal = journal_name(&last.path);
        let rows = self.standing_rows(last.division, last.key, Some(&journal))?;
        self.save_cancellation(&d, &b, last.key, &rows, journal, now)?;
        self.update_rest_after_correction(now);
        if let Err(e) = self.cancel_in_journal(&last.path, now) {
            tracing::warn!(
                "the journal {} lacks its cancellation and cannot be written now: {e}",
                last.path.display()
            );
        }
        self.set_selected(last.division, None);
        Ok(())
    }

    /// `ResultCancelled` at the end of a closed journal: in memory for one still behind, which
    /// the retry writes whole, else appended to its file.
    fn cancel_in_journal(&mut self, path: &Path, now: UnixMillis) -> Result<(), MatError> {
        match self.behind.iter_mut().find(|b| b.path == path) {
            Some(board) => board.record_operator(now, OperatorAction::ResultCancelled),
            None => cancel_in_journal(path, now)?,
        }
        Ok(())
    }

    /// Reopens `key` and every later bout core reverts with it: each one's standing rows are taken
    /// back in the same transaction as the bracket, and its latest journal gets `ResultCancelled`.
    fn reopen(&mut self, key: BoutKey, now: UnixMillis) -> Result<(), MatError> {
        let division = self
            .selected
            .as_ref()
            .map(|s| s.division)
            .ok_or(MatError::NothingSelected)?;
        if self.bout_played() {
            return Err(MatError::BoutRunning);
        }
        let (d, mut b) = self.load_bracket(division)?;
        let reverted = b.reopen_bout(key, RevertCause::Correction)?;
        let dir = self.journals.join(division.0.to_string());
        let mut items = Vec::new();
        let mut paths = Vec::new();
        for &bout in reverted.iter().rev() {
            // A reverted bout keeps its number (`Bracket::reopen_bout`).
            let number = b.bout(bout).map(|x| x.number).ok();
            let path = number.and_then(|n| latest_journal(&dir, n));
            let rows = self.standing_rows(division, bout, None)?;
            let journal = path.as_deref().map(journal_name).unwrap_or_default();
            items.extend(cancellation(division, bout, &rows, journal, now)?);
            paths.extend(path);
        }
        self.save_cancellations(&d, &b, &items)?;
        self.update_rest_after_correction(now);
        // The rows are saved: a journal that cannot be written now gets its `ResultCancelled` on
        // the next open (`complete_journals`), and the reopen goes on.
        for path in &paths {
            if let Err(e) = self.cancel_in_journal(path, now) {
                tracing::warn!(
                    "the journal {} lacks its cancellation and cannot be written now: {e}",
                    path.display()
                );
            }
        }
        self.leave_board()?;
        if self
            .last_confirmed
            .as_ref()
            .is_some_and(|c| c.division == division && reverted.contains(&c.key))
        {
            self.last_confirmed = None;
        }
        self.set_selected(division, None);
        Ok(())
    }
}

/// The outbox row of a scored event's result (spec 8b.5: every result goes into the outbox with
/// the change it records). It names no journal.
fn scored_row(
    id: String,
    division: DivisionId,
    seq: u8,
    payload_json: String,
    now: UnixMillis,
) -> OutboxItem {
    OutboxItem {
        id,
        at: now,
        division,
        bout: crate::results::SCORED_BOUT,
        attempt_seq: seq,
        journal: String::new(),
        payload_json,
    }
}

/// The row that takes back `rows` of this bout; none with nothing to take back.
fn cancellation(
    division: DivisionId,
    key: BoutKey,
    rows: &[OutboxItem],
    journal: String,
    now: UnixMillis,
) -> Result<Option<OutboxItem>, MatError> {
    if rows.is_empty() {
        return Ok(None);
    }
    let cancels: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let seq = rows.iter().map(|r| r.attempt_seq).max().unwrap_or(0);
    Ok(Some(OutboxItem {
        id: format!("{}-cancelled-{}", outbox_id(division, key, seq), now.0),
        at: now,
        division,
        bout: key,
        attempt_seq: seq,
        journal,
        payload_json: Payload::Cancelled { cancels: &cancels }.json()?,
    }))
}

/// A tul frame ready for operator capture. Uses `Journal::available_tul_capture` first; in a 1-tul
/// meeting, also accepts valid `Mode::Tul` frames at `0:00` or `0:03` (preferring the last
/// individual scored cards over the `0:03` aggregate when present).
fn available_tul_capture(board: &OnBoard) -> Option<(u8, TulCards)> {
    if let Some(found) = board.journal.available_tul_capture() {
        return Some(found);
    }
    if board.setup.tuls_per_meeting != 1 {
        return None;
    }
    let latest = board.journal.last_state()?;
    let stage = latest.timer.seconds;
    if latest.mode != Mode::Tul || latest.timer.minutes != 0 || !matches!(stage, 0..=3) {
        return None;
    }
    let has_cards = |s: &BoutState| s.red.points != [0; 5] || s.blue.points != [0; 5];
    let is_start = |s: &BoutState| {
        s.red.points == [TUL_START_TENTHS; 5] && s.blue.points == [TUL_START_TENTHS; 5]
    };

    let mut previous_capture: Option<TulCards> = None;
    let mut saw_clear = false;
    let mut saw_start = false;
    let mut saw_stage_change = false;
    let mut last_individual: Option<(u8, TulCards)> = None;
    let mut last_scored_individual: Option<(u8, TulCards)> = None;

    for record in board.journal.records().iter().rev() {
        match &record.body {
            RecordBody::Operator(OperatorAction::TulCaptured { cards, .. }) => {
                previous_capture = Some(cards.clone());
                break;
            }
            RecordBody::Snapshot { state, .. } if state.mode == Mode::Tul => {
                if state.timer != latest.timer {
                    saw_stage_change = true;
                }
                if !has_cards(state) {
                    saw_clear = true;
                }
                if is_start(state) {
                    saw_start = true;
                }
                if state.timer.minutes == 0
                    && state.timer.seconds != TUL_RESULT_STAGE
                    && has_cards(state)
                {
                    let entry = (
                        state.timer.seconds,
                        TulCards {
                            red: state.red.points,
                            blue: state.blue.points,
                        },
                    );
                    if last_individual.is_none() {
                        last_individual = Some(entry.clone());
                    }
                    if last_scored_individual.is_none() && !is_start(state) {
                        last_scored_individual = Some(entry);
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(prev) = previous_capture {
        let prev_at_start = prev.red == [TUL_START_TENTHS; 5] && prev.blue == [TUL_START_TENTHS; 5];
        let restarted = saw_clear
            || (saw_start && !prev_at_start)
            || (saw_stage_change && stage != TUL_RESULT_STAGE);
        if !restarted {
            return None;
        }
    }

    if stage == TUL_RESULT_STAGE {
        if let Some(scored) = last_scored_individual {
            return Some(scored);
        }
        let latest_scored = has_cards(latest)
            && (latest.red.points[..4] != [TUL_START_TENTHS; 4]
                || latest.blue.points[..4] != [TUL_START_TENTHS; 4]);
        if latest_scored {
            return Some((
                stage,
                TulCards {
                    red: latest.red.points,
                    blue: latest.blue.points,
                },
            ));
        }
        if let Some(ind) = last_individual {
            return Some(ind);
        }
    }

    has_cards(latest).then_some((
        stage,
        TulCards {
            red: latest.red.points,
            blue: latest.blue.points,
        },
    ))
}

/// The grounds the cards decide.
fn by_votes(by: WinBy) -> bool {
    matches!(
        by,
        WinBy::Votes | WinBy::ExtraRound | WinBy::FirstTechnical | WinBy::MatchScore
    )
}

/// A journal's file name, which names it in the outbox.
fn journal_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn setup_error(e: champ_bout::SetupError) -> MatError {
    MatError::Setup(SetupMapError::Setup(e))
}

/// The tuls chosen in a journal, the last choice of each pass.
fn chosen_tuls(journal: &Journal) -> Vec<ChosenTul> {
    let mut chosen: Vec<ChosenTul> = Vec::new();
    for record in journal.records() {
        if let RecordBody::Operator(OperatorAction::TulChosen {
            number,
            name,
            selection,
        }) = &record.body
        {
            chosen.retain(|t| t.pass_no != *number);
            chosen.push(ChosenTul {
                pass_no: *number,
                tul: TulName(name.clone()),
                selection: tul_selection(*selection),
            });
        }
    }
    chosen
}

/// The journal's tul choice as the bracket's selection; `tul_choice` is the way back.
fn tul_selection(choice: TulChoice) -> TulSelection {
    match choice {
        TulChoice::Assigned => TulSelection::Assigned,
        TulChoice::Drawn { seed } => TulSelection::Drawn { seed },
        TulChoice::Manual => TulSelection::Manual,
    }
}

fn tul_choice(selection: TulSelection) -> TulChoice {
    match selection {
        TulSelection::Assigned => TulChoice::Assigned,
        TulSelection::Drawn { seed } => TulChoice::Drawn { seed },
        TulSelection::Manual => TulChoice::Manual,
    }
}

/// Every event a device has queued.
fn drain(device: &mut dyn JudgingDevice) -> Vec<DeviceEvent> {
    std::iter::from_fn(|| device.poll()).collect()
}

fn check_team_pair_in(
    division: &Division,
    bracket: &Bracket,
    key: BoutKey,
    entries: &[AthleteEntry],
    teams: &[Team],
    red: EntryId,
    blue: EntryId,
) -> Result<(), MatError> {
    let (upper, lower) = bracket.bout_entrants(key)?;
    for (entrant, fighter) in [(upper, red), (lower, blue)] {
        let entrant = entrant.ok_or(MatError::TeamSetupUnavailable)?;
        if red == blue
            || !crate::views::team_members_in(division, entrant, entries, teams)
                .any(|e| e.id == fighter)
        {
            return Err(MatError::UnknownFighter(fighter.0.to_string()));
        }
    }
    Ok(())
}

/// The fighters of the extra bout last named in a journal.
fn named_extra_fighters(journal: &Journal) -> Option<(String, String)> {
    journal.records().iter().rev().find_map(|r| match &r.body {
        RecordBody::Operator(OperatorAction::ExtraBoutFighters { red, blue }) => {
            Some((red.clone(), blue.clone()))
        }
        _ => None,
    })
}

/// Idle or the start of a bout: every point cell zero and no penalties. A team sparring's judge-5
/// cell is the match tally, and a tul-like idle shows 100 tenths (`64h`) on every cell.
pub(crate) fn board_idle(state: &BoutState) -> bool {
    if matches!(state.mode, Mode::Tul | Mode::TeamTul)
        && state.timer.minutes == 0
        && state.timer.seconds == TUL_RESULT_STAGE
    {
        return false;
    }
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

/// How many later milliseconds a new journal tries when its name is taken: the same bout shown
/// again within the same millisecond, after an undo.
const JOURNAL_NAME_TRIES: i64 = 1_000;

/// A new journal file for the bout, named by its start; the start moves on by a millisecond while
/// the name is taken. No writer when the file cannot be made: the bout goes on unsaved.
fn create_journal(
    dir: &Path,
    bout_number: u16,
    now: UnixMillis,
) -> (PathBuf, Option<JournalWriter>) {
    let first = dir.join(journal_file_name(bout_number, now));
    if std::fs::create_dir_all(dir).is_err() {
        return (first, None);
    }
    for later in 0..JOURNAL_NAME_TRIES {
        let started = UnixMillis(now.0 + later);
        let path = dir.join(journal_file_name(bout_number, started));
        match JournalWriter::create(&path) {
            Ok(writer) => return (path, Some(writer)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return (path, None),
        }
    }
    (first, None)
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

fn journal_start(name: &str, prefix: &str) -> Option<i64> {
    let timestamp = name.strip_prefix(prefix)?.strip_suffix(".jnl")?;
    let started = timestamp.parse::<i64>().ok()?;
    (timestamp == started.to_string()).then_some(started)
}

/// The newest journal of bout `number` in a division's folder, by its start in the file name.
fn latest_journal(dir: &Path, number: u32) -> Option<PathBuf> {
    let prefix = format!("bout-{number:05}-");
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let started = journal_start(&name, &prefix)?;
            Some((started, entry.path()))
        })
        .max_by_key(|(started, _)| *started)
        .map(|(_, path)| path)
}

#[cfg(test)]
mod tests {
    //! Appends that fail in the middle of a bout and in the confirmation itself, with
    //! `JournalWriter::fail_next_write`. Names are invented.

    use super::*;
    use champ_bout::{JudgeButton, JudgeId, TkButton};
    use champ_core::{
        draw, Discipline, DivisionEntry, DivisionFormat, DrawEntrant, DrawMode, Participant,
        Reporting, Sex, SparringVariant, TulFormat, TulsPerMeeting,
    };

    use crate::device_slot::HardwareDevice;

    fn ms(at: i64) -> UnixMillis {
        UnixMillis(1_762_300_000_000 + at)
    }

    /// One sparring division of two entrants, on manual entry.
    fn session(dir: &Path) -> MatSession {
        session_for(dir, Discipline::Sparring(SparringVariant::Standard))
    }

    fn session_for(dir: &Path, discipline: Discipline) -> MatSession {
        let mut store = Store::open_in_memory().unwrap();
        let ids = [DivisionEntryId(1), DivisionEntryId(2)];
        let division = Division {
            id: DivisionId(1),
            code: None,
            name: Some("Группа 1".into()),
            source_category: None,
            mode: champ_core::Mode::Individual,
            discipline,
            sex: Some(Sex::Male),
            age: None,
            qual: None,
            weight: None,
            round_rules: None,
            format: DivisionFormat::Bracket,
            reporting: Reporting::NonReporting,
            stage_format: None,
            tuls_per_meeting: TulsPerMeeting::One,
            tul_format: TulFormat::Standard,
            scored_format: None,
            third_place_match: false,
            entrants: ids
                .iter()
                .map(|&id| DivisionEntry {
                    id,
                    participant: Participant::Athlete(EntryId(id.0)),
                    draw_number: None,
                })
                .collect(),
            seq: 1,
        };
        let entrants: Vec<DrawEntrant> = ids
            .iter()
            .map(|&id| DrawEntrant {
                id,
                key: None,
                seed: None,
            })
            .collect();
        let bracket = draw(&entrants, DrawMode::Spread, 1).unwrap().0;
        store
            .save_division(&division, Some(&bracket), None)
            .unwrap();
        let manual = ManualDevice::new(BoutSetup::sparring(ROUND_PRESETS[0])).unwrap();
        let no_box: HardwareFactory = Box::new(|_: Option<&Journal>| -> Box<dyn HardwareDevice> {
            unreachable!("these tests have no box")
        });
        MatSession::open(
            store,
            dir.to_path_buf(),
            DeviceSlot::Manual(manual),
            no_box,
            ms(0),
        )
        .unwrap()
    }

    fn on_the_board(dir: &Path) -> MatSession {
        let mut s = session(dir);
        s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
        s.pump(ms(10));
        s
    }

    #[test]
    fn secretary_can_run_local_categories_until_the_mat_is_paired() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let id = s.selected().unwrap().0;
        let (division, bracket, scored) = s.store().load_division(id).unwrap();
        s.store
            .receive_assignments(
                2,
                &[],
                &[(division, bracket, scored, (0, String::new()))],
                &[],
                &[],
                (&[], &[], &[]),
                &[],
            )
            .unwrap();
        let mut s = s.with_remote_owner(|mat| mat == 2);
        assert!(matches!(
            s.handle(MatCommand::ShowOnBoard, ms(10)),
            Err(MatError::AssignedElsewhere)
        ));
        assert!(s
            .store()
            .load_mat_state()
            .unwrap()
            .is_none_or(|state| !state.on_board));
        let mut s = s.with_remote_owner(|mat| mat == 3);
        s.handle(MatCommand::ShowOnBoard, ms(20)).unwrap();
        assert!(s.store().load_mat_state().unwrap().unwrap().on_board);
    }

    #[test]
    fn released_category_cannot_undo_its_last_result_before_or_after_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = on_the_board(dir.path());
        s.handle(
            MatCommand::ConfirmResult {
                winner: Side::Red,
                by: WinBy::NoShow,
                target: None,
            },
            ms(100),
        )
        .unwrap();
        let before = s.store().load_outbox().unwrap();
        assert!(s.last_confirmed.is_some());
        // After release a local copy keeps its history but no mat assignment.
        s.queue_mat = Some(2);
        assert!(matches!(
            s.handle(
                MatCommand::UndoResult {
                    confirmed: true,
                    scope: None,
                    target: None
                },
                ms(200)
            ),
            Err(MatError::AssignedElsewhere)
        ));
        s.handle(MatCommand::Refresh, ms(300)).unwrap();
        assert!(s.last_confirmed.is_none());
        assert!(s
            .handle(
                MatCommand::UndoResult {
                    confirmed: true,
                    scope: None,
                    target: None
                },
                ms(400)
            )
            .is_err());
        assert_eq!(s.store().load_outbox().unwrap(), before);
    }

    #[test]
    fn phone_judges_cannot_score_between_rounds_in_manual_and_emulator() {
        for choice in [DeviceChoice::Manual, DeviceChoice::Emulator] {
            let dir = tempfile::tempdir().unwrap();
            let mut s = session(dir.path());
            s.switch_device(choice, ms(5)).unwrap();
            s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
            s.pump(ms(10));
            let end = 20 + i64::from(s.board_setup().unwrap().round_seconds) * 1_000;
            s.handle(
                MatCommand::Press(Input::Timekeeper(TkButton::Start)),
                ms(20),
            )
            .unwrap();
            s.pump(ms(end));
            assert!(s.frame().unwrap().flags.in_break, "{choice:?}");
            let view = s.operator_view();
            assert!(view.judge_locked);
            let tap = MatCommand::PhonePress {
                seat: None,
                attempt: view.phone_attempt.unwrap(),
                input: Input::Judge {
                    judge: JudgeId::ALL[0],
                    button: JudgeButton::Point {
                        side: Side::Red,
                        value: 1,
                    },
                },
            };
            let before = s.journal().unwrap().records().len();
            assert!(matches!(
                s.handle(tap, ms(end + 10)),
                Err(MatError::PhoneRejected("round_break"))
            ));
            assert_eq!(s.journal().unwrap().records().len(), before);
        }
    }

    #[test]
    fn phone_ignored_tul_taps_are_refused_in_manual_and_emulator() {
        for choice in [DeviceChoice::Manual, DeviceChoice::Emulator] {
            let dir = tempfile::tempdir().unwrap();
            let mut s = session_for(dir.path(), Discipline::Tul);
            s.switch_device(choice, ms(5)).unwrap();
            s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
            s.pump(ms(10));
            let attempt = s.phone_attempt().unwrap();
            let tap = |judge: u8| MatCommand::PhonePress {
                seat: None,
                attempt,
                input: Input::Judge {
                    judge: JudgeId::new(judge).unwrap(),
                    button: JudgeButton::Tul {
                        performer: Side::Red,
                        button: champ_bout::TulButton::B1,
                    },
                },
            };
            let tk = |key| MatCommand::Press(Input::Timekeeper(key));
            let refused = |s: &mut MatSession, cmd, at, expected| {
                assert_eq!(s.phone_attempt(), Some(attempt));
                let count = s.journal().unwrap().records().len();
                assert_eq!(s.handle(cmd, ms(at)).unwrap_err().to_string(), expected);
                assert_eq!(s.journal().unwrap().records().len(), count);
            };
            s.handle(tk(TkButton::Start), ms(20)).unwrap();
            s.pump(ms(20));
            refused(
                &mut s,
                MatCommand::PhonePress {
                    seat: None,
                    attempt,
                    input: Input::Judge {
                        judge: JudgeId::ALL[0],
                        button: JudgeButton::Point {
                            side: Side::Red,
                            value: 1,
                        },
                    },
                },
                25,
                "wrong_mode",
            );
            s.handle(tk(TkButton::Pause), ms(30)).unwrap();
            s.pump(ms(30));
            refused(&mut s, tap(1), 40, "scoring_paused");
            s.handle(tk(TkButton::Start), ms(50)).unwrap();
            s.handle(tap(1), ms(60)).unwrap();
            s.handle(tap(2), ms(70)).unwrap();
            s.handle(tk(TkButton::Stop), ms(80)).unwrap();
            s.pump(ms(80));
            let finished = s.frame().unwrap().clone();
            assert_eq!(finished.red.points[..3], [98, 98, 100]);
            assert_eq!(finished.timer.seconds, 3);
            refused(&mut s, tap(3), 90, "bout_finished");
            // The console keeps its existing lenient contract.
            if let MatCommand::PhonePress { input, .. } = tap(3) {
                s.handle(MatCommand::Press(input), ms(100)).unwrap();
            }
            s.pump(ms(100));
            assert_eq!(s.frame().unwrap(), &finished);
        }
    }

    #[test]
    fn phone_input_cannot_cross_board_attempts() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = on_the_board(dir.path());
        let attempt = s.phone_attempt().unwrap();
        let start = MatCommand::PhonePress {
            seat: None,
            attempt,
            input: Input::Timekeeper(TkButton::Start),
        };
        s.handle(start.clone(), ms(100)).unwrap();
        s.pump(ms(100));
        s.drop_board().unwrap();
        assert!(matches!(
            s.handle(start.clone(), ms(250)),
            Err(MatError::NotOnBoard)
        ));
        s.handle(MatCommand::ShowOnBoard, ms(300)).unwrap();
        assert_ne!(s.phone_attempt(), Some(attempt));
        assert!(matches!(
            s.handle(start, ms(400)),
            Err(MatError::PhoneRejected("stale_attempt"))
        ));
    }

    fn fail_next_append(s: &mut MatSession) {
        s.board
            .as_mut()
            .and_then(|b| b.writer.as_mut())
            .unwrap()
            .fail_next_write();
    }

    fn file_of(path: &Path) -> Journal {
        Journal::replay(bout_journal::read(path).unwrap().records).unwrap()
    }

    #[test]
    fn every_tul_selection_round_trips_through_the_journal() {
        for selection in [
            TulSelection::Assigned,
            TulSelection::Drawn { seed: 7 },
            TulSelection::Manual,
        ] {
            assert_eq!(tul_selection(tul_choice(selection)), selection);
        }
        for choice in [
            TulChoice::Assigned,
            TulChoice::Drawn { seed: 7 },
            TulChoice::Manual,
        ] {
            assert_eq!(tul_choice(tul_selection(choice)), choice);
        }
    }

    #[test]
    fn phone_score_with_failed_append_is_uncertain_and_cannot_be_repeated_during_outage() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = on_the_board(dir.path());
        s.handle(
            MatCommand::Press(Input::Timekeeper(TkButton::Start)),
            ms(100),
        )
        .unwrap();
        s.pump(ms(100));
        let judge = JudgeId::ALL[0];
        let tap = |attempt| MatCommand::PhonePress {
            seat: None,
            attempt,
            input: Input::Judge {
                judge,
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 1,
                },
            },
        };
        fail_next_append(&mut s);
        assert!(matches!(
            s.handle(tap(s.judge_attempt(judge).unwrap()), ms(200)),
            Err(MatError::PhoneRejected("press_uncertain"))
        ));
        s.pump(ms(200));
        assert_eq!(s.frame().unwrap().red.points[0], 1);
        assert!(matches!(
            s.handle(tap(s.judge_attempt(judge).unwrap()), ms(300)),
            Err(MatError::PhoneRejected("journal_unavailable"))
        ));
        s.pump(ms(1500));
        assert!(s.journal_writing());
        assert_eq!(s.frame().unwrap().red.points[0], 1);
        assert_eq!(s.journal().unwrap().last_state().unwrap().red.points[0], 1);
    }

    #[test]
    fn an_append_failing_mid_bout_blocks_the_result_until_the_file_is_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = on_the_board(dir.path());
        s.handle(
            MatCommand::Press(Input::Timekeeper(TkButton::Start)),
            ms(100),
        )
        .unwrap();
        s.pump(ms(100));
        fail_next_append(&mut s);
        s.handle(
            MatCommand::Press(Input::Judge {
                judge: JudgeId::new(1).unwrap(),
                button: JudgeButton::Point {
                    side: Side::Red,
                    value: 1,
                },
            }),
            ms(200),
        )
        .unwrap();
        s.pump(ms(200));
        // The writer refuses from then on; the bout and its frames go on.
        assert!(!s.journal_writing());
        assert_eq!(s.banner(), Some(Banner::JournalFailed));
        assert_eq!(s.frame().unwrap().red.points[0], 1);
        assert!(matches!(
            s.handle(
                MatCommand::ConfirmResult {
                    winner: Side::Red,
                    by: WinBy::NoShow,
                    target: None
                },
                ms(300)
            ),
            Err(MatError::JournalNotWriting)
        ));
        s.pump(ms(1_100));
        assert!(!s.journal_writing());
        s.pump(ms(1_200));
        assert!(s.journal_writing());
        let path = s.journal_path().unwrap().to_path_buf();
        assert_eq!(file_of(&path).records(), s.journal().unwrap().records());
    }

    #[test]
    fn an_append_failing_in_the_confirmation_keeps_the_result_and_catches_up() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = on_the_board(dir.path());
        let path = s.journal_path().unwrap().to_path_buf();
        fail_next_append(&mut s);
        let confirm = MatCommand::ConfirmResult {
            winner: Side::Red,
            by: WinBy::NoShow,
            target: None,
        };
        assert!(matches!(
            s.handle(confirm.clone(), ms(100)),
            Err(MatError::JournalBehind)
        ));
        // Saved, off the board, and said so until the file has the confirmation.
        assert_eq!(s.store().load_outbox().unwrap().len(), 1);
        assert_eq!(s.on_board(), None);
        assert_eq!(s.store().load_mat_state().unwrap(), None);
        assert_eq!(s.banner(), Some(Banner::JournalFailed));
        s.handle(confirm, ms(150)).unwrap();
        assert!(recovery::last_word(&file_of(&path)).is_none());

        s.pump(ms(1_100));
        assert_eq!(s.banner(), None);
        assert_eq!(
            recovery::last_word(&file_of(&path)),
            Some(Some((Side::Red, WinBy::NoShow)))
        );
    }

    struct FakeHw(std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<DeviceEvent>>>);

    impl JudgingDevice for FakeHw {
        fn info(&self) -> champ_bout::DeviceInfo {
            champ_bout::DeviceInfo {
                kind: DeviceKind::Hardware,
                description: "fake".into(),
            }
        }
        fn capabilities(&self) -> champ_bout::Capabilities {
            champ_bout::Capabilities {
                accepts_setup: true,
                accepts_restore: false,
            }
        }
        fn command(&mut self, _: DeviceCommand) -> Result<(), DeviceError> {
            Ok(())
        }
        fn poll(&mut self) -> Option<DeviceEvent> {
            self.0.lock().unwrap().pop_front()
        }
    }

    impl HardwareDevice for FakeHw {
        fn link_line(&self) -> crate::device_slot::LinkLine {
            crate::device_slot::LinkLine::Connected {
                port: "COM3".into(),
            }
        }
    }

    fn open_hw_session(
        dir: &Path,
        discipline: Discipline,
        entrants_count: i64,
        tuls_per_meeting: TulsPerMeeting,
    ) -> (
        MatSession,
        std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<DeviceEvent>>>,
    ) {
        use std::collections::VecDeque;
        use std::sync::{Arc, Mutex};

        let mut store = Store::open_in_memory().unwrap();
        let ids: Vec<DivisionEntryId> = (1..=entrants_count).map(DivisionEntryId).collect();
        let division = Division {
            id: DivisionId(1),
            code: None,
            name: Some("Div 1".into()),
            source_category: None,
            mode: champ_core::Mode::Individual,
            discipline,
            sex: Some(Sex::Male),
            age: None,
            qual: None,
            weight: None,
            round_rules: None,
            format: DivisionFormat::Bracket,
            reporting: Reporting::NonReporting,
            stage_format: None,
            tuls_per_meeting,
            tul_format: TulFormat::Standard,
            scored_format: None,
            third_place_match: false,
            entrants: ids
                .iter()
                .map(|&id| DivisionEntry {
                    id,
                    participant: Participant::Athlete(EntryId(id.0)),
                    draw_number: None,
                })
                .collect(),
            seq: 1,
        };
        let entrants: Vec<DrawEntrant> = ids
            .iter()
            .map(|&id| DrawEntrant {
                id,
                key: None,
                seed: None,
            })
            .collect();
        let bracket = draw(&entrants, DrawMode::Spread, 1).unwrap().0;
        store
            .save_division(&division, Some(&bracket), None)
            .unwrap();
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let q = Arc::clone(&queue);
        let no_box: HardwareFactory = Box::new(move |_: Option<&Journal>| {
            Box::new(FakeHw(Arc::clone(&q))) as Box<dyn HardwareDevice>
        });
        let session = MatSession::open(
            store,
            dir.to_path_buf(),
            DeviceSlot::Hardware(Box::new(FakeHw(Arc::clone(&queue)))),
            no_box,
            ms(0),
        )
        .unwrap();
        (session, queue)
    }

    #[test]
    fn stale_zero_sparring_and_result_tul_frames_do_not_open_gate() {
        // 1) Sparring ended at 0:00 (0:0) must not open gate on next ShowOnBoard or repeat 0:00.
        let dir = tempfile::tempdir().unwrap();
        let (mut s, queue) = open_hw_session(
            dir.path(),
            Discipline::Sparring(SparringVariant::Standard),
            4,
            TulsPerMeeting::One,
        );
        s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
        s.handle(
            MatCommand::SetJudgeSource {
                judge: JudgeId::ALL[0],
                source: JudgeSource::Phone,
            },
            ms(11),
        )
        .unwrap();
        // The panel may already be parked at the last gong on first connection.
        queue
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(BoutState::blank(Mode::Sparring)));
        s.pump(ms(12));
        assert!(!s.gate_open());
        assert!(s.journal().unwrap().last_state().is_none());
        let mut ready = BoutState::blank(Mode::Sparring);
        ready.round = 2;
        ready.timer = ClockTime::from_seconds(120);
        queue
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(ready.clone()));
        s.pump(ms(20));
        assert!(s.gate_open());
        let mut running = ready.clone();
        running.round = 1;
        running.flags.main_timer_running = true;
        queue.lock().unwrap().push_back(DeviceEvent::State(running));
        s.pump(ms(22));
        s.handle(
            MatCommand::PhonePress {
                seat: None,
                attempt: s.judge_attempt(JudgeId::ALL[0]).unwrap(),
                input: Input::Judge {
                    judge: JudgeId::ALL[0],
                    button: JudgeButton::Point {
                        side: Side::Red,
                        value: 2,
                    },
                },
            },
            ms(25),
        )
        .unwrap();
        let mut ended = BoutState::blank(Mode::Sparring);
        ended.round = 1;
        ended.timer = ClockTime::ZERO;
        queue
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(ended.clone()));
        s.pump(ms(30));
        assert_eq!(s.frame().unwrap().red.points[0], 2);
        s.handle(
            MatCommand::AwardVictory {
                winner: Side::Red,
                by: WinBy::Operator,
                target: None,
            },
            ms(40),
        )
        .unwrap();
        s.handle(MatCommand::ShowOnBoard, ms(50)).unwrap();
        assert!(!s.gate_open());
        queue.lock().unwrap().push_back(DeviceEvent::State(ended));
        s.pump(ms(60));
        assert!(!s.gate_open());
        queue.lock().unwrap().push_back(DeviceEvent::State(ready));
        s.pump(ms(70));
        assert!(s.gate_open());

        // 2) Tul ended at 0:03 (TUL_RESULT_STAGE) must not open gate on next ShowOnBoard or repeat 0:03.
        let dir2 = tempfile::tempdir().unwrap();
        let (mut tul_s, tul_q) =
            open_hw_session(dir2.path(), Discipline::Tul, 4, TulsPerMeeting::Two);
        tul_s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
        let tul_ready = BoutState::blank(Mode::Tul);
        tul_q
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(tul_ready.clone()));
        tul_s.pump(ms(20));
        assert!(tul_s.gate_open());
        let mut tul_result = BoutState::blank(Mode::Tul);
        tul_result.timer = ClockTime::from_seconds(u16::from(TUL_RESULT_STAGE));
        tul_result.red.points = [TUL_START_TENTHS; 5];
        tul_result.blue.points = [TUL_START_TENTHS; 5];
        tul_q
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(tul_result.clone()));
        tul_s.pump(ms(30));
        tul_s
            .handle(
                MatCommand::AwardVictory {
                    winner: Side::Red,
                    by: WinBy::Operator,
                    target: None,
                },
                ms(40),
            )
            .unwrap();
        tul_s.handle(MatCommand::ShowOnBoard, ms(50)).unwrap();
        assert!(!tul_s.gate_open());
        tul_q
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(tul_result));
        tul_s.pump(ms(60));
        assert!(!tul_s.gate_open());
        tul_q
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(tul_ready));
        tul_s.pump(ms(70));
        assert!(tul_s.gate_open());
    }

    #[test]
    fn switching_to_the_panel_registers_tul_capture_once() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = open_hw_session(dir.path(), Discipline::Tul, 2, TulsPerMeeting::One);
        let mut s = s.with_explicit_hardware_tul();
        s.switch_device(DeviceChoice::Manual, ms(5)).unwrap();
        s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
        assert!(!s.journal().unwrap().uses_tul_capture());
        s.switch_device(DeviceChoice::Hardware, ms(15)).unwrap();
        s.switch_device(DeviceChoice::Hardware, ms(20)).unwrap();
        assert_eq!(
            s.journal()
                .unwrap()
                .records()
                .iter()
                .filter(|r| matches!(
                    r.body,
                    RecordBody::Operator(OperatorAction::TulCaptureStarted)
                ))
                .count(),
            1
        );
        assert!(s.tul_capture_status().is_some());
    }

    #[test]
    fn phone_to_panel_needs_exact_live_scores_and_logs_the_choice() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = open_hw_session(dir.path(), Discipline::Tul, 2, TulsPerMeeting::One);
        s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
        s.on_frame(BoutState::blank(Mode::Tul), ms(11));
        let mut live = BoutState::blank(Mode::Tul);
        live.timer = ClockTime::from_seconds(1);
        live.red.points = [100, 100, 100, 100, 28];
        live.blue.points = [100, 100, 100, 100, 52];
        s.on_frame(live.clone(), ms(12));
        let judge = JudgeId::ALL[4];
        for seat in [judge, JudgeId::ALL[1]] {
            s.handle(
                MatCommand::SetJudgeSource {
                    judge: seat,
                    source: JudgeSource::Phone,
                },
                ms(15),
            )
            .unwrap();
        }
        let attempt = s.judge_attempt(judge).unwrap();
        let tap = |button| MatCommand::PhonePress {
            seat: None,
            attempt,
            input: Input::Judge { judge, button },
        };
        let cancel = tap(JudgeButton::TulCancel {
            performer: Side::Red,
            button: champ_bout::TulButton::B1,
        });
        assert!(matches!(
            s.handle(cancel, ms(16)),
            Err(MatError::PhoneRejected("no_phone_deduction"))
        ));
        for performer in [Side::Red, Side::Blue] {
            for _ in 0..2 {
                s.handle(
                    tap(JudgeButton::Tul {
                        performer,
                        button: champ_bout::TulButton::B1,
                    }),
                    ms(17),
                )
                .unwrap();
            }
        }
        let old = s.operator_view().source_changes[0];
        assert_eq!((old.before, old.after), ([24, 48], [28, 52]));
        assert!(matches!(
            s.handle(MatCommand::ClearHybridOverrides, ms(18)),
            Err(MatError::JudgeScoreChanged)
        ));
        assert!(s.hybrid.is_overridden(JudgeId::ALL[1]));
        assert!(matches!(
            s.handle(
                MatCommand::SetJudgeSource {
                    judge,
                    source: JudgeSource::Default
                },
                ms(19)
            ),
            Err(MatError::JudgeScoreChanged)
        ));
        live.red.points[4] = 26;
        s.on_frame(live, ms(20));
        assert!(matches!(
            s.handle(MatCommand::ConfirmJudgeSource(old), ms(21)),
            Err(MatError::JudgeScoreChanged)
        ));
        assert_eq!(s.frame().unwrap().red.points[4], 24);
        let fresh = s.operator_view().source_changes[0];
        s.handle(MatCommand::ConfirmJudgeSource(fresh), ms(22))
            .unwrap();
        assert_eq!(s.frame().unwrap().red.points[4], 26);
        assert!(file_of(s.journal_path().unwrap())
            .records()
            .iter()
            .any(|r| matches!(r.body,
            RecordBody::Operator(OperatorAction::JudgeSourceChanged {
                judge: id, phone: false, before: Some([24, 48]), after: Some([26, 52])
            }) if id == judge)));
        assert!(matches!(
            s.handle(
                MatCommand::PhonePress {
                    seat: None,
                    attempt: s.judge_attempt(judge).unwrap(),
                    input: Input::Judge {
                        judge,
                        button: JudgeButton::Tul {
                            performer: Side::Red,
                            button: champ_bout::TulButton::B1
                        }
                    },
                },
                ms(23)
            ),
            Err(MatError::PhoneRejected("judge_not_phone"))
        ));
    }

    #[test]
    fn setup_status_updates_without_frames_and_retry_is_for_current_attempt_only() {
        use std::sync::{Arc, Mutex};
        struct Panel(Arc<Mutex<(SetupStatus, Vec<BoutSetup>, usize)>>);
        impl JudgingDevice for Panel {
            fn info(&self) -> champ_bout::DeviceInfo {
                champ_bout::DeviceInfo {
                    kind: DeviceKind::Hardware,
                    description: "panel".into(),
                }
            }
            fn capabilities(&self) -> champ_bout::Capabilities {
                champ_bout::Capabilities {
                    accepts_setup: true,
                    accepts_restore: false,
                }
            }
            fn command(&mut self, cmd: DeviceCommand) -> Result<(), DeviceError> {
                let DeviceCommand::SetupBout(setup) = cmd else {
                    panic!("unexpected command")
                };
                let mut tx = self.0.lock().unwrap();
                tx.1.push(setup);
                tx.0 = SetupStatus::Queued;
                Ok(())
            }
            fn poll(&mut self) -> Option<DeviceEvent> {
                None
            }
        }
        impl HardwareDevice for Panel {
            fn link_line(&self) -> crate::LinkLine {
                crate::LinkLine::Searching
            }
            fn setup_status(&self) -> SetupStatus {
                self.0.lock().unwrap().0
            }
            fn setup_category(&self) -> Option<crate::PanelCategory> {
                Some(crate::PanelCategory {
                    full: 10102,
                    local: 2,
                })
            }
            fn cancel_setup(&self) {
                let mut tx = self.0.lock().unwrap();
                tx.0 = SetupStatus::Idle;
                tx.2 += 1;
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = open_hw_session(dir.path(), Discipline::Tul, 4, TulsPerMeeting::One);
        let tx = Arc::new(Mutex::new((SetupStatus::Idle, vec![], 0)));
        s.slot = DeviceSlot::Hardware(Box::new(Panel(tx.clone())));
        s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
        let attempt = s.phone_attempt().unwrap();
        let retry = MatCommand::RetryPanelSetup { attempt };
        for status in [
            SetupStatus::WaitingForPort,
            SetupStatus::WaitingForIdle,
            SetupStatus::Written,
        ] {
            tx.lock().unwrap().0 = status;
            assert!(s.pump(ms(15)).changed);
            assert!(s.hints().contains(&Hint::PanelSetup {
                status,
                retry: None,
                category: Some(crate::PanelCategory {
                    full: 10102,
                    local: 2
                }),
            }));
            assert!(matches!(
                s.handle(retry.clone(), ms(16)),
                Err(MatError::SetupRetryUnavailable)
            ));
        }
        tx.lock().unwrap().0 = SetupStatus::WriteFailed;
        assert!(s.pump(ms(17)).changed);
        assert_eq!(tx.lock().unwrap().1.len(), 1);
        s.handle(retry.clone(), ms(18)).unwrap();
        let setup = s.board_setup().unwrap().clone();
        assert_eq!(tx.lock().unwrap().1, [setup.clone(), setup]);
        tx.lock().unwrap().0 = SetupStatus::Uncertain;
        assert!(matches!(
            s.handle(retry.clone(), ms(19)),
            Err(MatError::SetupRetryUnavailable)
        ));
        let cancelled = tx.lock().unwrap().2;
        s.drop_board().unwrap();
        assert_eq!(tx.lock().unwrap().2, cancelled + 1);
        s.handle(MatCommand::ShowOnBoard, ms(20)).unwrap();
        tx.lock().unwrap().0 = SetupStatus::Refused;
        assert!(s.pump(ms(21)).changed);
        assert!(matches!(
            s.handle(retry, ms(22)),
            Err(MatError::SetupRetryUnavailable)
        ));
        assert_eq!(tx.lock().unwrap().1.len(), 3);
    }

    #[test]
    fn late_tap_after_phone_panel_phone_switch_is_rejected_only_for_that_judge() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = open_hw_session(dir.path(), Discipline::Tul, 2, TulsPerMeeting::One);
        s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
        let source = |judge, source| MatCommand::SetJudgeSource { judge, source };
        let [first, second, ..] = JudgeId::ALL;
        s.handle(source(first, JudgeSource::Phone), ms(11)).unwrap();
        s.handle(source(second, JudgeSource::Phone), ms(12))
            .unwrap();
        let mut frame = BoutState::blank(Mode::Tul);
        frame.red.points = [100; 5];
        frame.blue.points = [100; 5];
        s.on_frame(frame, ms(15));
        let tap = |judge, attempt| MatCommand::PhonePress {
            seat: None,
            attempt,
            input: Input::Judge {
                judge,
                button: JudgeButton::Tul {
                    performer: Side::Red,
                    button: champ_bout::TulButton::B1,
                },
            },
        };
        let base = s.phone_attempt();
        let first_attempt = s.judge_attempt(first).unwrap();
        let second_attempt = s.judge_attempt(second).unwrap();
        let delayed = tap(first, first_attempt);
        s.handle(source(first, JudgeSource::Default), ms(16))
            .unwrap();
        let physical = s.judge_attempt(first).unwrap();
        s.handle(source(first, JudgeSource::Phone), ms(17)).unwrap();
        assert!(matches!(
            s.handle(delayed, ms(18)),
            Err(MatError::PhoneRejected("stale_attempt"))
        ));
        assert!(matches!(
            s.handle(tap(first, physical), ms(18)),
            Err(MatError::PhoneRejected("stale_attempt"))
        ));
        assert_eq!(s.phone_attempt(), base);
        s.handle(tap(second, second_attempt), ms(19)).unwrap();
        assert_eq!(s.frame().unwrap().red.points, [100, 98, 100, 100, 100]);
        let fresh = s.judge_attempt(first).unwrap();
        s.handle(source(first, JudgeSource::Phone), ms(20)).unwrap();
        s.handle(tap(first, fresh), ms(21)).unwrap();
        assert_eq!(s.frame().unwrap().red.points, [98, 98, 100, 100, 100]);
    }

    #[test]
    fn disconnected_phone_keeps_scores_until_bout_close_or_rejoin() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = open_hw_session(dir.path(), Discipline::Tul, 4, TulsPerMeeting::One);
        let judge = JudgeId::ALL[4];
        let connect = MatCommand::SetJudgeSource {
            judge,
            source: JudgeSource::Phone,
        };
        s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
        s.handle(connect.clone(), ms(12)).unwrap();
        let mut frame = BoutState::blank(Mode::Tul);
        frame.red.points = [100; 5];
        frame.blue.points = [100; 5];
        s.on_frame(frame.clone(), ms(15));
        s.handle(
            MatCommand::PhonePress {
                seat: None,
                attempt: s.judge_attempt(judge).unwrap(),
                input: Input::Judge {
                    judge,
                    button: JudgeButton::Tul {
                        performer: Side::Red,
                        button: champ_bout::TulButton::B1,
                    },
                },
            },
            ms(16),
        )
        .unwrap();
        s.handle(MatCommand::PhoneDisconnected(Some(judge)), ms(20))
            .unwrap();
        s.on_frame(frame.clone(), ms(21));
        assert!(s.hints().contains(&Hint::PhoneDisconnected { judge }));
        assert_eq!(s.frame().unwrap().red.points[4], 98);
        s.handle(connect, ms(22)).unwrap();
        assert!(!s.hints().contains(&Hint::PhoneDisconnected { judge }));
        assert_eq!(s.frame().unwrap().red.points[4], 98);
        s.on_frame(BoutState::blank(Mode::Sparring), ms(23));
        s.handle(MatCommand::PhoneDisconnected(None), ms(23))
            .unwrap();
        assert!(s.hybrid.is_overridden(judge));
        s.on_frame(frame, ms(24));
        assert_eq!(s.frame().unwrap().red.points[4], 98);
        s.drop_board().unwrap();
        assert!(!s.hybrid.any_overridden());
    }

    #[test]
    fn explicit_two_tul_capture_resets_phone_pass_without_blank_frame() {
        let dir = tempfile::tempdir().unwrap();
        let (s, queue) = open_hw_session(dir.path(), Discipline::Tul, 2, TulsPerMeeting::Two);
        let mut s = s.with_explicit_hardware_tul();

        let j5 = JudgeId::ALL[4];
        s.handle(MatCommand::ShowOnBoard, ms(10)).unwrap();
        s.handle(
            MatCommand::SetJudgeSource {
                judge: j5,
                source: JudgeSource::Phone,
            },
            ms(15),
        )
        .unwrap();

        let mut pass1 = BoutState::blank(Mode::Tul);
        pass1.timer = ClockTime::from_seconds(1);
        pass1.red.points = [100, 100, 100, 100, 0];
        pass1.blue.points = [100, 100, 100, 100, 0];
        queue
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(pass1.clone()));
        s.pump(ms(20));

        // Phone Judge 5 deducts 0.2 from Blue in Pass 1.
        let attempt1 = s.judge_attempt(j5).unwrap();
        s.handle(
            MatCommand::PhonePress {
                seat: None,
                attempt: attempt1,
                input: Input::Judge {
                    judge: j5,
                    button: JudgeButton::Tul {
                        performer: Side::Blue,
                        button: champ_bout::TulButton::B1,
                    },
                },
            },
            ms(25),
        )
        .unwrap();
        s.handle(MatCommand::CaptureTul, ms(30)).unwrap();

        // A repeated frame has no information about the phone deduction.
        // It must not be interpreted as a fresh performance.
        queue
            .lock()
            .unwrap()
            .push_back(DeviceEvent::State(pass1.clone()));
        s.pump(ms(35));
        assert!(s.judge_locked());
        assert_eq!(s.frame().unwrap().blue.points[4], 98);

        // Hardware starts Pass 2 at 0:02 directly at 10.0 without sending a blank [0; 5] frame.
        let mut pass2 = pass1.clone();
        pass2.timer = ClockTime::from_seconds(2);
        queue.lock().unwrap().push_back(DeviceEvent::State(pass2));
        s.pump(ms(40));
        assert_eq!(s.frame().unwrap().red.points, [100; 5]);
        assert_eq!(s.frame().unwrap().blue.points, [100; 5]);
        assert!(!s.judge_locked());
        let attempt2 = s.judge_attempt(j5).unwrap();
        for at in [45, 46] {
            s.handle(
                MatCommand::PhonePress {
                    seat: None,
                    attempt: attempt2,
                    input: Input::Judge {
                        judge: j5,
                        button: JudgeButton::Tul {
                            performer: Side::Red,
                            button: champ_bout::TulButton::B1,
                        },
                    },
                },
                ms(at),
            )
            .unwrap();
        }
        s.handle(MatCommand::CaptureTul, ms(50)).unwrap();
        let captured: Vec<_> = s.journal().unwrap().captured_tuls().collect();
        assert_eq!(captured.len(), 2);
        assert_eq!(captured[0].blue[4], 98);
        assert_eq!(captured[1].red[4], 96);
        let mut result = pass1;
        result.timer = ClockTime::from_seconds(3);
        result.red.points[..4].fill(200);
        result.blue.points[..4].fill(200);
        queue.lock().unwrap().push_back(DeviceEvent::State(result));
        s.pump(ms(60));
        assert_eq!(s.frame().unwrap().red.points[4], 196);
        assert_eq!(s.frame().unwrap().blue.points[4], 198);
    }
}
