import { invoke } from "@tauri-apps/api/core";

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
