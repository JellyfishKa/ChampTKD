// Hand-written mirror of the views and commands of `champ-mat` (views.rs, session.rs). The
// serde shapes are the contract; the JSON fixtures in `src/fixtures` are checked against these
// types in `fixtures.test.ts`. Red and blue stay named fields: only the screens put them left
// or right.

// ---- primitives from champ-core and champ-bout ----

export const SIDES = ["Red", "Blue"] as const;
export type Side = (typeof SIDES)[number];
export type DivisionId = number;
export type DivisionEntryId = number;
export type PromptId = number;
/** A judge's number, 1 to 5. */
export type JudgeId = number;

export type BoutKey = { Main: { round: number; pair: number } } | "ThirdPlace";

export const PLACE_UNITS = ["SharedThird", "Eliminated", "Withdrawn"] as const;
export type Place =
  | { Exact: number }
  | (typeof PLACE_UNITS)[number]
  | { Range: { from: number; to: number } };

export const DIVISION_STATES = ["Draft", "Drawn", "Running", "Finished"] as const;
export type DivisionState = (typeof DIVISION_STATES)[number];
export const BOUT_MODES = ["Sparring", "Tul", "TeamTul", "TraditionalSparring", "TeamSparring"] as const;
export type BoutMode = (typeof BOUT_MODES)[number];
export const DEVICE_KINDS = ["Hardware", "Emulator", "Manual"] as const;
export type DeviceKind = (typeof DEVICE_KINDS)[number];
export const ROUND_KINDS = ["Regular", "Extra", "FirstTechnical"] as const;
export type RoundKind = (typeof ROUND_KINDS)[number];
export const RULE_TIMER_KINDS = ["NoShow", "CoachReplacement", "Medical", "Equipment"] as const;
export type RuleTimerKind = (typeof RULE_TIMER_KINDS)[number];

export const WIN_BY = ["Votes", "ExtraRound", "FirstTechnical", "Warnings", "PenaltySum", "Disqualification", "NoShow", "EquipmentNotReplaced", "CoachNotReplaced", "MedicalTimeExceeded", "CannotContinueOpponentAtFault", "CannotContinueOwnFault", "BothInjuredOnPoints", "RefusedOfficials", "ProtestDecision", "MatchScore", "Operator"] as const;
export type WinBy = (typeof WIN_BY)[number];

export interface Votes {
  red: number;
  draw: number;
  blue: number;
}

export interface TeamTally {
  red: number;
  blue: number;
  draws: number;
}

export interface ClockTime {
  minutes: number;
  seconds: number;
}

export interface SideState {
  points: [number, number, number, number, number];
  remarks: number;
  warnings: number;
}

/** `BoutState` is serialised without a rename: its fields are snake_case. */
export interface BoutState {
  mode: BoutMode;
  timer: ClockTime;
  red: SideState;
  blue: SideState;
  round: number;
  round_kind: RoundKind;
  votes: Votes;
  flags: { in_break: boolean; main_timer_running: boolean; extra_timer_running: boolean };
  team: TeamTally | null;
}

export type Prompt =
  | { DisqualifyNow: { side: Side; remarks: number; warnings: number } }
  | { ResultDiffersFromDevice: { device: Votes; computed: Votes } }
  | { TrueScoreBelowZero: { side: Side; judge: JudgeId; true_points: number } }
  | { TeamTallyDiffersFromDevice: { device: TeamTally; computed: TeamTally } }
  | { TulTotalDiffersFromDevice: { side: Side; judge: JudgeId; device: number; computed: number } }
  /** A traditional attempt held for the operator: the votes give it to `winner`, but the run may be Red's again. */
  | { TraditionalWinnerHeld: { winner: Side } };

