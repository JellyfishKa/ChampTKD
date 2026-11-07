// Hand-written mirror of the views and commands of `champ-mat` (views.rs, session.rs). The
// serde shapes are the contract; the JSON fixtures in `src/fixtures` are checked against these
// types in `fixtures.test.ts`. Red and blue stay named fields: only the screens put them left
// or right.

// ---- primitives from champ-core and champ-bout ----

export type Side = "Red" | "Blue";
export type DivisionId = number;
export type DivisionEntryId = number;
export type PromptId = number;
/** A judge's number, 1 to 5. */
export type JudgeId = number;

export type BoutKey = { Main: { round: number; pair: number } } | "ThirdPlace";

export type Place =
  | { Exact: number }
  | "SharedThird"
  | { Range: { from: number; to: number } }
  | "Eliminated"
  | "Withdrawn";

export type DivisionState = "Draft" | "Drawn" | "Running" | "Finished";
export type BoutMode = "Sparring" | "Tul" | "TeamTul" | "TraditionalSparring" | "TeamSparring";
export type DeviceKind = "Hardware" | "Emulator" | "Manual";
export type RoundKind = "Regular" | "Extra" | "FirstTechnical";
export type RuleTimerKind = "NoShow" | "CoachReplacement" | "Medical" | "Equipment";

export type WinBy =
  | "Votes"
  | "ExtraRound"
  | "FirstTechnical"
  | "Warnings"
  | "PenaltySum"
  | "Disqualification"
  | "NoShow"
  | "EquipmentNotReplaced"
  | "CoachNotReplaced"
  | "MedicalTimeExceeded"
  | "CannotContinueOpponentAtFault"
  | "CannotContinueOwnFault"
  | "BothInjuredOnPoints"
  | "RefusedOfficials"
  | "ProtestDecision"
  | "MatchScore"
  | "Operator";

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
  | { TulTotalDiffersFromDevice: { judge: JudgeId; device: number; computed: number } };

export type SetupError =
  | { RoundSecondsOutOfRange: number }
  | { RoundsOutOfRange: number }
  | { BreakSecondsOutOfRange: number }
  | { TeamSparringNeedsFiveRounds: number }
  | { TulsPerMeetingOutOfRange: number }
  | "RuleSetNeedsSparringMode"
  | { TooManyMissingMembers: number };

export type DeviceError =
  | "NotConnected"
  | "Unsupported"
  | "BoutInProgress"
  | { InvalidSetup: SetupError };

export type SetupDifference =
  | { Mode: { expected_code: string; shown: BoutMode } }
  | { RoundTime: { expected: ClockTime; shown: ClockTime } }
  | { Rounds: { expected: number; shown: number } };

export type LinkLine =
  | "Searching"
  | "DriverMissing"
  | { PortOpenSilent: { port: string } }
  | { Connected: { port: string } };

export interface DamagedJournal {
  kept: string;
  lost_from: number | null;
}

export type Banner =
  | "JournalFailed"
  | "LinkLost"
  | { DeviceRestarted: { last: BoutState } }
  | { Resumed: { damaged: DamagedJournal | null } }
  | { JournalDamaged: DamagedJournal };

export type Hint =
  | "StaleBoard"
  | { SetupNotSent: DeviceError }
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

export type TulStage = "ready" | "firstTul" | "secondTul" | "result";

export interface TulStageView {
  stage: TulStage;
  attempt: number;
  tieBreak: boolean;
  tuls: number;
}

export type TraditionalStageView = "ready" | "running" | "ended";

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
    }
  | {
      screen: "traditional";
      header: BoardHeader;
      time: string;
      stage: TraditionalStageView;
      red: BoardSide;
      blue: BoardSide;
      winner: Side | null;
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

export type CellState = "waiting" | "ready" | "selected" | "onBoard" | "played" | "bye";

export interface BracketCell {
  key: BoutKey;
  number: number | null;
  position: BoutPositionView | null;
  red: PersonLine | null;
  blue: PersonLine | null;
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
  rows: LeaderRow[];
  rerounds: number[];
}

export interface DivisionDetail {
  id: DivisionId;
  label: string;
  bracket: BracketView | null;
  scored: ScoredView | null;
}

export type BoutPhase =
  | "selected"
  | "staleBoard"
  | "ready"
  | "running"
  | "paused"
  | "break"
  | "tiedWait"
  | "ended";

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
  active: { kind: RuleTimerKind; side: Side; seconds: number } | null;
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
}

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
  | "Doctor";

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
export type DeviceChoice = "Auto" | "Hardware" | "Emulator" | "Manual";

export type MatCommand =
  | { SelectDivision: DivisionId }
  | { SelectBout: { division: DivisionId; key: BoutKey } }
  | "ShowOnBoard"
  | { ConfirmResult: { winner: Side; by: WinBy } }
  | { UndoResult: { confirmed: boolean } }
  | { ReopenBout: { key: BoutKey; confirmed: boolean } }
  | { Press: Input }
  | { ManualEdit: Edit }
  | { RuleTimer: { kind: RuleTimerKind; side: Side } }
  | { ChooseTul: { pass_no: number; tul: string; selection: TulSelection } }
  | {
      StartTeamMatch: {
        coin_winner: Side | null;
        first_out: Side | null;
        red_absent: number;
        blue_absent: number;
        absent_penalty: number;
      };
    }
  | { ExtraBoutFighters: { red: string; blue: string } }
  | {
      SetStrike: {
        division: DivisionId;
        entrant: DivisionEntryId;
        round_no: number;
        strike_no: number;
        result: StrikeResult;
      };
    }
  | { SwitchDevice: DeviceChoice }
  | "TakeOverManually"
  | { SetTime: ClockTime }
  | { DismissPrompt: PromptId };
