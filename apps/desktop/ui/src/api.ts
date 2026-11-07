import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { BoardView, MatCommand, OperatorView } from "./lib/view";

export type Language = "ru" | "en";
export interface Settings {
  schema: number;
  language: Language;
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

export function sendCommand(cmd: MatCommand): Promise<void> {
  return invoke<void>("mat_command", { cmd });
}

/**
 * The mat refused a command until the operator confirms it (`MatError::NeedsConfirmation`).
 * The shell answers with the error's text; its variant name is accepted too.
 */
export function needsConfirmation(error: unknown): boolean {
  const text = typeof error === "string" ? error : error instanceof Error ? error.message : JSON.stringify(error);
  return /NeedsConfirmation|needs the operator's confirmation/.test(text ?? "");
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