export const SETUP_ERROR_UNITS = ["RuleSetNeedsSparringMode"] as const;
export type SetupError =
  | { RoundSecondsOutOfRange: number }
  | { RoundsOutOfRange: number }
  | { BreakSecondsOutOfRange: number }
  | { TeamSparringNeedsFiveRounds: number }
  | { TulsPerMeetingOutOfRange: number }
  | (typeof SETUP_ERROR_UNITS)[number]
  | { TooManyMissingMembers: number };

export const DEVICE_ERROR_UNITS = ["NotConnected", "Unsupported", "BoutInProgress"] as const;
export type DeviceError = (typeof DEVICE_ERROR_UNITS)[number] | { InvalidSetup: SetupError };

export type SetupDifference =
  | { Mode: { expected_code: string; shown: BoutMode } }
  | { RoundTime: { expected: ClockTime; shown: ClockTime } }
  | { Rounds: { expected: number; shown: number } };

export const LINK_LINE_UNITS = ["Searching", "DriverMissing"] as const;
export type LinkLine =
  | (typeof LINK_LINE_UNITS)[number]
  | { PortOpenSilent: { port: string } }
  | { Connected: { port: string } };

export interface DamagedJournal {
  kept: string;
  /** `0` for a journal that was not there at all: `kept` is where it was looked for. */
  lost_from: number | null;
}

export const BANNER_UNITS = ["JournalFailed", "LinkLost"] as const;
export type Banner =
  | (typeof BANNER_UNITS)[number]
  | { DeviceRestarted: { last: BoutState } }
  | { Resumed: { damaged: DamagedJournal | null } }
  | { JournalDamaged: DamagedJournal };

export const HINT_UNITS = ["StaleBoard"] as const;
export type PanelSetupStatus =
  | "Queued" | "WaitingForPort" | "WaitingForIdle" | "Written" | "WriteFailed" | "Refused" | "Uncertain";
export type Hint =
  | (typeof HINT_UNITS)[number]
  | { SetupNotSent: DeviceError }
  | { PhoneDisconnected: { judge: JudgeId } }
  | { PanelSetup: { status: PanelSetupStatus; retry: number | null; category?: { full: number; local: number } } }
  | { SetUpTheBox: SetupDifference[] }
  | { SetTheTime: { from: ClockTime } };

// ---- the hall's board ----

export type StageView =
  | { kind: "final" }
  | { kind: "semifinal" }
  | { kind: "quarterfinal" }
  | { kind: "fraction"; denominator: number }
  | { kind: "thirdPlace" };

export interface BoutPositionView {
  stage: StageView;
  /** 1-based, among the round's real bouts. */
  index: number;
  count: number;
}

export interface BoardHeader {
  mat: number | null;
  category: string;
  position: BoutPositionView | null;
}

export interface PersonLine {
  name: string;
  club: string;
}

export interface BoardSide {
  name: string;
  club: string;
  /** Five places; `null` for the fifth judge's in sparring. Tenths in the tul-like modes. */
  cells: (number | null)[];
  remarks: number;
  warnings: number;
  /** The sum of the cells in the tul-like modes; `null` where the votes are the total. */
  total: number | null;
}

export interface RoundLine {
  kind: RoundKind;
  /** `null` in the extra round and the first technical. */
  index: number | null;
  count: number;
}

export interface PairLine {
  header: BoardHeader;
  red: PersonLine;
  blue: PersonLine;
}

export const TUL_STAGES = ["ready", "firstTul", "secondTul", "result"] as const;
export type TulStage = (typeof TUL_STAGES)[number];

export interface TulStageView {
  stage: TulStage;
  attempt: number;
  tieBreak: boolean;
  tuls: number;
}

export const TRADITIONAL_STAGES = ["ready", "running", "ended"] as const;
export type TraditionalStageView = (typeof TRADITIONAL_STAGES)[number];

export interface FightLine {
  fight: number;
  votes: Votes;
  winner: Side | null;
  differences: [number, number, number, number];
}

export interface LeaderRow {
  rank: number | null;
  name: string;
  club: string;
  total: number;
  strikesDone: number;
  strikesTotal: number;
  finished: boolean;
  eliminated: boolean;
  withdrawn: boolean;
  inReround: boolean;
}

