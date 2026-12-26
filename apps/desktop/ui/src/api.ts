import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { BoardPresentation, EquipmentStatus, HandsetAction } from "./equipment/equipment";
import type {
  BoutKey,
  BracketView,
  CallSheetView,
  DivisionId,
  JudgeId,
  MatCommand,
  OperatorView,
  ProtocolView,
  ReportOfficials,
  Side,
} from "./lib/view";

export type { ReportOfficials } from "./lib/view";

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
export interface WinnerDisplay {
  seconds: number | null;
  showScore: boolean;
}

export type BoardSettings = Pick<Settings, "language" | "animations"> & { winnerDisplay?: WinnerDisplay };

export function setWinnerDisplay(display: WinnerDisplay): Promise<void> {
  return invoke("set_winner_display", { display });
}

export function setAnimations(animations: boolean): Promise<void> {
  return invoke("set_animations", { animations });
}

export function setDeviceMode(device: DeviceChoice): Promise<void> {
  return invoke("set_device_mode", { device });
}

export type PhoneRole =
  | { kind: "judge"; judge: JudgeId }
  | { kind: "timekeeper" }
  | { kind: "callSheet" }
  | { kind: "viewer" };

export interface PhoneSeatInfo {
  role: PhoneRole;
  label: string;
  online: boolean;
  lastSeenMs: number;
  rttMs: number | null;
  batteryPct: number | null;
  lastPressMs: number | null;
  acceptedPresses?: number;
  refusedRequests?: number;
  unconfirmedPresses?: number;
}

export interface PhoneServerStatus {
  running: boolean;
  port: number;
  url: string;
  addresses: string[];
  qrSvg: string;
  pin: string;
  locked: boolean;
  allowTimekeeper: boolean;
  autoHybrid: boolean;
  seats: PhoneSeatInfo[];
  callSheetViewers: number;
  viewerPin?: string;
  attendanceDetails?: {
    key: string;
    name: string;
    category: string;
    status: "called" | "present" | "absent";
    changedMs: number;
    revision: number;
  }[];
  attendance?: Record<string, "called" | "present" | "absent">;
}

export function getPhoneServerStatus(): Promise<PhoneServerStatus | null> {
  return invoke<PhoneServerStatus | null>("phone_server_status");
}

export function getPhoneWifiQr(ssid: string, password: string): Promise<string> {
  return invoke<string>("phone_wifi_qr", { ssid, password });
}

export function getCurrentWifiSsid(): Promise<string | null> {
  return invoke<string | null>("phone_current_wifi_ssid");
}

export function startPhoneServer(): Promise<PhoneServerStatus> {
  return invoke<PhoneServerStatus>("start_phone_server");
}

export function stopPhoneServer(): Promise<void> {
  return invoke("stop_phone_server");
}

export function setPhoneServerOptions(options: {
  locked?: boolean;
  allowTimekeeper?: boolean;
  autoHybrid?: boolean;
}): Promise<PhoneServerStatus> {
  return invoke<PhoneServerStatus>("set_phone_server_options", options);
}

export function kickPhoneRole(role: PhoneRole): Promise<PhoneServerStatus> {
  return invoke<PhoneServerStatus>("kick_phone_role", { role });
}

export function clearPhoneAttendance(key: string, revision: number): Promise<PhoneServerStatus> {
  return invoke("clear_phone_attendance", { key, revision });
}

export type MatMark = "called" | "present" | "absent";
export interface MatAttendance {
  scope: number;
  division: string | null;
  athletes: { key: string; name: string; club: string; team: boolean; drawNumber?: number | null }[];
  attendance: Record<string, MatMark>;
  revisions: Record<string, number>;
}
export const getPhoneAttendance = () => invoke<MatAttendance>("get_phone_attendance");
export const setPhoneAttendance = (scope: number, key: string, status: MatMark | null, revision: number) =>
  invoke<MatAttendance>("set_phone_attendance", { scope, key, status, revision });
