import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { BoardView, MatCommand, OperatorView } from "./lib/view";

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

/** False: no tournament is open, and the start screen is shown. */
export function tournamentOpen(): Promise<boolean> {
  return invoke<boolean>("tournament_open");
}

export function startTrainingTournament(): Promise<void> {
  return invoke<void>("start_training_tournament");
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

export function getOperatorView(): Promise<OperatorView> {
  return invoke<OperatorView>("get_operator_view");
}

export function getBoardView(): Promise<BoardView> {
  return invoke<BoardView>("get_board_view");
}

/** Resolves with the function that stops listening. */
export function onOperatorView(handler: (view: OperatorView) => void): Promise<() => void> {
  return listen<OperatorView>("mat-operator", (e) => handler(e.payload));
}

/** Resolves with the function that stops listening. */
export function onBoardView(handler: (view: BoardView) => void): Promise<() => void> {
  return listen<BoardView>("mat-board", (e) => handler(e.payload));
}

/** The mat stopped on a fault and was opened again from its journal; `text` is for the log. */
export function onMatPanic(handler: (text: string) => void): Promise<() => void> {
  return listen<string>("mat-panic", (e) => handler(e.payload));
}

/** The mat cannot be opened, and the shell keeps trying; `text` says why. */
export function onMatUnavailable(handler: (text: string) => void): Promise<() => void> {
  return listen<string>("mat-unavailable", (e) => handler(e.payload));
}