export type BoardView =
  | { screen: "waiting"; tournament: string; next: PairLine | null }
  | {
      screen: "sparring";
      header: BoardHeader;
      time: string;
      round: RoundLine;
      paused: boolean;
      inBreak: boolean;
      red: BoardSide;
      blue: BoardSide;
      votes: Votes | null;
      winner: Side | null;
      winnerHidden?: boolean;
    }
  | {
      screen: "tul";
      header: BoardHeader;
      team: boolean;
      tulName: string | null;
      stage: TulStageView;
      red: BoardSide;
      blue: BoardSide;
      votes: Votes | null;
      winner: Side | null;
      passScores?: {
        pass: number;
        tulName?: string | null;
        redVotes: number;
        blueVotes: number;
        drawVotes: number;
      }[];
    }
  | {
      screen: "traditional";
      header: BoardHeader;
      time: string;
      stage: TraditionalStageView;
      red: BoardSide;
      blue: BoardSide;
      winner: Side | null;
      winnerHidden?: boolean;
    }
  | {
      screen: "teamSparring";
      header: BoardHeader;
      time: string;
      fight: number;
      paused: boolean;
      inBreak: boolean;
      red: BoardSide;
      blue: BoardSide;
      tally: TeamTally;
      fights: FightLine[];
      winner: Side | null;
      winnerHidden?: boolean;
    }
  | { screen: "leaders"; header: BoardHeader; rows: LeaderRow[] };

export type BoardScreen = BoardView["screen"];

// ---- the operator's screen ----

export interface DeviceLine {
  kind: DeviceKind;
  /** `null` for the emulator and manual entry. */
  link: LinkLine | null;
}

export interface DivisionRow {
  id: DivisionId;
  label: string;
  state: DivisionState;
  played: number;
  bouts: number;
  scored: boolean;
  selected: boolean;
  onBoard: boolean;
}

export const CELL_STATES = ["waiting", "ready", "selected", "onBoard", "played", "bye"] as const;
export type CellState = (typeof CELL_STATES)[number];

/** An entrant in the operator's bracket: the board's line plus the draw number. */
export interface EntrantLine extends PersonLine {
  coach?: string;
  region?: string;
  /** `null` before the draw. */
  number: number | null;
  /** A team's name stays whole; a person's is shortened to the surname and initials. */
  team: boolean;
}

export interface BracketCell {
  key: BoutKey;
  number: number | null;
  position: BoutPositionView | null;
  red: EntrantLine | null;
  blue: EntrantLine | null;
  winner: Side | null;
  state: CellState;
}

export interface PlaceLine {
  place: Place;
  entrant: PersonLine;
}

export interface BracketView {
  rounds: BracketCell[][];
  thirdPlace: BracketCell | null;
  places: PlaceLine[];
}

export interface ScoredView {
  closed?: boolean;
  canClose?: boolean;
  powerMeter?: boolean;
  rows: LeaderRow[];
  rerounds: number[];
  rounds: ScoredRound[];
}

export interface StrikeLabel {
  number: number;
  name: string | null;
}

export interface ScoredRound {
  roundNo: number;
  contestedPlace: number | null;
  basis?: ReroundBasis;
  targetBoards?: number;
  strikeLabels: StrikeLabel[];
  entries: { entrant: DivisionEntryId; name: string; withdrawn: boolean; strikes: (StrikeResult | null)[]; revisions?: number[]; details?: EntrantLine }[];
}

export interface TulPick {
  preview?: string;
  passNo: number;
  tieBreak: boolean;
  chosen: string | null;
  available: string[];
}

export interface TeamFighter {
  id: number;
  name: string;
}

export interface TeamPair {
  fight: number;
  red: number;
  blue: number;
}