export const onPhoneAttendance = (refresh: () => void) => listen("phone-attendance-changed", refresh);

export function regeneratePhonePin(): Promise<PhoneServerStatus> {
  return invoke<PhoneServerStatus>("regenerate_phone_pin");
}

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

export function exportDiagnosticsLogs(): Promise<string | null> {
  return invoke<string | null>("export_diagnostics_logs");
}

// ---- the mat and the board (commands and events of the Tauri shell) ----

export interface HostCategory {
  id: number;
  secretary?: { key: string; version: string };
  assignmentRevision?: string | null;
  released?: boolean;
  pendingTo?: number | null;
  transfer?: {
    seq: number; atMs: number; fromMat: number; toMat: number; requestedBy: number;
    revision: string; previousRevision: string | null;
  };
  label: string;
  mat: number | null;
  participants: number;
  started: boolean;
  onBoard: boolean;
  state: import("./lib/view").DivisionState;
  boutFormat: SecretaryBoutFormat | null;
  formatLocked: boolean;
}

export interface HostCategoryOverview {
  /** Network operators may inspect other mats and request a category only for their own. */
  client?: boolean;
  currentMat: number | null;
  divisions: HostCategory[];
  mats: { mat: number; categories: number; participants: number }[];
}
export interface CategoryPreview {
  mat: number | null;
  bracket: import("./lib/view").BracketView | null;
  entries: { name: string; club: string }[];
}
export function getCategoryPreview(division: number): Promise<CategoryPreview> {
  return invoke("category_preview", { division });
}
export function getHostCategoryOverview(secretary?: boolean): Promise<HostCategoryOverview | null> {
  return invoke("host_category_overview", { secretary });
}
export function assignHostCategory(division: number, mat: number | null, confirmed: boolean, source: number | null, expectedRevision?: string, secretaryVersion?: string): Promise<HostCategoryOverview> {
  return invoke("host_assign_category", { division, mat, confirmed, expectedMat: source ?? 0, expectedRevision, secretaryVersion });
}
export function cancelHostCategoryAssignment(division: number, secretaryVersion?: string): Promise<void> {
  return invoke("host_cancel_category_assignment", { division, secretaryVersion });
}
export function saveHostCategoryFormat(division: number, format: SecretaryBoutFormat): Promise<HostCategoryOverview> {
  return invoke("host_save_category_format", { division, format });
}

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

/** A successful reset returns the verified backup path. Ordinary finish returns null. */
export function finishMatSession(backup: boolean): Promise<string | null> {
  return invoke<string | null>("finish_mat_session", { backup });
}

/** Re-read the current mat status after startup or when a session ends. */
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

export interface SecretaryInput {
  groupEdits?: SecretaryGroupEdit[];
  bracketEdits?: SecretaryBracketEdit[];
  name: string;
  signups: string;
  date?: { year: number; month: number; day: number };
  endDate?: { year: number; month: number; day: number };
  drawMode?: "Spread" | "Legacy";
  separation?: "Hierarchy" | "None" | "Club" | "Region" | "ClubAndRegion" | "Department" | "District" | "Coach";
  ageRule?: "ByYear" | "FullYearsOnDate" | "ItfMinusOne";
  tiedThird?: "ShareTwoBronzes" | "Reround";
  pairQuota?: "one" | "two" | "russiancup";
  categoryRules?: string;
  legacySchemeId?: number;
  discipline?: "sparring" | "tul" | "both" | "scored";
  matByDivision?: Record<string, number>;
  extraMats?: number[];
  tournamentBanner?: string;
  categoryCodes?: Record<string, string>;
  orderByDivision?: Record<string, number>;
  reportingByDivision?: Record<string, boolean>;
  dayPlan?: SecretaryDayPlan;
  signupRows?: SecretarySignupRow[];
  lateSignupRows?: SecretarySignupRow[];
  ldjFiles?: Extract<SecretaryWorkbook, { kind: "ldj" }>["data"][];
  teams?: SecretaryTeam[];
  worldCupTeams?: boolean;
  regionalTeamQuota?: boolean;
  correctionLog?: SecretaryCorrection[];
  entryOverrides?: Record<string, unknown>;
  mandateByAthlete?: Record<string, unknown>;
}

