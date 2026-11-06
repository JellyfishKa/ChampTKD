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

export function appVersion(): Promise<string> {
  return invoke<string>("app_version");
}