export interface TeamMatchView {
  started: boolean;
  redAbsent: number;
  blueAbsent: number;
  absentPenalty: number;
  regularFights: number;
  tally: TeamTally;
  fights: FightLine[];
  redRoster?: TeamFighter[];
  blueRoster?: TeamFighter[];
  lineup?: TeamPair[];
  extraDue: boolean;
  redFighters: string[];
  blueFighters: string[];
  extraFighters: [string, string] | null;
}

export interface DivisionDetail {
  id: DivisionId;
  label: string;
  bracket: BracketView | null;
  scored: ScoredView | null;
}

export const BOUT_PHASES = ["selected", "staleBoard", "ready", "running", "paused", "break", "tiedWait", "ended"] as const;
export type BoutPhase = (typeof BOUT_PHASES)[number];

export interface BoutPanel {
  division: DivisionId;
  key: BoutKey;
  number: number;
  onBoard: boolean;
  phase: BoutPhase;
  board: BoardView;
}

export interface PromptView {
  id: PromptId;
  prompt: Prompt;
}

export interface RuleTimersView {
  active: { kind: RuleTimerKind; side: Side; seconds: number; paused?: boolean } | null;
  medicalLeft: { red: number; blue: number };
}

export type PrimaryAction =
  | { action: "showOnBoard" }
  | {
      action: "confirmWinner";
      winner: Side;
      by: WinBy;
      name: string;
      storedAs: WinBy | null;
    }
  | { action: "nextBout"; division: DivisionId; key: BoutKey }
  | { action: "setUpBox"; mode: BoutMode; time: string | null }
  | { action: "none" };

export interface OperatorView {
  resultRevision?: number;
  lastResultTarget?: BoutTarget | null;
  finalRecovery?: { division: number; untilMs: number; interlude: number | null };
  extraPair?: { division: DivisionId; key: BoutKey; untilMs: number };
  panelResume?: { attempt: number; timer: ClockTime; round: number };
  panelCarryActive?: boolean;
  device: DeviceLine;
  banner: Banner | null;
  resultsBehind: number;
  hints: Hint[];
  divisions: DivisionRow[];
  selectedDivision: DivisionDetail | null;
  bout: BoutPanel | null;
  prompts: PromptView[];
  ruleTimers: RuleTimersView;
  primaryAction: PrimaryAction;
  canUndo: boolean;
  winnerDisplay?: boolean;
  tulPicker?: TulPick[];
  tulCapture?: { captured: number; required: number; canCapture: boolean };
  teamMatch?: TeamMatchView;
  hybridJudges?: JudgeSource[];
  sourceChanges?: JudgeSourceChange[];
}

export type JudgeSource = "Default" | "Phone";
export type JudgeSourceChange = {
  attempt: number;
  judge: JudgeId;
  source: JudgeSource;
  before: [number, number];
  after: [number, number];
  tul: boolean;
};

// ---- commands (`MatCommand`: serde's external tagging, snake_case fields) ----

export type TulButton = "B1" | "B2" | "B3";

export type JudgeButton =
  | { Point: { side: Side; value: number } }
  | { Cancel: { side: Side; value: number } }
  | { Tul: { performer: Side; button: TulButton } }
  | { TulCancel: { performer: Side; button: TulButton } };

/** The timekeeper's console keys; the list follows `TkButton` in champ-bout. */
export type TkButton =
  | "Start"
  | "Stop"
  | "Pause"
  | "RoundAbort"
  | "TechPause"
  | "Equipment"
  | "Doctor"
  | "FirstTechnical"
  | "F1"
  | "F2"
  | "F3"
  | "F4";

export type Input =
  | { Judge: { judge: JudgeId; button: JudgeButton } }
  | { Timekeeper: TkButton }
  | {
      Operator:
        | { RuleTimer: { kind: RuleTimerKind; side: Side } }
        | { DisqualifyFighter: { side: Side } };
    }
  | { Penalty: { side: Side; kind: "Remark" | "Warning"; cancel: boolean } };