export interface SecretaryCorrection {
  fields?: string[];
  athleteId: number; name: string; at: number; source: string; paid: boolean; before: string[]; after: string[]; checkCategory: boolean;
}

export interface SecretaryTeam {
  name: string;
  memberIds: number[];
  discipline: "sparring" | "tul" | "traditional";
}

export interface SecretarySignupRow {
  sourceFile?: string;
  weightCategory?: string;
  federation?: string;
  programmesSpecified?: boolean;
  legacyTeamFlags?: string[];
  tulQual?: string;
  rowNo: number;
  fullName: string;
  birthDate: string;
  sex: string;
  sportQual: string;
  techQual: string;
  weight: string;
  disciplines: string;
  city: string;
  region: string;
  district: string;
  department: string;
  club: string;
  coach: string;
  medical: string;
}

export type SecretaryLdjDiscipline = { Sparring: "Standard" | "FullLight" | "LightLow" } | "Tul" | "Traditional" | "Breaking" | "PowerMeter" | "ChildPower" | "SpecialTechnique";

export interface SecretaryLdjRow {
  row_no: number;
  document: string;
  full_name: string;
  sex: string;
  birth_date: string;
  sport_qual: string;
  tech_qual: string;
  weight: string;
  disciplines: [SecretaryLdjDiscipline, boolean][];
  department: string;
  club: string;
  coach: string;
}

export type SecretaryWorkbook =
  | { kind: "signup"; data: SecretarySignupRow[] }
  | { kind: "ldj"; data: { id: number; source_name: string; region: string; rows: SecretaryLdjRow[] } }
  | { kind: "mandate"; data: SecretaryAthlete[] };

export type SecretaryWorkbookImport = Exclude<SecretaryWorkbook, { kind: "mandate" }>;

export interface SecretaryEntryCorrection {
  entryId: number; row: SecretarySignupRow; document: string; source: "mandate" | "email"; paid: boolean;
}

export function correctSecretaryEntry(payload: SecretaryEntryCorrection): Promise<SecretaryWorkspace> {
  return invoke<SecretaryWorkspace>("secretary_correct_entry", { payload });
}

export function registeredSecretaryWorkbooks(kind: SecretaryWorkbookImport["kind"]): Promise<SecretaryWorkbookImport[]> {
  return invoke<SecretaryWorkbookImport[]>("secretary_registered_workbooks", { kind });
}

export function importSecretaryWorkbook(kind: SecretaryWorkbookImport["kind"]): Promise<SecretaryWorkbookImport | null> {
  return invoke<SecretaryWorkbookImport | null>("secretary_import_xlsx", { kind });
}

export function exportSecretaryWorkbook(workbook: SecretaryWorkbook, confirmed = false): Promise<boolean> {
  return invoke<boolean>("secretary_export_xlsx", { workbook, confirmed });
}

export type SecretaryProtestDecision = "rejected" | "repeatBout" | "awardWinToLoser";

export interface SecretaryProtestImpact {
  affectedBouts: number[];
  winner: Side | null;
}

export interface SecretaryProtestCandidate {
  divisionId: number;
  bout: BoutKey;
  number: number;
  category: string;
  red: string;
  blue: string;
}

export interface SecretaryProtest {
  id: number;
  divisionId: number;
  bout: BoutKey | null;
  category: string;
  boutNumber: number | null;
  coach: string;
  club: string;
  content: string;
  athletes: string[];
  filedAt: number;
  canChangeResult: boolean;
  ruling: {
    decision: SecretaryProtestDecision | "other";
    decidedBy: string;
    decidedAt: number;
    reason: string;
    reverted: number;
  } | null;
}

export interface SecretaryProtestsView {
  workspace: string;
  tournament: string;
  candidates: SecretaryProtestCandidate[];
  protests: SecretaryProtest[];
}

