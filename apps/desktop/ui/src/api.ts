import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { BoardPresentation, EquipmentStatus } from "./equipment/equipment";
import type {
  BoutKey,
  CallSheetView,
  DivisionId,
  JudgeId,
  MatCommand,
  OperatorView,
  ProtocolView,
} from "./lib/view";

export type Language = "ru" | "en";
export type DeviceChoice = "Auto" | "Hardware" | "Emulator" | "Manual";
export interface Settings {
  schema: number;
  language: Language;
  /** The monitor the hall's board goes to; `null` picks the first that is not the main one. */
  board_monitor: string | null;
  animations: boolean;
  device: DeviceChoice;
  last_tournament: string | null;
}

export function getSettings(): Promise<Settings> {
  return invoke<Settings>("get_settings");
}

/** What the hall's board reads of the settings, and all it may read of them. */
export type BoardSettings = Pick<Settings, "language" | "animations">;

export function getBoardSettings(): Promise<BoardSettings> {
  return invoke<BoardSettings>("get_board_settings");
}

/** The language or the animations changed: the hall's board takes them at once. */
export function onBoardSettings(handler: (settings: BoardSettings) => void): Promise<() => void> {
  return listen<BoardSettings>("board-settings", (e) => handler(e.payload));
}

export function setLanguage(language: Language): Promise<Settings> {
  return invoke<Settings>("set_language", { language });
}

/** Sends a UI error to the application log. Never throws or rejects. */
export function logUiError(message: string): void {
  invoke("log_ui_error", { message }).catch(() => {});
}

export function appVersion(): Promise<string> {
  return invoke<string>("app_version");
}

// ---- the mat and the board (commands and events of the Tauri shell) ----

/** Why the last tournament was not opened at startup; the start screen says it in words. */
export interface StartupNotice {
  kind: "LastTournamentMissing" | "LastTournamentLocked" | "LastTournamentUnreadable";
  path: string;
}

export interface TournamentStatus {
  /** False: no tournament is open, and the start screen is shown. */
  open: boolean;
  notice: StartupNotice | null;
  /** A training tournament is on file: it can go on, or start again. */
  trainingExists: boolean;
}

export function tournamentOpen(): Promise<TournamentStatus> {
  return invoke<TournamentStatus>("tournament_open");
}

/** The shell's startup is done: `tournamentOpen` has its final answer. */
export function onTournamentStatus(handler: () => void): Promise<() => void> {
  return listen<null>("tournament-status", () => handler());
}

/**
 * The training tournament: the one on file goes on, or a new one is made; `fresh` makes a new one
 * in place of the old. Rejects with a `CommandError` (`AlreadyOpen`, `TrainingFailed`,
 * `SettingsNotSaved`).
 */
export function startTrainingTournament(fresh: boolean): Promise<void> {
  return invoke<void>("start_training_tournament", { fresh });
}

/**
 * How `sendCommand` rejects. `kind` is the mat's error by name (`NeedsConfirmation`,
 * `JournalBehind`: a warning, the result is saved; `BoutRunning`, ...), or the shell's own
 * `BadCommand` and `NotOpen`. `message` is one line, for the log rather than the operator.
 */
export interface CommandError {
  kind: string;
  message: string;
}

export function isCommandError(e: unknown): e is CommandError {
  return (
    typeof e === "object" &&
    e !== null &&
    typeof (e as CommandError).kind === "string" &&
    typeof (e as CommandError).message === "string"
  );
}

/** Rejects with a `CommandError`. */
export function sendCommand(cmd: MatCommand): Promise<void> {
  return invoke<void>("mat_command", { cmd });
}

/** The mat refused a command until the operator confirms it (`MatError::NeedsConfirmation`). */
export function needsConfirmation(error: unknown): boolean {
  return isCommandError(error) && error.kind === "NeedsConfirmation";
}

export function getOperatorView(): Promise<OperatorView> {
  return invoke<OperatorView>("get_operator_view");
}

export function getBoardView(): Promise<BoardPresentation> {
  return invoke<BoardPresentation>("get_board_view");
}

/** Resolves with the function that stops listening. */
export function onOperatorView(handler: (view: OperatorView) => void): Promise<() => void> {
  return listen<OperatorView>("mat-operator", (e) => handler(e.payload));
}

/** Resolves with the function that stops listening. */
export function onBoardView(handler: (view: BoardPresentation | null) => void): Promise<() => void> {
  return listen<BoardPresentation | null>("mat-board", (e) => handler(e.payload));
}

/** The mat stopped on a fault and was opened again from its journal; the reason is in the log. */
export function onMatPanic(handler: () => void): Promise<() => void> {
  return listen<null>("mat-panic", () => handler());
}

/** Why the mat cannot be opened, by the kind of its error; the text is in the log only. */
export interface MatUnavailable {
  kind: string;
}

/** The mat cannot be opened, and the shell keeps trying. */
export function onMatUnavailable(handler: (u: MatUnavailable) => void): Promise<() => void> {
  return listen<MatUnavailable>("mat-unavailable", (e) => handler(e.payload));
}

// ---- printing (queries of the Tauri shell; `MatSession::call_sheet_first`, `bout_protocol`) ----

/** The mat's queue for the judges at the participants' area: the first `limit` pairs, or all of them. */
export function getCallSheet(limit: number | null): Promise<CallSheetView> {
  return invoke<CallSheetView>("get_call_sheet", { limit });
}

/** The protocol of a bout from its journal. */
export function getBoutProtocol(division: DivisionId, key: BoutKey): Promise<ProtocolView> {
  return invoke<ProtocolView>("get_bout_protocol", { division, key });
}

export function getEquipmentStatus(): Promise<EquipmentStatus> {
  return invoke<EquipmentStatus>("equipment_status");
}

export function chooseBoardMonitor(name: string | null): Promise<void> {
  return invoke("choose_board_monitor", { name });
}

export function showBoardPreview(on: boolean): Promise<void> {
  return invoke("show_board_preview", { on });
}

export function testSound(): Promise<void> {
  return invoke("test_sound", { cue: "RoundStart" });
}

export function setEquipmentPicture(on: boolean): Promise<void> {
  return invoke("set_equipment_picture", { on });
}

export function simulateHandset(judge: JudgeId): Promise<void> {
  return invoke("simulate_handset", { judge });
}

export function setPortOverride(port: string | null): Promise<void> {
  return invoke("set_port_override", { port });
}

export function finishEquipmentCheck(): Promise<void> {
  return invoke("finish_equipment_check");
}