export type Edit =
  | { Timer: ClockTime }
  | { Points: { side: Side; judge: JudgeId; value: number } }
  | { Remarks: { side: Side; value: number } }
  | { Warnings: { side: Side; value: number } }
  | { Round: number }
  | { DeclareWinner: { winner: Side; by: WinBy } };

export type TulSelection = "Assigned" | { Drawn: { seed: number } } | "Manual";
export type StrikeResult = { Points: number } | "Refused" | "Void";
export type ReroundBasis = { DrawnStrike: number } | { ChairChoice: "Hand" | "Foot" };
export type DeviceChoice = "Auto" | "Hardware" | "Emulator" | "Manual";

export interface BoutTarget {
  revision?: number;
  division: DivisionId;
  key: BoutKey;
}

export type UndoScope = "Board" | "LastConfirmed";

export type MatCommand =
  /** Refused with `NeedsConfirmation` while the bout on the board was played, unless `confirmed`. */
  | { SelectDivision: { division: DivisionId; confirmed: boolean } }
  | { SelectBout: { division: DivisionId; key: BoutKey; confirmed: boolean } }
  | "ShowOnBoard"
  | { ConfirmResult: { winner: Side; by: WinBy; target?: BoutTarget } }
  | { AwardVictory: { winner: Side; by: WinBy; target?: BoutTarget } }
  | { UndoResult: { confirmed: boolean; scope?: UndoScope; target?: BoutTarget } }
  | { ReopenBout: { key: BoutKey; confirmed: boolean } }
  | { SetWinnerDisplay: { visible: boolean } }
  | { Press: Input }
  | { ManualEdit: Edit }
  | { RuleTimer: { kind: RuleTimerKind; side: Side } }
  | { SetRuleTimerPaused: { paused: boolean } }
  | "StopRuleTimer"
  | { ChooseTul: { pass_no: number; tul: string; selection: TulSelection } }
  | "CaptureTul"
  | { DrawTul: { pass_no: number; seed: number } }
  | { PreviewTulDraw: { pass_no: number; seed: number } }
  | { ConfirmTulDraw: { pass_no: number } }
  | {
      StartTeamMatch: {
        coin_winner: Side | null;
        first_out: Side | null;
        red_absent: number;
        blue_absent: number;
        absent_penalty: number;
      };
    }
  | { TeamBoutFighters: TeamPair }
  | { ExtraBoutFighters: { red: string; blue: string } }
  | {
      SetStrike: {
        division: DivisionId;
        entrant: DivisionEntryId;
        round_no: number;
        strike_no: number;
        result: StrikeResult;
        expected_revision?: number;
      };
    }
  | { SwitchDevice: DeviceChoice }
  | { SetJudgeSource: { judge: JudgeId; source: JudgeSource } }
  | { ConfirmJudgeSource: JudgeSourceChange }
  | { RetryPanelSetup: { attempt: number } }
  | "ClearHybridOverrides"
  | { OpenReround: { division: DivisionId; contested_place: number; basis: ReroundBasis; target_boards: number | null } }
  | { SetScoredClosed: { division: DivisionId; closed: boolean } }
  | { ShowLeaders: { division: DivisionId } }
  | "TakeOverManually"
  | { ResumePanel: { attempt: number } }
  | { SetTime: ClockTime }
  | { DismissPrompt: PromptId };

// ---- what the fixtures may contain (checked by value in `fixtures.test.ts`) ----

/** Tags of the tagged unions; the lists must cover the types (checked below). */
export const BOARD_SCREENS = ["waiting", "sparring", "tul", "traditional", "teamSparring", "leaders"] as const;
export const STAGE_KINDS = ["final", "semifinal", "quarterfinal", "fraction", "thirdPlace"] as const;
export const ACTIONS = ["showOnBoard", "confirmWinner", "nextBout", "setUpBox", "none"] as const;