export function loadSecretaryProtests(): Promise<SecretaryProtestsView> {
  return invoke<SecretaryProtestsView>("secretary_protests");
}

export function fileSecretaryProtest(input: {
  workspace: string; divisionId: number; bout: BoutKey; coach: string; club: string; content: string;
}): Promise<SecretaryProtestsView> {
  return invoke<SecretaryProtestsView>("secretary_file_protest", { input });
}

export function decideSecretaryProtest(input: {
  workspace: string; id: number; decision: SecretaryProtestDecision; decidedBy: string; reason: string; confirmed: boolean;
  expectedImpact?: SecretaryProtestImpact;
}): Promise<SecretaryProtestsView> {
  return invoke<SecretaryProtestsView>("secretary_decide_protest", { input });
}

export function previewSecretaryProtest(input: {
  workspace: string; id: number; decision: Exclude<SecretaryProtestDecision, "rejected">;
}): Promise<SecretaryProtestImpact> {
  return invoke("secretary_preview_protest", { input });
}

export function exportSecretaryProtests(workspace: string): Promise<boolean> {
  return invoke("secretary_export_protests", { workspace });
}

export interface SecretaryJournalReport {
  imported: number;
  alreadyPresent: number;
  missing: number;
  conflicts: number;
  invalid: number;
  issues: { division: number; file: string; kind: "conflict" | "invalid" }[];
}

export function importSecretaryJournals(): Promise<SecretaryJournalReport | null> {
  return invoke<SecretaryJournalReport | null>("secretary_import_journals");
}

export interface SecretaryBackupReport {
  missingJournals: number;
}

export function exportSecretaryTournament(confirmed: boolean): Promise<SecretaryBackupReport | null> {
  return invoke<SecretaryBackupReport | null>("secretary_export_tournament", { confirmed });
}

export function exportSecretaryBracketPng(): Promise<number | null> {
  return invoke<number | null>("secretary_export_bracket_png");
}

export function exportSecretaryResultBrackets(division?: string): Promise<number | null> {
  return invoke("secretary_export_result_brackets", { division });
}

export function saveSecretaryReportOfficials(officials: ReportOfficials): Promise<ReportOfficials> {
  return invoke("secretary_save_report_officials", { officials });
}

export function getMatReportOfficials(): Promise<ReportOfficials> {
  return invoke("mat_report_officials");
}

export interface SecretaryPrintBracket {
  id: string;
  title: string;
  bracket: BracketView;
  officials?: ReportOfficials;
}

export function loadSecretaryPrintBrackets(divisionIds: string[]): Promise<SecretaryPrintBracket[]> {
  return invoke("secretary_print_brackets", { divisionIds });
}

export function exportSecretaryProtocol(finalResults: boolean, confirmed: boolean): Promise<boolean> {
  return invoke<boolean>("secretary_export_protocol", { finalResults, confirmed });
}

export function exportSecretaryVkCoach(): Promise<string | null> {
  return invoke<string | null>("secretary_export_vk_coach");
}

export function pushSecretaryEtaWebhook(url: string, payload: string): Promise<void> {
  return invoke<void>("secretary_push_eta_webhook", { url, payload });
}

export interface SecretaryDayPlan {
  start: string;
  end: string;
  breakMinutes: number;
  breakStart?: string;
  adjustPace?: boolean;
  minutesPerBout: number;
  minutesPerTul: number;
  tulOverheadSeconds?: number;
  openingMinutes: number;
}

export interface SecretarySummary {
  pairedMats?: boolean;
  weightWarnings?: { fullName: string; declaredCategory: string; measuredKg: number }[];
  autoPlaced?: { participant: SecretaryParticipant; name: string; chosen: string; candidates: { id: string; name: string }[] }[];
  groupingWarnings?: { kind: "singleEntrant" | "possibleDuplicate"; names: string[]; category: string | null }[];
  pairWarnings?: { region: string; category: string; count: number; limit: number }[];
  unassigned?: { participant: SecretaryParticipant; name: string; reason: string; eligibleGroupIds?: string[] }[];
  teamWarnings?: { region: string; discipline: string; count: number }[];
  athleteCount: number;
  clubCount: number;
  divisionCount: number;
  boutCount: number;
  athletes?: SecretaryAthlete[];
  divisions: SecretaryDivision[];
}

export interface SecretaryMatch {
  number: number;
  round: number;
  red: string | null;
  blue: string | null;
  winner?: string | null;
  redId?: number | null;
  blueId?: number | null;
  canSwap?: boolean;
}

export type BoutStage = { from: "lastRounds" | "afterRounds"; count: number };
type SparringTiming = { rounds: number; roundSeconds: number };
type Later<T> = (BoutStage & T) | (BoutStage & T)[];
export type SecretaryBoutFormat =
  | { kind: "powerMeter"; strikes: number }
  | { kind: "tul"; tuls: 1 | 2; later?: Later<{ tuls: 1 | 2 }> }
  | ({ kind: "sparring"; fixedRounds?: boolean; later?: Later<SparringTiming> } & SparringTiming);

export function saveSecretaryBoutFormats(formats: Record<string, SecretaryBoutFormat>): Promise<SecretaryWorkspace> {
  return invoke<SecretaryWorkspace>("secretary_save_plan", { plan: { boutFormats: formats } });
}

export interface SecretaryDivision {
  /** Scheduled order. Null is pending, zero is a known result without a usable timestamp. */
  liveTiming?: { completedAt: (number | null)[]; onBoard: boolean };
  boutFormat?: SecretaryBoutFormat;
  formatLock?: "started" | "shared";
  sparringSeconds?: number[];
  tulTiming?: { meetings: { tuls: 1 | 2; programs: string[][] }[] };
  hasBracket?: boolean;
  compatibleGroupIds?: string[];
  code?: string | null;
  entrants?: { id: number; participant: SecretaryParticipant; name: string }[];
  canRegister?: boolean;
  thirdPlaceMatch?: boolean;
  lateEntries?: { id: number; participant: SecretaryParticipant; name: string }[];
  id: string;
  name: string;
  athleteCount: number;
  boutCount: number;
  mat: number;
  discipline?: "sparring" | "tul" | "scored";
  performanceCount?: number;
  scoredPlayed?: number;
  scoredClosed?: boolean;
  order?: number;
  reporting?: boolean;
  blackBelt?: boolean;
  matches?: SecretaryMatch[];
  lastSwap?: { revision: number; canUndo: boolean; kind: "athletes" | "pairs" | "colors"; athletes?: string[]; bouts?: number[] };
}

export interface SecretaryAthlete {
  id: number;
  age?: number | null;
  name: string;
  club: string;
  region?: string;
  coach?: string;
  applicant?: string;
  weightGrams: number | null;
  admitted: boolean;
  qualification?: string;
  documentNote?: string;
}

export interface SecretaryWorkspace {
  input: SecretaryInput;
  preview: SecretarySummary;
}

export interface SecretaryWorkbookPreview {
  sourceName: string;
  sheets: { name: string; rows: Record<string, Record<string, string>> }[];
}

export function previewSecretaryWorkbook(): Promise<SecretaryWorkbookPreview | null> {
  return invoke("preview_secretary_workbook");
}

export function importMappedSecretaryWorkbook(preview: SecretaryWorkbookPreview, sheet: number, headerRow: number,
  mapping: Record<string, number>, region: string, kind: "signup" | "ldj"): Promise<SecretaryWorkbookImport> {
  return invoke("import_mapped_secretary_workbook", { preview, sheet, headerRow, mapping, region, kind });
}

export function loadSecretaryTournament(): Promise<SecretaryWorkspace | null> {
  return invoke<SecretaryWorkspace | null>("secretary_load");
}

export interface SecretaryDraftFile { draftPayload: string; draftPath: string }

export function saveSecretaryDraftFile(payload: string): Promise<string | null> {
  return invoke<string | null>("save_secretary_draft_file", { payload });
}