type Covers<U, L extends readonly unknown[]> = [U] extends [L[number]] ? true : never;
export const TAG_LISTS_COVER_THE_TYPES: [
  Covers<BoardView["screen"], typeof BOARD_SCREENS>,
  Covers<StageView["kind"], typeof STAGE_KINDS>,
  Covers<PrimaryAction["action"], typeof ACTIONS>,
] = [true, true, true];

/** Every string of a view that is not free text. */
export const KNOWN_LITERALS: ReadonlySet<string> = new Set<string>([
  ...SIDES, ...DIVISION_STATES, ...BOUT_MODES, ...DEVICE_KINDS, ...ROUND_KINDS,
  ...RULE_TIMER_KINDS, ...WIN_BY, ...TUL_STAGES, ...TRADITIONAL_STAGES, ...CELL_STATES,
  ...BOUT_PHASES, ...PLACE_UNITS, ...SETUP_ERROR_UNITS, ...DEVICE_ERROR_UNITS,
  ...LINK_LINE_UNITS, ...BANNER_UNITS, ...HINT_UNITS, ...BOARD_SCREENS, ...STAGE_KINDS,
  ...ACTIONS, "ThirdPlace", "Refused", "Void", "Hand", "Foot",
  "Default", "Phone", "Queued", "WaitingForPort", "WaitingForIdle", "Written", "WriteFailed", "Uncertain",
]);

/** Fields whose strings are free text: names, clubs, titles, ports, paths, clock faces. */
export const FREE_TEXT_FIELDS: ReadonlySet<string> = new Set([
  "name", "club", "category", "tournament", "tulName", "label", "port", "kept", "time", "expected_code",
  "chosen", "available", "redFighters", "blueFighters", "extraFighters",
]);

/** Every key a view may carry: field names and the variant names of externally tagged enums. */
export const KNOWN_KEYS: ReadonlySet<string> = new Set([
  "panelResume", "panelCarryActive", "finalRecovery", "extraPair", "untilMs", "interlude",
  // boards
  "screen", "tournament", "next", "header", "mat", "category", "position", "stage", "index", "count",
  "kind", "denominator", "name", "club", "time", "round", "paused", "inBreak", "red", "blue", "votes",
  "winner", "winnerHidden", "draw", "team", "tulName", "attempt", "tieBreak", "tuls", "cells", "remarks", "warnings",
  "passScores", "pass", "redVotes", "blueVotes", "drawVotes",
  "total", "fight", "tally", "draws", "fights", "differences", "rows", "rank", "strikesDone",
  "strikesTotal", "finished", "eliminated", "withdrawn", "inReround",
  // operator
  "device", "link", "banner", "resultsBehind", "hints", "divisions", "selectedDivision", "bout",
  "prompts", "ruleTimers", "primaryAction", "canUndo", "resultRevision", "lastResultTarget", "revision", "winnerDisplay", "id", "label", "state", "played", "bouts",
  "scored", "closed", "canClose", "powerMeter", "selected", "onBoard", "bracket", "rounds", "thirdPlace", "places", "key", "number",
  "place", "entrant", "rerounds", "division", "phase", "board", "prompt", "active", "seconds",
  "medicalLeft", "action", "by", "storedAs", "mode", "coach", "region", "details",
  "tulPicker", "passNo", "chosen", "preview", "available", "teamMatch", "started", "redAbsent", "blueAbsent", "absentPenalty",
  "regularFights", "extraDue", "redFighters", "blueFighters", "extraFighters", "roundNo", "contestedPlace",
  "redRoster", "blueRoster", "lineup",
  "strikeLabels", "entries", "strikes", "Points", "basis", "targetBoards", "ChairChoice", "DrawnStrike",
  // externally tagged variants and their fields
  "Main", "pair", "Exact", "Range", "from", "to", "Connected", "PortOpenSilent", "port",
  "DeviceRestarted", "Resumed", "JournalDamaged", "last", "damaged", "kept", "lost_from",
  "SetupNotSent", "PanelSetup", "retry", "status", "full", "local", "SetUpTheBox", "SetTheTime", "InvalidSetup", "Mode", "RoundTime", "Rounds",
  "sourceChanges", "hybridJudges", "attempt", "before", "after", "source", "tul", "PhoneDisconnected",
  "expected", "expected_code", "shown", "minutes", "seconds",
  "RoundSecondsOutOfRange", "RoundsOutOfRange", "BreakSecondsOutOfRange",
  "TeamSparringNeedsFiveRounds", "TulsPerMeetingOutOfRange", "TooManyMissingMembers",
  "DisqualifyNow", "ResultDiffersFromDevice", "TrueScoreBelowZero", "TeamTallyDiffersFromDevice",
  "TulTotalDiffersFromDevice", "TraditionalWinnerHeld", "side", "judge", "true_points", "device", "computed",
  // bout state (snake_case)
  "timer", "points", "round_kind", "flags", "in_break", "main_timer_running", "extra_timer_running",
]);