export function openSecretaryTournament(): Promise<SecretaryWorkspace | SecretaryDraftFile | null> {
  return invoke<SecretaryWorkspace | SecretaryDraftFile | null>("secretary_open_tournament");
}

export function saveSecretaryPlan(input: SecretaryInput): Promise<SecretaryWorkspace> {
  const { dayPlan, matByDivision, extraMats, orderByDivision, reportingByDivision, categoryCodes } = input;
  return invoke<SecretaryWorkspace>("secretary_save_plan", { plan: { dayPlan, matByDivision, extraMats, orderByDivision, reportingByDivision, categoryCodes } });
}

export function applySecretaryMandate(rows: string): Promise<SecretaryWorkspace> {
  return invoke<SecretaryWorkspace>("secretary_mandate", { rows });
}

export function previewSecretaryTournament(input: SecretaryInput): Promise<SecretarySummary> {
  return invoke<SecretarySummary>("secretary_preview", { input });
}

export function prepareSecretaryTournament(input: SecretaryInput): Promise<SecretarySummary> {
  return invoke<SecretarySummary>("secretary_prepare", { input });
}

export function openSecretaryMat(mat?: number, practice = true): Promise<void> {
  return invoke<void>("secretary_open_mat", { mat, practice });
}

export type TournamentBanner = { revision: string; dataUrl: string | null; date: string | null };

export function getTournamentBanner(secretary: boolean, revision: string | null) {
  return invoke<TournamentBanner | null>("get_tournament_banner", { secretary, revision });
}

export function setTournamentBanner(dataUrl: string | null, date: string) {
  return invoke<void>("set_tournament_banner", { dataUrl, date });
}

export interface LanHost {
  address: string;
  code: string;
}

export function startLanHost(): Promise<LanHost> {
  return invoke("start_lan_host");
}

export function joinLanMat(address: string, code: string, mat: number): Promise<void> {
  return invoke("join_lan_mat", { address, code, mat });
}


export function getSecretaryCallSheet(mat: number, limit: number | null): Promise<CallSheetView> {
  return invoke<CallSheetView>("secretary_call_sheet", { mat, limit });
}

export function hasPreparedSecretaryTournament(): Promise<boolean> {
  return invoke<boolean>("secretary_has_prepared");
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

export interface SecretaryLiveMatContext {
  tournamentName: string;
  sameWorkspace: boolean | null;
}

export function getSecretaryLiveMatContext(): Promise<SecretaryLiveMatContext | null> {
  return invoke<SecretaryLiveMatContext | null>("secretary_live_mat_context");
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

export function lanRebindAvailable(): Promise<boolean> {
  return invoke<boolean>("lan_rebind_available");
}

export function rebindLanMat(address: string): Promise<void> {
  return invoke<void>("rebind_lan_mat", { address });
}

export function syncLanResults(): Promise<number> {
  return invoke<number>("sync_lan_results");
}

export type LanBracketNotice = "lan.bracketConflict" | "lan.bracketWaiting" | "lan.syncRetrying" | "lan.backupRecoveryConflict" | "lan.pairingExpired";

export function onLanBracketSync(handler: (notice: LanBracketNotice | null) => void): Promise<() => void> {
  return listen<LanBracketNotice | null>("lan-bracket-sync", (event) => handler(event.payload));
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

export function checkHandsets(action: HandsetAction, expected: JudgeId | null): Promise<void> {
  return invoke("check_handsets", { action, expected });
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

export type SecretaryParticipant = { Athlete: number } | { Team: number };
export type SecretaryGroupEdit =
  | { kind: "merge"; source: string; target: string; override?: boolean }
  | { kind: "split"; source: string; entrants: number[] }
  | { kind: "move"; source: string; target: string; entrant: number; override?: boolean }
  | { kind: "place"; participant: SecretaryParticipant; target: string }
  | { kind: "rename"; source: string; name: string }
  | { kind: "swapBetween"; source: string; target: string; sourceEntrant: number; targetEntrant: number; override?: boolean };
export type SecretaryBracketEdit =
  | { kind: "thirdPlace"; group: string; enabled: boolean }
  | { kind: "swap"; group: string; first: number; second: number }
  | { kind: "swapPairs"; group: string; first: number; second: number }
  | { kind: "swapColors"; group: string; number: number }
  | { kind: "undoSwap"; group: string; revision: number }
  | { kind: "remove"; group: string; entrant: number }
  | { kind: "add"; group: string; participant: SecretaryParticipant };
export function editSecretaryBracket(edit: SecretaryBracketEdit, confirmed: boolean): Promise<SecretaryWorkspace> {
  return invoke<SecretaryWorkspace>("secretary_edit_bracket", { edit, confirmed });
}

export function editSecretaryGroup(edit: SecretaryGroupEdit): Promise<SecretaryWorkspace> {
  return invoke<SecretaryWorkspace>("secretary_edit_group", { edit });
}

export function updateSecretaryRoster(signupRows: SecretarySignupRow[], ldjFiles: NonNullable<SecretaryInput["ldjFiles"]>): Promise<SecretaryWorkspace> {
  return invoke<SecretaryWorkspace>("secretary_update_roster", { signupRows, ldjFiles });
}

export function loadMatBracketEditor(division: number): Promise<SecretaryDivision> {
  return invoke<SecretaryDivision>("mat_bracket_editor", { division });
}

export function editMatBracket(division: number, edit: SecretaryBracketEdit): Promise<SecretaryDivision> {
  return invoke<SecretaryDivision>("mat_edit_bracket", { division, edit });
}

export function registerSecretaryLateEntry(group: string, row: SecretarySignupRow, confirmed: boolean): Promise<SecretaryWorkspace> {
  return invoke<SecretaryWorkspace>("secretary_register_late_entry", { group, row, confirmed });
}

export type ResultPlace = { Exact: number } | "SharedThird" | { Range: { from: number; to: number } } | "Eliminated" | "Withdrawn";
export interface SecretaryResultRow {
  id: string;
  name: string;
  club: string;
  region: string;
  team: boolean;
  place: ResultPlace | null;
  festivalMedals: number;
}
export interface SecretaryResults {
  tournament: string;
  provisional: boolean;
  officials?: ReportOfficials;
  divisions: {
    id: string;
    label: string;
    code?: string | null;
    state: "Draft" | "Drawn" | "Running" | "Finished";
    isFestival?: boolean;
    canExportBrackets?: boolean;
    rows: SecretaryResultRow[];
  }[];
  standings: { label: string; medals: { gold: number; silver: number; bronze: number; festival: number }; points: number }[];
  standingsSettings: {
    order: "Medals" | "Points";
    level: "None" | "Club" | "Region" | "ClubAndRegion" | "Department" | "District" | "Coach";
    medalMinEntrants: number;
    countFestivalMedals: boolean;
    points: { place: number; points: number }[];
  };
}
export function getSecretaryResults(): Promise<SecretaryResults> {
  return invoke<SecretaryResults>("secretary_results");
}

export interface StatisticsRow {
  id: string;
  name: string;
  team: boolean;
  athleteIds: string[];
  club: string;
  region: string;
  federation: string;
  qualifications: number[];
  sportRanks: string[];
  medal: "Gold" | "Silver" | "Bronze" | null;
  festivalMedals: number;
}
export interface StatisticsCategory {
  id: string;
  code: string | null;
  label: string;
  state: "Draft" | "Drawn" | "Running" | "Finished";
  isFestival?: boolean;
  mat: number | null;
  discipline: "sparring" | "tul" | "traditional" | "breaking" | "powerMeter" | "childPower" | "specialTechnique";
  rows: StatisticsRow[];
}
export interface SecretaryStatistics { tournament: string; categories: StatisticsCategory[] }
export function getSecretaryStatistics(): Promise<SecretaryStatistics> {
  return invoke<SecretaryStatistics>("secretary_statistics");
}