// ---- the call sheet and the protocol of a bout (views.rs; printed, not shown on the screens) ----

export type SourceKind = "winner" | "loser";

/** The bout a place of a pair comes from. */
export interface BoutSource {
  from: SourceKind;
  number: number;
}

/**
 * With `entrant`: the source says which bout sent him (the winner who advanced); without: which bout
 * he is to come from. Neither: the first round, or a pair that does not exist yet.
 */
export interface CallSlot {
  entrant: EntrantLine | null;
  source: BoutSource | null;
  /** With the entrant unknown: the two who fight the bout it comes from, when both are known. */
  candidates: EntrantLine[];
}

export interface CallPair {
  key: BoutKey;
  number: number | null;
  position: BoutPositionView | null;
  red: CallSlot;
  blue: CallSlot;
  onBoard: boolean;
}

export interface CallCategory {
  division: DivisionId;
  label: string;
  pairs: CallPair[];
}

export interface ReportOfficials {
  chiefJudge: string;
  chiefSecretary: string;
}

export interface CallSheetView {
  officials?: ReportOfficials;
  tournament: string;
  mat: number | null;
  categories: CallCategory[];
  /** Pairs of the queue left off the sheet by its limit. */
  more: number;
}

export type ProtocolStatus =
  | { state: "whole" }
  | { state: "damaged"; records: number }
  | { state: "missing" }
  | { state: "unreadable" };

/** Tul-like bouts count attempts by their place in the meeting: 1 the meeting, 2 the first tie-break. */
export type ProtocolPeriod =
  | { kind: "round"; roundKind: RoundKind; round: number }
  | { kind: "attempt"; attempt: number; stage: number | null };

export type ProtocolChange =
  | { kind: "points"; side: Side; judge: JudgeId; from: number; to: number }
  | { kind: "remarks"; side: Side; from: number; to: number }
  | { kind: "warnings"; side: Side; from: number; to: number }
  | { kind: "roundKind"; from: RoundKind; to: RoundKind }
  | { kind: "team"; from: TeamTally | null; to: TeamTally | null };

export interface ProtocolLine {
  seq: number;
  /** Milliseconds since the Unix epoch. */
  at: number;
  /** The box's clock in the countdown modes. */
  time: string | null;
  period: ProtocolPeriod;
  change: ProtocolChange;
  redTotal: number;
  blueTotal: number;
}

export interface ProtocolOutcome {
  winner: Side;
  by: WinBy;
  name: string;
}

export interface ProtocolView {
  teamFights?: {
    fight: number;
    red: string | null;
    blue: string | null;
    votes: Votes | null;
    winner: Side | null;
    firstTechnique: boolean;
  }[];
  officials?: ReportOfficials;
  division: DivisionId;
  key: BoutKey;
  number: number;
  category: string;
  status: ProtocolStatus;
  mode: BoutMode | null;
  red: PersonLine | null;
  blue: PersonLine | null;
  lines: ProtocolLine[];
  outcome: ProtocolOutcome | null;
  rulesWinner: Side | null;
}
