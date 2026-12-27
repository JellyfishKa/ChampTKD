import { useEffect, useEffectEvent, useMemo, useRef, useState, type ChangeEvent, type FormEvent } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  isCommandError,
  editSecretaryBracket,
  editSecretaryGroup,
  correctSecretaryEntry,
  registerSecretaryLateEntry,
  updateSecretaryRoster,
  applySecretaryMandate,
  exportSecretaryTournament,
  importSecretaryJournals,
  type SecretaryJournalReport,
  exportSecretaryBracketPng,
  exportSecretaryProtocol,
  exportSecretaryVkCoach,
  exportSecretaryWorkbook,
  getSecretaryCallSheet,
  previewSecretaryWorkbook,
  loadSecretaryTournament,
  getSecretaryLiveMatContext,
  openSecretaryMat,
  openSecretaryTournament,
  saveSecretaryDraftFile,
  prepareSecretaryTournament,
  previewSecretaryTournament,
  saveSecretaryPlan,
  saveSecretaryBoutFormats,
  startLanHost,
  type LanHost,
  type SecretaryBracketEdit,
  type SecretaryGroupEdit,
  type SecretaryInput,
  type SecretarySignupRow,
  type SecretarySummary,
  type SecretaryWorkbook,
  type SecretaryWorkbookImport,
  type SecretaryWorkbookPreview,
  type SecretaryWorkspace,
  type SecretaryLiveMatContext,
} from "../api";
import { useOperatorView } from "../lib/useView";
import { JournalBackup } from "./JournalBackup";
import ServiceSettings from "../components/ServiceSettings";
import { Dialog } from "../operator/Dialog";
import { CallSheetButton } from "../print/CallSheet";
import { DayEstimate, defaultDayPlan } from "./DayEstimate";
import { MatPlanner } from "./MatPlanner";
import { validBanner } from "../lib/tournamentBanner";
import { getTournamentBanner, setTournamentBanner } from "../api";
import { computeLiveMatSchedule, programmeBlock, tournamentDay, tulFinishAlerts } from "./liveEta";
import MatMonitor from "./MatMonitor";
import { Mandate } from "./Mandate";
import { GroupEditor } from "./GroupEditor";
import { BracketEditor } from "./BracketEditor";
import BoutFormats from "./BoutFormats";
import TransferCategory from "./TransferCategory";
import { BracketPrintDialog } from "./BracketPrintDialog";
import { SavedEntryEditor } from "./SavedEntryEditor";
import { RegisteredForms } from "./RegisteredForms";
import { ApplicantEditor } from "./ApplicantEditor";
import { AthleteModal, RosterManager } from "./RosterManager";
import rosterPresets from "./roster-presets.json";
import { Teams } from "./Teams";
import { GroupSettings } from "./GroupSettings";
import { Workbooks } from "./Workbooks";
import { WorkbookMapping } from "./WorkbookMapping";
import { changedCategorySettings, changedRoster, hasCategoryAdjustments, hasRosterAdjustments, replaceSignupFile } from "./roster";
import { Results } from "./Results";
import { Protests } from "./Protests";
import { Statistics } from "./Statistics";
import { CategoryCodes, validateCategoryCodes } from "./CategoryCodes";
import { RegulationImportDialog } from "./RegulationImportDialog";
import { decodeDraft, pendingDraft, stageDraft } from "./draftFile";
import "./secretary.css";

const errorKinds = new Set([
  "draftInvalid", "draftProtected", "soloDivision", "missingName", "tooLong", "tooManySignups", "noEntries", "notPrepared", "teamSignup", "rowColumns", "rowRequired", "rowYear", "rowSex",
  "rowWeight", "duplicateEntry", "invalidMat", "noBouts", "failed", "exists", "invalidDate", "invalidPlan",
  "alreadyStarted", "rowAthlete", "rowAdmission", "workbook", "workbookHeaders", "workbookRegion", "workbookFlag",
  "invalidLdj", "rowQual", "rowDiscipline", "duplicateAthlete", "duplicateDocument",
  "legacyFormat", "workbookExtension",
  "invalidTeam", "unassigned", "noChanges", "groupEdit", "groupEligibility", "boutOnBoard", "rowScheme",
  "activeBoutExport", "backupInsideJournals", "confirmDocuments", "conflictingAthlete",
  "reportOfficialsRequired", "reportOfficialsInvalid", "reportBracketsExist",
  "invalidCategoryCode", "duplicateCategoryCode", "sharedBracket", "sharedRoster", "undoSwapUnavailable", "invalidBoutFormat", "sharedFormat",
]);
const draftSteps = ["entries", "groups", "plan"] as const;
const workingTabs = ["groups", "plan", "monitor", "results"] as const;
const extraTabs = ["entries", "mandate", "statistics", "protests"] as const;
type Tab = typeof workingTabs[number] | typeof extraTabs[number];
const savedTabs = new Set<string>([...workingTabs, ...extraTabs]);
const SECRETARY_VIEW_KEY = "champtkd.secretaryView";
const SECRETARY_DRAFT_KEY = "champtkd.secretaryDraft";

function hasDraftContent(draft: SecretaryInput): boolean {
  return Boolean(
    draft.name.trim() ||
    draft.date ||
    draft.signups.trim() ||
    draft.signupRows?.length ||
    draft.ldjFiles?.length ||
    draft.categoryRules?.trim(),
  );
}

function readStoredSecretaryDraft(): SecretaryInput | null {
  try {
    const raw = window.localStorage.getItem(SECRETARY_DRAFT_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as SecretaryInput;
    if (!parsed || typeof parsed !== "object" || typeof parsed.name !== "string" || typeof parsed.signups !== "string") {
      return null;
    }
    return hasDraftContent(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

function saveStoredSecretaryDraft(draft: SecretaryInput): boolean {
  try {
    if (hasDraftContent(draft)) {
      const { tournamentBanner: _banner, ...withoutBanner } = draft;
      void _banner;
      window.localStorage.setItem(SECRETARY_DRAFT_KEY, JSON.stringify(withoutBanner));
    } else {
      window.localStorage.removeItem(SECRETARY_DRAFT_KEY);
    }
    return true;
  } catch {
    return false;
  }
}

function clearStoredSecretaryDraft() {
  try {
    window.localStorage.removeItem(SECRETARY_DRAFT_KEY);
  } catch {
    // Ignore restricted-mode errors.
  }
}

interface StoredSecretaryView {
  key: string;
  tab: Tab;
  mat: number;
  filterMat: string;
  filterType: string;
  showFinished: boolean;
  categorySearch: string;
  drawDivision: string;
}

function tournamentViewKey(workspace: SecretaryWorkspace): string {
  const d = workspace.input.date;
  const date = d ? `${d.year}-${d.month}-${d.day}` : "";
  const ids = workspace.preview.divisions.map((division) => division.id).sort().join(",");
  return JSON.stringify([workspace.input.name, date, ids]);
}

function readStoredSecretaryView(key: string): StoredSecretaryView | null {
  try {
    const raw = window.sessionStorage.getItem(SECRETARY_VIEW_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<StoredSecretaryView> | null;
    if (!parsed || parsed.key !== key) return null;
    if (typeof parsed.tab !== "string" || !savedTabs.has(parsed.tab)) return null;
    return {
      key,
      tab: parsed.tab as Tab,
      mat: typeof parsed.mat === "number" && Number.isInteger(parsed.mat) && parsed.mat >= 1 && parsed.mat <= 50 ? parsed.mat : 1,
      filterMat: typeof parsed.filterMat === "string" ? parsed.filterMat : "",
      filterType: typeof parsed.filterType === "string" ? parsed.filterType : "",
      showFinished: Boolean(parsed.showFinished),
      categorySearch: typeof parsed.categorySearch === "string" ? parsed.categorySearch : "",
      drawDivision: typeof parsed.drawDivision === "string" ? parsed.drawDivision : "",
    };
  } catch {
    return null;
  }
}

function clearStoredSecretaryView() {
  try {
    window.sessionStorage.removeItem(SECRETARY_VIEW_KEY);
  } catch {
    // Storage may be unavailable in restricted contexts.
  }
}

function LiveMatStatus({ saved, workspaceRevision }: { saved: boolean; workspaceRevision: number }) {
  const { t } = useTranslation();
  const { view, error } = useOperatorView();
  const bout = view?.bout;
  const onBoard = bout?.onBoard === true;
  const [liveContext, setLiveContext] = useState<{
    workspaceRevision: number;
    value: SecretaryLiveMatContext | null;
  } | null>(null);

  useEffect(() => {
    if (!onBoard) return;
    let active = true;
    void Promise.resolve(getSecretaryLiveMatContext()).then((value) => {
      if (active) setLiveContext({ workspaceRevision, value });
    }).catch(() => {});
    return () => { active = false; };
  }, [onBoard, workspaceRevision]);

  if (error) return <p className="secretary-live">{t("secretary.liveUnavailable")}</p>;
  if (!onBoard || !bout) return null;
  const board = bout.board;
  const matchesWorkspace = liveContext?.workspaceRevision === workspaceRevision ? liveContext.value?.sameWorkspace : null;
  return <aside className="secretary-live" aria-label={t("secretary.liveTitle")}>
    {liveContext?.value?.tournamentName && <strong>{t("secretary.liveTournament", { name: liveContext.value.tournamentName })}</strong>}
    <span>{t("secretary.liveBout", { number: bout.number })}</span>
    {"header" in board && <span>{board.header.category}</span>}
    {"red" in board && <span>{board.red.name} · {board.blue.name}</span>}
    {"time" in board && <time>{board.time}</time>}
    <div aria-live="polite" className="secretary-live-context">
      {saved && matchesWorkspace === false && <p>{t("secretary.liveDifferentWorkspace")}</p>}
    </div>
  </aside>;
}

export default function SecretaryScreen({ onOpened, matOpen = false }: { onOpened: () => void; matOpen?: boolean }) {
  const { t } = useTranslation();
  const [incoming] = useState(pendingDraft);
  const [initialDraft] = useState<SecretaryInput | null>(() => incoming?.input ?? readStoredSecretaryDraft());
  const [input, setInput] = useState<SecretaryInput>(() => initialDraft ?? { name: "", signups: "" });
  const [summary, setSummary] = useState<SecretarySummary | null>(null);
  const [saved, setSaved] = useState(false);
  const [workspaceRevision, setWorkspaceRevision] = useState(0);
  const [tab, setTab] = useState<Tab>("entries");
  const [hasWorkspace, setHasWorkspace] = useState(false);
  const [lanHost, setLanHost] = useState<LanHost | null>(null);
  const assignedMats = [...new Set(summary?.divisions.map((division) => division.mat))]
    .filter((number) => number >= 1 && number <= 50)
    .sort((a, b) => a - b);
  const [planDirty, setPlanDirty] = useState(false);
  const [savedDraftSnapshot, setSavedDraftSnapshot] = useState<string | null>(() =>
    initialDraft ? JSON.stringify(initialDraft) : null,
  );
  const [draftDirty, setDraftDirty] = useState(false);
  const [draftSaveError, setDraftSaveError] = useState(false);
  const [editorDirty, setEditorDirty] = useState(false);
  const [weightDirty, setWeightDirty] = useState(false);
  const [formatsDirty, setFormatsDirty] = useState(false);
  const [draftRevision, setDraftRevision] = useState(0);
  const unsaved = draftDirty || planDirty || editorDirty || weightDirty || formatsDirty;
  useEffect(() => {
    if (typeof isTauri !== "function" || !isTauri()) return;
    void invoke("set_secretary_unsaved", { dirty: unsaved }).catch(console.error);
  }, [unsaved]);
  useEffect(() => () => {
    if (typeof isTauri !== "function" || !isTauri()) return;
    void invoke("set_secretary_unsaved", { dirty: false }).catch(console.error);
  }, []);
  const [matDrafts, setMatDrafts] = useState<Record<string, string>>({});
  const [pendingTransition, setPendingTransition] = useState<{ action: () => void; leaveDestination?: string } | null>(null);
  const [confirmGroupOverride, setConfirmGroupOverride] = useState<{
    edit: Extract<SecretaryGroupEdit, { kind: "move" | "merge" | "swapBetween" }>;
    sourceName: string;
    targetName: string;
  } | null>(null);
  const [inspectedRowIndex, setInspectedRowIndex] = useState<number | null>(null);
  const [mat, setMat] = useState(1);
  const [practice, setPractice] = useState(false);
  const [sortBy, setSortBy] = useState<"blackBelt" | "reporting">("blackBelt");
  const [filterMat, setFilterMat] = useState("");
  const [editingMat, setEditingMat] = useState<string | null>(null);
  const [transferId, setTransferId] = useState<string | null>(null);
  const [filterType, setFilterType] = useState("");
  const [showFinished, setShowFinished] = useState(false);
  const [allowAlternating, setAllowAlternating] = useState(false);
  const [selectedOrderId, setSelectedOrderId] = useState<string | null>(null);
  const [draggedDivisionId, setDraggedDivisionId] = useState<string | null>(null);
  const [dropTargetId, setDropTargetId] = useState<string | null>(null);
  const [formatCategory, setFormatCategory] = useState<string>();
  const [moveStatus, setMoveStatus] = useState("");
  const [livePlan, setLivePlan] = useState<SecretaryWorkspace | null>(null);
  const [privateExport, setPrivateExport] = useState<"tournament" | "generalProtocol" | "finalProtocol" | SecretaryWorkbook | null>(null);
  const [workbookMapping, setWorkbookMapping] = useState<{ workbook: SecretaryWorkbookPreview; kind: "signup" | "ldj"; replaceSource?: string; revision: number } | null>(null);
  const [confirmRosterImport, setConfirmRosterImport] = useState<SecretaryInput | null>(null);
  const [confirmCategoryChange, setConfirmCategoryChange] = useState<SecretaryInput | null>(null);
  const [categorySearch, setCategorySearch] = useState("");
  const [drawDivision, setDrawDivision] = useState("");
  const [editDrawId, setEditDrawId] = useState<string | null>(null);
  const [backupMissing, setBackupMissing] = useState<number | null>(null);
  const [journalReport, setJournalReport] = useState<SecretaryJournalReport | null>(null);
  const [notice, setNotice] = useState("");
  const [savedBanner, setSavedBanner] = useState(false);
  const hasBanner = saved ? savedBanner : Boolean(input.tournamentBanner);
  const bannerRevision = useRef(0);
  const [bannerStatus, setBannerStatus] = useState("");
  const [showBoutFormats, setShowBoutFormats] = useState(false);
  const [showBracketPrint, setShowBracketPrint] = useState(false);
  const [showRegulationImport, setShowRegulationImport] = useState(false);
  const [savedEntryTarget, setSavedEntryTarget] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [initialLoading, setInitialLoading] = useState(() => !initialDraft);
  const [initialLoadFailed, setInitialLoadFailed] = useState(false);
  const [confirmNew, setConfirmNew] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);
  const edited = useRef(false);
  const summaryHeading = useRef<HTMLHeadingElement>(null);
  const tournamentName = useRef<HTMLInputElement>(null);
  const extraNav = useRef<HTMLDetailsElement>(null);
  const manualRoster = useRef<HTMLDetailsElement>(null);
  const rosterField = useRef<HTMLTextAreaElement>(null);

  const [paceStale, setPaceStale] = useState(false);
  useEffect(() => {
    if (!saved || busy) return;
    const updateWorkspace = !transferId && (tab === "plan" || tab === "groups") &&
      !draftDirty && !editorDirty && !weightDirty && !formatsDirty;
    const interval = tab === "plan" ? 10_000 : lanHost && tab === "groups" && !unsaved ? 2_000 : 25_000;
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    async function refresh() {
      try {
        const workspace = await loadSecretaryTournament();
        if (active && workspace) {
          clearStoredSecretaryDraft();
    setSavedDraftSnapshot(null);
    setDraftSaveError(false);
    setLivePlan(workspace);
          if (updateWorkspace) {
            setSummary(workspace.preview);
            if (!planDirty) setInput(workspace.input);
          }
          setPaceStale(false);
        } else if (active) {
          setPaceStale(true);
        }
      } catch {
        if (active) setPaceStale(true);
      } finally {
        if (active) timer = setTimeout(() => void refresh(), interval);
      }
    }
    if (tab === "plan") void refresh();
    else timer = setTimeout(() => void refresh(), interval);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [lanHost, saved, unsaved, busy, tab, planDirty, draftDirty, editorDirty, weightDirty, formatsDirty, workspaceRevision, transferId]);
  const liveSchedule = useMemo(() => {
    if (!saved || !livePlan || paceStale) return [];
    const { input: persisted, preview } = livePlan;
    const day = tournamentDay(persisted.date);
    return computeLiveMatSchedule(preview.divisions, persisted.matByDivision,
      persisted.categoryCodes, persisted.dayPlan ?? defaultDayPlan, undefined, day,
      Boolean(Object.keys(persisted.orderByDivision ?? {}).length));
  }, [livePlan, saved, paceStale]);
  const alerts = useMemo(() => {
    if (!saved || !livePlan || paceStale) return [];
    const day = tournamentDay(livePlan.input.date);
    return tulFinishAlerts(liveSchedule, day);
  }, [livePlan, liveSchedule, saved, paceStale]);
  const matTransferHints = useMemo(() => {
    const hints: Record<number, string> = {};
    for (const row of liveSchedule) {
      if (row.finished) continue;
      hints[row.mat] = t("secretary.queue.matEtaHint", { finish: row.etaFinish, minutes: row.remainingMinutes });
    }
    return hints;
  }, [liveSchedule, t]);

  useEffect(() => {
    if (extraNav.current?.open) {
      extraNav.current.open = false;
      extraNav.current.querySelector("summary")?.focus();
    }
    document.documentElement.scrollTop = 0;
    document.body.scrollTop = 0;
  }, [tab]);

  useEffect(() => {
    let active = true;
    if (initialDraft) {
      void loadSecretaryTournament().then((workspace) => {
        if (active && workspace) setHasWorkspace(true);
      }, () => {});
      return () => { active = false; };
    }
    void loadSecretaryTournament().then((workspace) => {
      if (active && workspace && !edited.current && !inFlight.current) {
        const stored = readStoredSecretaryView(tournamentViewKey(workspace));
        const divisionMats = workspace.preview.divisions.map((division) => division.mat);
        clearStoredSecretaryDraft();
        setLivePlan(workspace);
        setInput(workspace.input);
        setAllowAlternating(Boolean(Object.keys(workspace.input.orderByDivision ?? {}).length));
        setSummary(workspace.preview);
        setSaved(true);
        setHasWorkspace(true);
        if (stored) {
          setTab(stored.tab);
          setMat(divisionMats.includes(stored.mat) ? stored.mat : (divisionMats[0] ?? 1));
          setFilterMat(stored.filterMat);
          setFilterType(stored.filterType);
          setShowFinished(stored.showFinished);
          setCategorySearch(stored.categorySearch);
          setDrawDivision(stored.drawDivision);
        } else {
          setTab("groups");
          setMat(divisionMats[0] ?? 1);
        }
      }
    }, () => { if (active) setInitialLoadFailed(true); })
      .finally(() => { if (active) setInitialLoading(false); });
    return () => { active = false; };
  }, [initialDraft]);

  useEffect(() => {
    if (saved) return;
    saveStoredSecretaryDraft(input);
  }, [saved, input]);

  useEffect(() => {
    if (!saved || unsaved || !livePlan) return;
    try {
      const value: StoredSecretaryView = {
        key: tournamentViewKey(livePlan),
        tab,
        mat,
        filterMat,
        filterType,
        showFinished,
        categorySearch,
        drawDivision,
      };
      window.sessionStorage.setItem(SECRETARY_VIEW_KEY, JSON.stringify(value));
    } catch {
      // Storage may be unavailable in restricted contexts.
    }
  }, [saved, unsaved, livePlan, tab, mat, filterMat, filterType, showFinished, categorySearch, drawDivision]);

  function startWorkspace(
    workspace: SecretaryWorkspace,
    options: { preservePlan?: boolean; sameTournament?: boolean } = {},
  ) {
    const { preservePlan = false, sameTournament = false } = options;
    clearStoredSecretaryDraft();
    setSavedDraftSnapshot(null);
    setDraftSaveError(false);
    setLivePlan(workspace);
    setWorkspaceRevision((revision) => revision + 1);
    if (!sameTournament) {
      setAllowAlternating(Boolean(Object.keys(workspace.input.orderByDivision ?? {}).length));
      clearStoredSecretaryView();
      setCategorySearch("");
      setEditingMat(null);
      setTransferId(null);
      setFilterMat("");
      setFilterType("");
      setShowFinished(false);
      setMoveStatus("");
      setPractice(false);
      setLanHost(null);
      setJournalReport(null);
      setBackupMissing(null);
    }
    const keepPlan = preservePlan && planDirty;
    const validDivIds = new Set(workspace.preview.divisions.map((d) => d.id));
    const prunedCodes = Object.fromEntries(
      Object.entries(input.categoryCodes ?? {}).filter(
        ([id]) => validDivIds.has(id) && id in (workspace.input.categoryCodes ?? {}),
      ),
    );
    setInput(keepPlan ? { ...workspace.input, matByDivision: input.matByDivision,
      extraMats: input.extraMats,
      orderByDivision: input.orderByDivision, reportingByDivision: input.reportingByDivision,
      dayPlan: input.dayPlan, categoryCodes: prunedCodes } : workspace.input);
    setSummary(workspace.preview);
    setSaved(true);
    setHasWorkspace(true);
    setPlanDirty(keepPlan);
    setDraftDirty(false);
    setEditorDirty(false);
    setWeightDirty(false);
    if (!keepPlan) setMatDrafts({});
    if (!sameTournament) {
      setTab("groups");
      setMat(workspace.preview.divisions[0]?.mat ?? 1);
    }
  }

  function persistDraft(next: SecretaryInput): boolean {
    const ok = saveStoredSecretaryDraft(next);
    setDraftSaveError(!ok);
    return ok;
  }

  function editDraft(next: SecretaryInput) {
    edited.current = true;
    setInput(next);
    persistDraft(next);
    setSummary(null);
    setSaved(false);
    setDraftDirty(true);
    setPlanDirty(false);
    setMatDrafts({});
    setError(null);
    setInitialLoadFailed(false);
  }

  function editRoster(next: Partial<SecretaryInput>) {
    editDraft(changedRoster(input, next));
  }

  function reviewRosterEdit(patch: Partial<SecretaryInput>) {
    const next = changedRoster(input, patch);
    if (next.teams !== input.teams && hasRosterAdjustments(input)) setConfirmRosterImport(next);
    else editDraft(next);
  }

  function reviewCategoryChange(patch: Pick<SecretaryInput, "date" | "discipline">) {
    const next = changedCategorySettings(input, patch);
    if (hasCategoryAdjustments(input)) setConfirmCategoryChange(next);
    else editDraft(next);
  }

  function transition(action: () => void, dirty = unsaved) {
    if (inFlight.current) return;
    if (dirty) setPendingTransition({ action });
    else action();
  }

  function closeBoutFormats() {
    setFormatCategory(undefined);
    setFormatsDirty(false);
    setShowBoutFormats(false);
  }

  function requestCloseBoutFormats() {
    transition(closeBoutFormats, formatsDirty);
  }

  function changeTab(next: Tab) {
    if (next === tab) return;
    transition(() => {
      setEditorDirty(false);
      setWeightDirty(false);
      if (next === "plan") setPaceStale(saved);
      setTab(next);
    }, editorDirty || weightDirty);
  }

  function back(destination = "#/") {
    if (inFlight.current) return;
    const isExplicitlySaved = !saved && savedDraftSnapshot === JSON.stringify(input) && hasDraftContent(input);
    if (unsaved && !isExplicitlySaved) {
      setPendingTransition({
        action: () => {
          clearStoredSecretaryDraft();
          setSavedDraftSnapshot(null);
          window.location.hash = destination;
        },
        leaveDestination: destination,
      });
    } else {
      window.location.hash = destination;
    }
  }

  async function restoreDraft(file: ReturnType<typeof decodeDraft>) {
    clearDraft();
    editDraft(file.input);
    setSavedDraftSnapshot(JSON.stringify(file.input));
    setDraftDirty(false);
    setNotice(t("secretary.champOpened", { path: file.path }));
    if (file.preview) {
      setSummary(await previewSecretaryTournament(file.input));
      setTab(file.tab === "plan" || file.tab === "entries" || file.tab === "mandate" ? file.tab : "groups");
    }
  }

  const openIncoming = useEffectEvent((file: ReturnType<typeof decodeDraft>) => run(() => restoreDraft(file)));
  useEffect(() => {
    if (incoming && pendingDraft() === incoming) {
      stageDraft(null);
      void openIncoming(incoming);
    }
  }, [incoming]);

  function clearDraft() {
    clearStoredSecretaryView();
    clearStoredSecretaryDraft();
    setSavedDraftSnapshot(null);
    setDraftSaveError(false);
    setLivePlan(null);
    setTransferId(null);
    setEditingMat(null);
    setFilterMat("");
    setFilterType("");
    setShowFinished(false);
    setMoveStatus("");
    setJournalReport(null);
    setBackupMissing(null);
    setDraftRevision((revision) => revision + 1);
    editDraft({ name: "", signups: "" });
    setDraftDirty(false);
    setEditorDirty(false);
    setWeightDirty(false);
    setLanHost(null);
    setCategorySearch("");
    setDrawDivision("");
    setMat(1);
    setPractice(false);
    setTab("entries");
    setNotice(t("secretary.newDraftReady"));
    requestAnimationFrame(() => tournamentName.current?.focus());
  }

  async function run(action: () => Promise<void>): Promise<boolean> {
    if (inFlight.current) return false;
    inFlight.current = true;
    setBusy(true);
    setError(null);
    setInitialLoadFailed(false);
    setNotice("");
    try {
      await action();
      return true;
    } catch (error) {
      const message = isCommandError(error) ? error.message : typeof error === "string" ? error : "";
      const match = /^secretary\.errors\.(\w+)(?::([\s\S]+))?$/.exec(message);
      if (isCommandError(error) && (error.kind === "SecretaryBoutOnBoard" || error.kind === "SecretaryEmptyMat")) {
        setError(t(error.kind === "SecretaryEmptyMat" ? "secretary.errors.emptyMat" : "secretary.errors.boutOnBoard"));
      } else {
        const key = match?.[1];
        const rest = match?.[2] ?? "";
        const nums = /^(\d+)(?::(\d+))?$/.exec(rest);
        setError(
          key && errorKinds.has(key)
            ? t(`secretary.errors.${key}`, {
              line: nums?.[1] ?? "—",
              count: nums?.[1] ?? "—",
              max: nums?.[2] ?? "—",
              details: rest,
            })
            : message,
        );
      }
      return false;
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  }

  function preview(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!input.signups.trim() && !input.signupRows?.length && !input.ldjFiles?.length) {
      setError(t("secretaryFlow.missingRoster"));
      if (manualRoster.current) manualRoster.current.open = true;
      rosterField.current?.focus();
      return;
    }
    transition(() => void run(async () => {
      const next = { ...input, date: currentDate };
      setSummary(await previewSecretaryTournament(next));
      setInput(next);
      setSaved(false);
      setWeightDirty(false);
      setTab("groups");
      requestAnimationFrame(() => summaryHeading.current?.focus());
    }), weightDirty);
  }

  function assignMat(id: string, value: string) {
    setMatDrafts((draft) => ({ ...draft, [id]: value }));
    setInput((draft) => {
      const matByDivision = { ...draft.matByDivision };
      if (/^\d+$/.test(value) && Number(value) >= 0 && Number(value) <= 50) matByDivision[id] = Number(value);
      return { ...draft, matByDivision };
    });
    setPlanDirty(true);
    setError(null);
  }

  function importSignups(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    void run(async () => {
      if (file.size > 1024 * 1024) throw t("secretary.errors.tooLong");
      const signups = (await file.text()).replace(/^\uFEFF/, "");
      const replace = () => { setDraftRevision((revision) => revision + 1); setEditorDirty(false); editRoster({ signups }); };
      if (input.signups || draftDirty || planDirty || editorDirty) setPendingTransition({ action: replace });
      else replace();
    });
  }

  function openMat() {
    return run(async () => {
      await openSecretaryMat(selectedMat, practice);
      onOpened();
    });
  }

  function moveDivision(id: string, neighbor: string) {
    const ids = sortedDivisions.map((division) => division.id);
    const index = ids.indexOf(id);
    const next = ids.indexOf(neighbor);
    if (index < 0 || next < 0) return;
    [ids[index], ids[next]] = [ids[next], ids[index]];
    setDivisionOrder(ids);
    setMoveStatus(t("secretary.queue.moved", {
      name: sortedDivisions[index].name, other: sortedDivisions[next].name,
      direction: t(index > next ? "secretary.queue.before" : "secretary.queue.after"),
    }));
  }

  function setDivisionOrder(ids: string[]) {
    setInput({ ...input, orderByDivision: Object.fromEntries(ids.map((division, order) => [division, order + 1])) });
    setPlanDirty(true);
  }

  function reorderDivisionTo(sourceId: string, targetId: string) {
    if (sourceId === targetId) return;
    const sourceDiv = sortedDivisions.find((d) => d.id === sourceId);
    const targetDiv = sortedDivisions.find((d) => d.id === targetId);
    if (!sourceDiv || !targetDiv || isDivisionFinished(sourceDiv) || sourceDiv.formatLock) return;
    const ids = sortedDivisions.map((d) => d.id).filter((id) => id !== sourceId);
    const targetIndex = ids.indexOf(targetId);
    if (targetIndex < 0) return;
    ids.splice(targetIndex, 0, sourceId);
    const orderByDivision = Object.fromEntries(ids.map((division, order) => [division, order + 1]));
    const sourceMat = matOf(sourceDiv);
    const targetMat = matOf(targetDiv);
    if (sourceMat !== targetMat && !networked && targetMat > 0) {
      setMatDrafts((prev) => ({ ...prev, [sourceId]: String(targetMat) }));
      setInput((prev) => ({
        ...prev,
        matByDivision: { ...prev.matByDivision, [sourceId]: targetMat },
        orderByDivision,
      }));
      setPlanDirty(true);
      setMoveStatus(t("secretary.order.movedToMat", { name: sourceDiv.name, mat: targetMat }));
    } else {
      setInput((prev) => ({ ...prev, orderByDivision }));
      setPlanDirty(true);
      setMoveStatus(t("secretary.queue.moved", {
        name: sourceDiv.name,
        other: targetDiv.name,
        direction: t("secretary.queue.before"),
      }));
    }
  }

  function moveDivisionToEdge(id: string, block: string[], edge: "top" | "bottom") {
    if (block.length < 2) return;
    const targetId = edge === "top" ? block[0] : block[block.length - 1];
    if (!targetId || targetId === id) return;
    const ids = sortedDivisions.map((d) => d.id).filter((item) => item !== id);
    const targetIdx = ids.indexOf(targetId);
    if (targetIdx < 0) return;
    ids.splice(edge === "top" ? targetIdx : targetIdx + 1, 0, id);
    setDivisionOrder(ids);
    const movedDiv = sortedDivisions.find((d) => d.id === id);
    const targetDiv = sortedDivisions.find((d) => d.id === targetId);
    if (movedDiv && targetDiv) {
      setMoveStatus(t("secretary.queue.moved", {
        name: movedDiv.name,
        other: targetDiv.name,
        direction: t(edge === "top" ? "secretary.queue.before" : "secretary.queue.after"),
      }));
    }
  }

  function loadWorkbook(kind: SecretaryWorkbookImport["kind"], replaceSource?: string) {
    return run(async () => {
      const workbook = await previewSecretaryWorkbook();
      if (workbook) setWorkbookMapping((previous) => ({ workbook, kind, replaceSource, revision: (previous?.revision ?? 0) + 1 }));
    });
  }

  const orderOf = (division: SecretarySummary["divisions"][number]) => input.orderByDivision?.[division.id] ?? division.order ?? 0;
  const isDivisionFinished = (division: SecretarySummary["divisions"][number]) => {
    if (division.scoredClosed) return true;
    if (division.discipline === "scored") return false;
    if (division.liveTiming?.completedAt.length) return division.liveTiming.completedAt.every(at => at !== null);
    if (division.boutCount <= 0 || !division.matches?.length) return false;
    return division.matches.filter((m) => Boolean(m.winner)).length >= division.boutCount;
  };
  const sortedDivisions = [...(summary?.divisions ?? [])].sort((a, b) => orderOf(a) - orderOf(b));
  const explicitOrder = Boolean(Object.keys(input.orderByDivision ?? {}).length);
  const juniorBelts = new Set(summary?.athletes?.filter(a =>
    a.age != null && a.age >= 14 && a.age <= 17 &&
    /^(?:[12]\s*(?:\u0433\u0443\u043f|gup)|\d+\s*(?:\u0434\u0430\u043d|dan))$/i.test(a.qualification?.trim() ?? "")
  ).map(a => a.id));
  const query = categorySearch.trim().toLocaleLowerCase();
  const matOf = (d: SecretarySummary["divisions"][number]) => input.matByDivision?.[d.id] ?? d.mat;
  const dayOf = (d: SecretarySummary["divisions"][number]) => Number((input.categoryCodes?.[d.id] || d.code || "1")[0]) || 1;
  const transfer = sortedDivisions.find(d => d.id === transferId);
  const networked = Boolean(lanHost || summary?.pairedMats || sortedDivisions.some(d => d.formatLock === "shared"));
  const filtered = sortedDivisions
    .filter(d => !filterMat || String(matOf(d)) === filterMat || d.id === editingMat || !isValidMatDraft(d.id))
    .filter(d => !filterType || (d.discipline ?? "sparring") === filterType)
    .map(division => ({ division, finished: isDivisionFinished(division) }))
    .filter(({ division }) => !query || [division.name, input.categoryCodes?.[division.id] ?? division.code]
      .some((value) => value?.toLocaleLowerCase().includes(query)))
    .sort((a, b) => Number(a.finished) - Number(b.finished) ||
      dayOf(a.division) - dayOf(b.division) ||
      (explicitOrder || (allowAlternating && tab === "plan") ? 0 : programmeBlock(a.division) - programmeBlock(b.division)));
  const finishedCount = filtered.filter(row => row.finished).length;
  const visibleDivisions = filtered.filter(row => showFinished || !row.finished);
  const swappable = new Map<string, string[]>();
  for (const { division: d, finished } of visibleDivisions) {
    if (finished || d.formatLock === "started" || d.liveTiming?.onBoard || d.liveTiming?.completedAt.some(at => at !== null)) continue;
    const key = allowAlternating && tab === "plan"
      ? [dayOf(d), matOf(d)].join("/")
      : [dayOf(d), matOf(d), programmeBlock(d)].join("/");
    const block = swappable.get(key) ?? [];
    block.push(d.id);
    swappable.set(key, block);
  }
  const codeDivisions = sortedDivisions.map((division) => ({ ...division, mat: input.matByDivision?.[division.id] ?? division.mat }));
  const quickMats = [...new Set([1, 2, ...(input.extraMats ?? []), ...codeDivisions.map(d => d.mat)])]
    .filter(n => n > 0 && n <= 50).sort((a, b) => a - b);
  const missingMat = codeDivisions.filter(d => !Number.isInteger(d.mat) || d.mat < 1 || d.mat > 50);
  const solo = codeDivisions.filter(d => d.athleteCount < 2);
  const persistedCodes = saved ? summary?.divisions : undefined;
  const codeErrors = validateCategoryCodes(codeDivisions, input.categoryCodes ?? {}, persistedCodes);
  function isValidMatDraft(id: string) {
    const value = matDrafts[id];
    return value == null || (/^\d+$/.test(value) && Number(value) <= 50);
  }
  const invalidMats = Object.keys(matDrafts).filter(id => !isValidMatDraft(id));
  const mats = [...new Set(sortedDivisions.filter((division) => division.boutCount || division.performanceCount)
    .map((division) => input.matByDivision?.[division.id] ?? division.mat).filter((number) => number > 0))].sort((a, b) => a - b);
  const selectedMat = mats.includes(mat) ? mat : mats[0] ?? 1;
  const drawnDivisions = sortedDivisions.filter((division) => division.matches?.length);
  const drawn = drawnDivisions.find((division) => division.id === drawDivision) ?? drawnDivisions[0];
  const editDraw = drawnDivisions.find((division) => division.id === editDrawId);

  function changeBracket(edit: SecretaryBracketEdit, confirmed: boolean) {
    void run(async () => {
      if (saved) startWorkspace(await editSecretaryBracket(edit, confirmed), { preservePlan: true, sameTournament: true });
      else {
        const next = { ...input, bracketEdits: [...(input.bracketEdits ?? []), edit] };
        setSummary(await previewSecretaryTournament(next));
        setInput(next);
        persistDraft(next);
        setDraftDirty(true);
      }
    });
  }
  const ldjFiles = input.ldjFiles ?? [];
  const dateOf = (value: Date) => ({ year: value.getFullYear(), month: value.getMonth() + 1, day: value.getDate() });
  const currentDate = input.date ?? dateOf(new Date());
  const canSaveDraftFile = !busy && !editorDirty && !weightDirty && !formatsDirty && invalidMats.length === 0;

  async function saveDraftFile(destination?: string) {
    const next = { ...input, date: currentDate };
    const path = await saveSecretaryDraftFile(JSON.stringify({ input: next, tab, preview: !!summary }));
    if (!path) return;
    setInput(next);
    // The exported file is the backup. Browser storage remains a convenience copy.
    persistDraft(next);
    setSavedDraftSnapshot(JSON.stringify(next));
    setDraftDirty(false);
    setPlanDirty(false);
    setNotice(t("secretary.champSaved", { path }));
    if (destination) window.location.hash = destination;
  }
  const date = `${currentDate.year}-${String(currentDate.month).padStart(2, "0")}-${String(currentDate.day).padStart(2, "0")}`;
  const bannerDate = date.split("-").reverse().join(".");
  useEffect(() => {
    if (!saved) return;
    let active = true;
    const revision = bannerRevision.current;
    void (async () => {
      try {
        const banner = await getTournamentBanner(true, null);
        if (active && revision === bannerRevision.current) setSavedBanner(Boolean(banner?.dataUrl));
      } catch {
        // The tournament can still be managed without a banner.
      }
    })();
    return () => { active = false; };
  }, [saved, input.name, date, workspaceRevision]);

  async function publishBanner(url: string | null) {
    try {
      await setTournamentBanner(url, bannerDate);
      bannerRevision.current++;
      setSavedBanner(Boolean(url));
      setBannerStatus(t(url ? "secretary.banner.saved" : "secretary.banner.cleared"));
    } catch {
      setBannerStatus(t("secretary.banner.failed"));
    }
  }

  function changeBanner(file: File | null) {
    if (file && file.size > 1_500_000) {
      setBannerStatus(t("secretary.banner.tooLarge"));
      return;
    }
    void run(async () => {
      let url: string | null = null;
      if (file) {
        const reader = new FileReader();
        url = await new Promise<string>((resolve) => {
          reader.onloadend = () => resolve(typeof reader.result === "string" ? reader.result : "");
          reader.readAsDataURL(file);
        });
        if (!validBanner(url)) {
          setBannerStatus(t("secretary.banner.failed"));
          return;
        }
      }
      if (saved) return publishBanner(url);
      setInput(prev => ({ ...prev, tournamentBanner: url ?? undefined }));
      setDraftDirty(true);
      setBannerStatus(t(url ? "secretary.banner.draft" : "secretary.banner.cleared"));
    });
  }
  const reporting = (division: SecretarySummary["divisions"][number]) => input.reportingByDivision?.[division.id] ?? division.reporting ?? false;
  function sortDivisions() {
    const ids = sortedDivisions.map(d => d.id);
    const priority = new Map(sortedDivisions.map(d => [d.id, sortBy === "blackBelt" ? Boolean(d.blackBelt) : reporting(d)]));
    for (const block of swappable.values()) {
      const positions = block.map(id => ids.indexOf(id));
      const ordered = [...block].sort((a,b) => Number(priority.get(b)) - Number(priority.get(a)));
      positions.forEach((at, i) => { ids[at] = ordered[i]; });
    }
    if (ids.every((id, i) => sortedDivisions[i].id === id)) {
      setMoveStatus(t("secretary.queue.unchanged"));
      return;
    }
    setDivisionOrder(ids);
    setMoveStatus(t("secretary.queue.sorted"));
  }

  const firstStep = !saved && !summary && tab === "entries";
  const LaunchPanel = saved && matOpen && !planDirty ? "details" : "div";
  const primaryTabs: readonly Tab[] = saved ? workingTabs : firstStep ? ["entries"] : draftSteps;
  const moreTabs: readonly Tab[] = saved ? extraTabs : firstStep ? ["groups", "plan", "mandate"] : ["mandate"];
  function tabLabel(step: Tab) {
    if (step === "monitor") return t("secretaryFlow.monitor");
    if (step === "results" || step === "statistics") return t(`${step}.title`);
    return step === "protests" ? t("secretary.protests.title") : t(`secretary.tabs.${step}`);
  }
  function sectionButton(step: Tab) {
    const stepNumber = draftSteps.indexOf(step as typeof draftSteps[number]) + 1;
    return <button type="button" key={step} className="secretary-button" disabled={busy}
      aria-current={tab === step ? "step" : undefined} onClick={() => changeTab(step)}>
      {!saved && stepNumber > 0 && <span className="secretary-step-num" aria-hidden="true">{stepNumber}</span>}
      {tabLabel(step)}
    </button>;
  }

  if (initialLoading) return (
    <main className="secretary" data-route="secretary" aria-busy="true">
      <header className="secretary-header">
        <div className="secretary-identity"><h1>{t("route.secretary")}</h1></div>
        <button type="button" className="secretary-button" onClick={() => back("#/home")}>{t("route.home")}</button>
      </header>
      <section className="secretary-loading secretary-panel" role="status">{t("home.loading")}</section>
    </main>
  );

  const lanTools = (
      <details className="secretary-panel secretary-lan">
        <summary>{t("lan.host")}</summary>
        <ol>
          <li>{t("lan.hostNetwork")}</li>
          <li>{t("lan.hostOpen", { section: t("lan.matRole") })}</li>
          <li>{t("lan.hostEnter", { button: t("lan.join") })}</li>
        </ol>
        {(!saved || unsaved) && <p>{t("lan.hostSave")}</p>}
        <button type="button" className="secretary-button" disabled={!saved || unsaved || busy} onClick={() => void run(async () => {
          setLanHost(await startLanHost());
        })}>{t("lan.hostShow")}</button>
        <div role="status">
          {saved && lanHost && <dl className="secretary-counts">
            <div><dt>{t("lan.address")}</dt><dd><code>{lanHost.address}</code></dd></div>
            <div><dt>{t("lan.code")}</dt><dd><code>{lanHost.code}</code></dd></div>
            <div><dt>{t("lan.matNumber")}</dt><dd>{assignedMats.length ? assignedMats.join(", ") : t("lan.hostNoMats")}</dd></div>
          </dl>}
          {saved && lanHost?.address.startsWith("127.") && <p>{t("lan.hostLocalOnly")}</p>}
        </div>
        {saved && lanHost && <button type="button" className="secretary-button" disabled={busy || unsaved} onClick={() => void run(async () => {
          const workspace = await loadSecretaryTournament();
          if (workspace) {
            setInput(workspace.input);
            setSummary(workspace.preview);
          }
        })}>{t("lan.refresh")}</button>}
      </details>
  );

  return (
    <main className="secretary" data-route="secretary" aria-busy={busy}>
      <header className="secretary-header">
        <div className="secretary-identity"><h1>{t("route.secretary")}</h1>{input.name && <p>{input.name}</p>}</div>
        {!saved && <button type="button" className="secretary-button" disabled={!canSaveDraftFile}
          onClick={() => void run(() => saveDraftFile())}>{t("secretary.saveDraft")}</button>}
        {saved && planDirty && <button type="button" className="secretary-button secretary-primary" disabled={busy || codeErrors.length > 0 || invalidMats.length > 0}
          onClick={() => void run(async () => {
            startWorkspace(await saveSecretaryPlan(input), { sameTournament: true });
            if (tab === "plan") setPaceStale(true);
          })}>{t("secretary.savePlan")}</button>}
        {saved && !planDirty && <button type="button" className="secretary-button" disabled={busy || unsaved}
          onClick={() => setPrivateExport("tournament")}>{t("secretary.saveChamp")}</button>}
        {!saved && <ServiceSettings className="secretary-button" />}
        <button type="button" className="secretary-button" disabled={busy} onClick={() => back("#/home")}>{t("route.home")}</button>
        {matOpen && <button type="button" className="secretary-button" disabled={busy} onClick={() => back()}>{t("secretary.back")}</button>}
      </header>
      {matOpen && <LiveMatStatus saved={saved} workspaceRevision={workspaceRevision} />}
      <div role="status" className="secretary-tul-alerts">
        {alerts.map(alert => <div key={alert.mat}>
          <strong>{t("secretary.queue.tulEnding", alert)}</strong>
          {alert.donor && <button type="button" className="secretary-button" disabled={busy || unsaved}
            onClick={() => {
              setFilterMat(String(alert.donor));
              setFilterType("tul");
              setShowFinished(false);
              setCategorySearch("");
              changeTab("plan");
              requestAnimationFrame(() => summaryHeading.current?.focus());
            }}>{t("secretary.queue.review", alert)}</button>}
        </div>)}
      </div>
      {saved && unsaved && <p className="secretary-panel" role="status">{t("secretary.unsavedBanner")}</p>}
      <nav className="secretary-tabs" data-start={firstStep} aria-label={t("route.secretary")}>
        {primaryTabs.map((step) => sectionButton(step))}
        {firstStep && <p className="secretary-remaining">{t("secretaryFlow.stages")}</p>}
        {saved || firstStep ? <details className="secretary-more" ref={extraNav}>
          <summary className="secretary-button" data-current={moreTabs.includes(tab)}>
            {moreTabs.includes(tab) ? tabLabel(tab) : t("secretaryFlow.more")}
          </summary>
          <div className="secretary-actions">
            {moreTabs.map((step) => sectionButton(step))}
            {saved && <ServiceSettings className="secretary-button" />}
          </div>
        </details> : moreTabs.map((step) => sectionButton(step))}
      </nav>
      <div className="secretary-tool-groups">
      <details className="secretary-panel secretary-lan" open={backupMissing != null || journalReport != null}>
        <summary>{t(saved ? "secretary.documents" : "secretary.fileTools")}</summary>
        <div className="secretary-actions">
        <button type="button" className="secretary-button" disabled={busy} onClick={() => {
          if (unsaved) setConfirmNew(true);
          else clearDraft();
        }}>{t("secretary.new")}</button>
        <button type="button" className="secretary-button" disabled={busy} onClick={() => transition(() => void run(async () => {
          const workspace = await openSecretaryTournament();
          if (workspace && "draftPayload" in workspace) return restoreDraft(decodeDraft(workspace));
          if (workspace) {
            setCategorySearch("");
            startWorkspace(workspace);
          }
        }))}>{t("secretary.open")}</button>
        {hasWorkspace && !saved && <button type="button" className="secretary-button" disabled={busy} onClick={() => transition(() => void run(async () => {
          const workspace = await loadSecretaryTournament();
          if (workspace) {
            setCategorySearch("");
            startWorkspace(workspace);
          }
        }))}>{t("secretary.reopen")}</button>}
        {saved && <button type="button" className="secretary-button" disabled={busy || unsaved} onClick={() => {
          setError(null);
          setShowBoutFormats(true);
        }}>{t("secretary.boutFormats.title")}</button>}
        <label className="secretary-button">
          {t(hasBanner ? "secretary.banner.replace" : "secretary.banner.upload")}
          <input type="file" accept="image/png,image/jpeg,image/webp,image/gif" disabled={busy} hidden onChange={e => {
            const file = e.target.files?.[0];
            e.target.value = "";
            if (file) changeBanner(file);
          }} />
        </label>
        {hasBanner && <button type="button" className="secretary-button" disabled={busy} onClick={() => changeBanner(null)}>{t("secretary.banner.clear")}</button>}
        {!saved && <button type="button" className="secretary-button" disabled={busy} onClick={() => setShowRegulationImport(true)}>
          {t("secretary.regulation.openButton")}
        </button>}
        {bannerStatus && <span className="secretary-muted" role="status">{bannerStatus}</span>}
        {saved && <button type="button" className="secretary-button" disabled={busy || unsaved}
          onClick={() => setShowBracketPrint(true)}>{t("print.batch.title")}</button>}
        </div>
      {saved && <JournalBackup busy={busy} report={journalReport} backupMissing={backupMissing}
        onBackup={() => setPrivateExport("tournament")}
        onImport={() => void run(async () => {
          const imported = await importSecretaryJournals();
          if (imported) {
            setJournalReport(imported);
            setBackupMissing(null);
          }
        })} />}
      {saved && <details className="secretary-panel secretary-lan">
        <summary>{t("secretary.publish.title")}</summary>
        <div className="secretary-actions">
          <button type="button" className="secretary-button" disabled={busy || unsaved} onClick={() => void run(async () => {
            const count = await exportSecretaryBracketPng();
            if (count !== null) setNotice(t(count === 0 ? "secretary.publish.noBrackets" : "secretary.publish.bracketsSaved", { count }));
          })}>{t("secretary.publish.brackets")}</button>
          <button type="button" className="secretary-button" disabled={busy || unsaved} onClick={() => setPrivateExport("generalProtocol")}>
            {t("secretary.publish.general")}
          </button>
          <button type="button" className="secretary-button" disabled={busy || unsaved} onClick={() => setPrivateExport("finalProtocol")}>
            {t("secretary.publish.final")}
          </button>
          <button type="button" className="secretary-button" disabled={busy || unsaved} onClick={() => void run(async () => {
            const folder = await exportSecretaryVkCoach();
            if (folder !== null) setNotice(t("secretary.publish.vkCoachSaved", { folder }));
          })}>{t("secretary.publish.vkCoach")}</button>
        </div>
      </details>}
      {lanTools}
      </details>

      </div>
      {initialLoadFailed && <p className="secretary-error" role="alert">{t("secretary.errors.failed")}</p>}
      {draftSaveError && <p className="secretary-error" role="alert">{t("secretary.draftQuotaWarning")}</p>}
      {notice && <p className="secretary-notice" role="status">{notice}</p>}
      {error !== null && (
        <div className="secretary-error" role="alert">
          <strong>{t("secretary.error")}</strong>{error && <p>{error}</p>}
        </div>
      )}
      <div className="secretary-columns" data-step={tab} data-saved={saved}>
        {tab === "entries" && <>
        {!saved && <>
        <section className="secretary-panel" aria-labelledby="secretary-signups">
          <div className="secretary-panel-header">
            <h2 id="secretary-signups">{t("secretary.signups")}</h2>
            <button type="button" className="secretary-button" disabled={busy} onClick={() => transition(() => { setDraftRevision((revision) => revision + 1); setEditorDirty(false); editDraft({
              name: t("secretary.sampleName"),
              date: { year: 2026, month: 11, day: 14 },
              signups: t("secretary.sampleSignups"),
            }); })}>
              {t("secretary.sample")}
            </button>
          </div>
          <p className="secretary-muted">{t("secretaryFlow.intro")}</p>
          <form className="secretary-form" onSubmit={preview}>
            <label>
              {t("secretary.name")}
              <input ref={tournamentName} required disabled={busy} value={input.name} onChange={(event) => editDraft({
                ...input, name: event.target.value,
              })} />
            </label>
            <div className="secretary-form-row">
              <label>{t("secretary.date")}
                <input type="date" required disabled={busy} value={date} onChange={(event) => {
                  if (!event.target.value) return;
                  const [year, month, day] = event.target.value.split("-").map(Number);
                  reviewCategoryChange({ date: { year, month, day } });
                }} />
              </label>
              <label>{t("secretary.discipline.title")}
                <select disabled={busy} value={input.discipline ?? "sparring"} onChange={(event) => reviewCategoryChange({
                  discipline: event.target.value as SecretaryInput["discipline"],
                })}>
                  <option value="sparring">{t("secretary.discipline.sparring")}</option>
                  <option value="tul">{t("secretary.discipline.tul")}</option>
                  <option value="both">{t("secretary.discipline.both")}</option>
                  <option value="scored">{t("secretary.discipline.scored")}</option>
                </select>
              </label>
            </div>
            <details className="secretary-option" ref={manualRoster} key={draftRevision} open={Boolean(input.signups)}>
              <summary>{t("secretaryFlow.manual")}</summary>
            <label>
              {t("secretary.roster")}
              <textarea
                ref={rosterField}
                disabled={busy}
                value={input.signups}
                onChange={(event) => editRoster({ signups: event.target.value })}
                aria-describedby="secretary-format"
                spellCheck={false}
                rows={4}
                wrap="off"
              />
            </label>
            <p id="secretary-format" className="secretary-muted">{t("secretary.format")}</p>
            <label className="secretary-file">
              {t("secretary.file")}
              <input type="file" accept=".tsv,text/tab-separated-values" disabled={busy} onChange={importSignups} />
            </label>
            </details>
            <details className="secretary-option" key={`settings-${draftRevision}`}>
              <summary>{t("secretaryFlow.extraRules")}</summary>
            <GroupSettings key={draftRevision} input={input} busy={busy} onChange={editDraft} onDirtyChange={setEditorDirty} />
            </details>
            {editorDirty && <p role="status">{t("secretaryFlow.unsavedRules")}</p>}
            {input.signups.trim() && <p role="status">{t("secretaryFlow.readyRoster", { count: input.signups.split(/\r?\n/).filter((row) => row.trim()).length })}</p>}
            <button type="submit" className="secretary-button secretary-primary" disabled={busy || editorDirty}>{t("secretary.preview")}</button>
          </form>
        </section>
        <Workbooks busy={busy} signups={input.signupRows ?? []} ldjFiles={ldjFiles} onImport={(kind) => void loadWorkbook(kind)}
          onWeightDirtyChange={setWeightDirty}
          onReplaceSignup={(source) => void loadWorkbook("signup", source)}
          onRemoveSignup={(source) => editRoster({ signupRows: (input.signupRows ?? []).filter((row) => row.sourceFile !== source) })}
          onSaveWeights={saved ? undefined : (weights) => reviewRosterEdit({ signupRows: (input.signupRows ?? []).map((row, index) => weights[index] === undefined ? row : { ...row, weight: weights[index] }) })}
          onClearSignups={() => editRoster({ signupRows: [] })}
          onRemoveLdj={(index) => editRoster({ ldjFiles: ldjFiles.filter((_, i) => i !== index) })}
          onExport={(workbook) => {
            if (workbook.kind === "ldj" && workbook.data.rows.length) setPrivateExport(workbook);
            else void run(async () => {
              if (await exportSecretaryWorkbook(workbook)) setNotice(t("secretary.workbooks.saved"));
            });
          }} />
        </>}
        {saved && <p className="secretary-notice">{t("secretary.savedEntryHint")}</p>}
        </>}
        {tab === "entries" && ((input.signupRows?.length ?? 0) > 0 || (saved && !input.signups.trim() && !(input.ldjFiles?.length))) && (
          <RosterManager
            rows={input.signupRows ?? []}
            summary={summary}
            busy={busy}
            error={error}
            onReplaceRows={async (nextRows) => {
              if (saved) {
                return run(async () => {
                  startWorkspace(await updateSecretaryRoster(nextRows, input.ldjFiles ?? []), { preservePlan: true, sameTournament: true });
                  setNotice(t("secretary.rosterManager.updated"));
                });
              }
              const next = changedRoster(input, { signupRows: nextRows });
              if (next.teams !== input.teams && hasRosterAdjustments(input)) {
                setConfirmRosterImport(next);
                return true;
              }
              if (summary) {
                return run(async () => {
                  const nextSummary = await previewSecretaryTournament({ ...next, date: currentDate });
                  setInput(next);
                  persistDraft(next);
                  setSummary(nextSummary);
                  setDraftDirty(true);
                });
              }
              editDraft(next);
              return true;
            }}
          />
        )}
        {!saved && tab === "entries" && ((input.signupRows?.length ?? 0) > 0 || ldjFiles.length > 0) && <ApplicantEditor input={input} busy={busy} onChange={reviewRosterEdit} />}
        {saved && tab === "entries" && <SavedEntryEditor key={`${JSON.stringify(input.correctionLog)}:${savedEntryTarget ?? ""}`} summary={summary} initialAthleteName={savedEntryTarget} busy={busy} onDirtyChange={setEditorDirty} onSave={(payload) => run(async () => {
          startWorkspace(await correctSecretaryEntry(payload), { preservePlan: true, sameTournament: true });
          setSavedEntryTarget(null);
          setNotice(t("secretary.mandate.applied"));
        })} />}
        {saved && tab === "entries" && <RegisteredForms key={JSON.stringify(input.correctionLog)} busy={busy} onExport={(form) => setPrivateExport(form)} />}
        {tab === "mandate" && <Mandate key={input.name} corrections={input.correctionLog} athletes={saved ? summary?.athletes ?? [] : []} busy={busy} onDirtyChange={setEditorDirty}
          onApply={(rows) => run(async () => {
            startWorkspace(await applySecretaryMandate(rows), { preservePlan: true, sameTournament: true });
            setTab("mandate");
            setNotice(t("secretary.mandate.applied"));
          })}
          onExport={(athletes) => void run(async () => {
            if (await exportSecretaryWorkbook({ kind: "mandate", data: athletes })) setNotice(t("secretary.workbooks.saved"));
          })} />}
        {saved && tab === "protests" && <Protests key={workspaceRevision} onBracketChanged={() => void run(async () => {
          const workspace = await loadSecretaryTournament();
          if (workspace) setSummary(workspace.preview);
        })} />}
        {saved && tab === "monitor" && <MatMonitor input={input} preview={summary} />}
        {saved && tab === "results" && <Results />}
        {saved && tab === "statistics" && <Statistics />}
        {(tab === "groups" || tab === "plan") && (
        <section className="secretary-panel" aria-labelledby="secretary-groups">
          <div className="secretary-queue-heading">
            <h2 id="secretary-groups" tabIndex={-1} ref={summaryHeading}>{t(tab === "plan" ? "secretary.tabs.plan" : "secretary.groups")}</h2>
            {summary && <dl className="secretary-counts">
                <div><dt>{t("secretary.athletes")}</dt><dd>{summary.athleteCount}</dd></div>
                <div><dt>{t("secretary.clubs")}</dt><dd>{summary.clubCount}</dd></div>
                <div><dt>{t("secretary.categories")}</dt><dd>{summary.divisionCount}</dd></div>
                <div><dt>{t("secretary.bouts")}</dt><dd>{summary.boutCount}</dd></div>
              </dl>}
          </div>
          {summary ? (
            <>
              <div className="secretary-queue-tools">
                <LaunchPanel className="secretary-launch-wrap">
                  {LaunchPanel === "details" && <summary>{t("secretaryFlow.switch")}</summary>}
                <div className="secretary-actions secretary-launch" data-practice={saved && practice}>
                  {!saved && <p>{t(tab === "groups" ? "secretaryFlow.review" : "secretaryFlow.plan")}</p>}
                  {!saved && tab === "groups" && <button type="button" className="secretary-button" disabled={busy} onClick={() => changeTab("plan")}>{t("secretaryFlow.goPlan")}</button>}
                  {saved ? (
                    <>
                      {planDirty ? null : <>
                        <p role="status">{t("secretary.saved")}</p>
                        {!mats.length && <span>{t("secretaryFlow.emptyMat")}</span>}
                        <label>{t("secretary.mat")}{" "}<select value={selectedMat} disabled={busy || !mats.length}
                          onChange={(e) => setMat(Number(e.target.value))}>
                          {mats.map((number) => <option key={number} value={number}>{number}</option>)}
                        </select></label>
                        <label><input type="checkbox" checked={practice} onChange={(e) => setPractice(e.target.checked)} /> {t("secretary.practice")}</label>
                        {practice && <span>{t("secretary.practiceCopy")}</span>}
                        {mats.length > 0 && <CallSheetButton load={(limit) => getSecretaryCallSheet(selectedMat, limit)} />}
                        <button type="button" className="secretary-button secretary-primary" disabled={busy || !mats.length} onClick={() => void openMat()}>
                          {t(practice ? "secretary.openMat" : "secretary.openLiveMat")}
                        </button>
                      </>}
                    </>
                  ) : (
                    <button type="button" className="secretary-button secretary-primary" disabled={busy || codeErrors.length > 0 || invalidMats.length > 0 || missingMat.length > 0 || solo.length > 0 || !summary.divisionCount || Boolean(summary.unassigned?.length)} onClick={() => void run(async () => {
                      const { tournamentBanner, ...draft } = input;
                      const prepared = { ...draft, dayPlan: draft.dayPlan ?? defaultDayPlan };
                      const preview = await prepareSecretaryTournament(prepared);
                      if (tournamentBanner) await publishBanner(tournamentBanner);
                      startWorkspace({ input: prepared, preview });
                    })}>{t("secretary.prepare")}</button>
                  )}
                </div>
                </LaunchPanel>
              {!saved && missingMat.length > 0 && <p role="alert" className="secretary-error">{t("secretary.drawMissing", { names: missingMat.map(d => d.name).join(", ") })}</p>}
              {!saved && solo.length > 0 && <p role="alert" className="secretary-error">{t("secretary.drawSolo", { names: solo.map(d => d.name).join(", ") })}</p>}
                {tab === "groups" && <GroupEditor summary={summary} saved={saved} busy={busy}
                  onRegister={(group, row) => void run(async () => startWorkspace(await registerSecretaryLateEntry(group, row, true), { preservePlan: true, sameTournament: true }))}
                  onOpenBracket={(id) => {
                    setError(null);
                    setDrawDivision(id);
                    setEditDrawId(id);
                  }}
                  onInspectAthlete={(saved || (input.signupRows?.length ?? 0) > 0) ? (name) => {
                    const norm = (s: string) => s.trim().replace(/\s+/g, " ").toLowerCase().replace(new RegExp(rosterPresets.yo, "g"), rosterPresets.ye);
                    const target = norm(name);
                    const idx = (input.signupRows ?? []).findIndex((r) => norm(r.fullName) === target);
                    if (idx >= 0) {
                      setInspectedRowIndex(idx);
                    } else if (saved) {
                      setSavedEntryTarget(name);
                      setTab("entries");
                    }
                  } : undefined}
                  onGroup={(edit) => {
                    const applyGroupEdit = (candidate: SecretaryGroupEdit) => void run(async () => {
                      if (saved) {
                        try {
                          startWorkspace(await editSecretaryGroup(candidate), { preservePlan: true, sameTournament: true });
                        } catch (err) {
                          const message = isCommandError(err) ? err.message : typeof err === "string" ? err : "";
                          if (
                            (candidate.kind === "move" || candidate.kind === "merge" || candidate.kind === "swapBetween") &&
                            !candidate.override &&
                            message === "secretary.errors.groupEligibility"
                          ) {
                            const sourceName = summary.divisions.find((d) => d.id === candidate.source)?.name ?? candidate.source;
                            const targetName = summary.divisions.find((d) => d.id === candidate.target)?.name ?? candidate.target;
                            setError(null);
                            setConfirmGroupOverride({ edit: candidate, sourceName, targetName });
                            return;
                          }
                          throw err;
                        }
                        return;
                      }
                      const affected = new Set(
                        candidate.kind === "rename" ? []
                          : candidate.kind === "place" ? [candidate.target]
                            : candidate.kind === "split" ? [candidate.source]
                              : [candidate.source, candidate.target],
                      );
                      const keptBracketEdits = (input.bracketEdits ?? []).filter((b) => !affected.has(b.group));
                      const keptCodesEntries = Object.entries(input.categoryCodes ?? {}).filter(([id]) => !affected.has(id));
                      const keptCodes = keptCodesEntries.length > 0 ? Object.fromEntries(keptCodesEntries) : undefined;
                      const next: SecretaryInput = {
                        ...input,
                        groupEdits: [...(input.groupEdits ?? []), candidate],
                        bracketEdits: keptBracketEdits,
                        categoryCodes: keptCodes,
                      };
                      try {
                        const nextSummary = await previewSecretaryTournament(next);
                        setSummary(nextSummary);
                        setInput(next);
                        persistDraft(next);
                        setDraftDirty(true);
                      } catch (err) {
                        const message = isCommandError(err) ? err.message : typeof err === "string" ? err : "";
                        if (
                          (candidate.kind === "move" || candidate.kind === "merge" || candidate.kind === "swapBetween") &&
                          !candidate.override &&
                          message === "secretary.errors.groupEligibility"
                        ) {
                          const sourceName = summary.divisions.find((d) => d.id === candidate.source)?.name ?? candidate.source;
                          const targetName = summary.divisions.find((d) => d.id === candidate.target)?.name ?? candidate.target;
                          setError(null);
                          setConfirmGroupOverride({ edit: candidate, sourceName, targetName });
                          return;
                        }
                        throw err;
                      }
                    });
                    applyGroupEdit(edit);
                  }}
                  onBracket={changeBracket} />}
              </div>
              {!saved && Boolean(summary.unassigned?.length) && (
                <p role="status" className="secretary-muted">{t("secretary.prepareBlockedUnassigned")}</p>
              )}
              {!saved && !summary.divisionCount && !summary.unassigned?.length && (
                <p role="status" className="secretary-muted">{t("secretary.prepareBlockedEmpty")}</p>
              )}
              {invalidMats.length > 0 && <p role="alert" className="secretary-error">{t("secretary.errors.invalidMat")}</p>}
              {tab === "groups" && codeErrors.length > 0 && <div role="alert" className="secretary-error">
                <p>{t("categoryCodes.fixErrors")}</p>
                <p>{t("secretaryFlow.fixCodes")}</p>
              </div>}
              {summary.autoPlaced?.map((item, index) => <p key={`auto-${index}`} role="status" className="secretary-muted">{t("categoryScheme.autoPlaced", { name: item.name, category: item.candidates.find((candidate) => candidate.id === item.chosen)?.name ?? item.chosen, choices: item.candidates.map((candidate) => candidate.name).join(", ") })}</p>)}
              {summary.groupingWarnings?.map((item, index) => <p key={`group-warning-${index}`} role="status" className="secretary-muted">{t(`categoryScheme.${item.kind}`, { names: item.names.join(", "), category: item.category ?? "" })}</p>)}
              {!!summary.weightWarnings?.length && <ul role="status" className="secretary-error">
                {summary.weightWarnings.map((warning, index) => <li key={index}>{t("secretary.workbooks.weightMismatch", warning)}</li>)}
              </ul>}
              {summary.pairWarnings?.map((warning, index) => <p role="status" key={`pair-${index}`} className="secretary-muted">{t("secretary.teams.pairWarning", { ...warning, region: warning.region || t("secretary.teams.unknownRegion") })}</p>)}
              {summary.teamWarnings?.map((warning, index) => <p role="status" key={index} className="secretary-muted">
                {t(warning.region ? "secretary.teams.quotaWarning" : "secretary.teams.regionMissing", { ...warning, discipline: t(`secretary.discipline.${warning.discipline}`) })}
              </p>)}
              <div className="secretary-queue-filters">
                <label>{t("secretary.categorySearch")}
                  <input type="search" value={categorySearch} onChange={(event) => setCategorySearch(event.target.value)} />
                </label>
                <details className="secretary-queue-options">
                  <summary>{t("secretary.queue.filters")}
                    {filterMat && " · " + (filterMat === "0" ? t("secretary.queue.unassigned") : `№${filterMat}`)}
                    {filterType && " · " + t(filterType === "scored" ? "secretary.queue.scored" : `secretary.boutFormats.${filterType}`)}
                  </summary>
                  <div className="secretary-actions">
                    <label>{t("secretary.queue.filterMat")}
                      <select value={filterMat} onChange={event => setFilterMat(event.target.value)}>
                        <option value="">{t("secretary.boutFormats.allMats")}</option>
                        <option value="0">{t("secretary.queue.unassigned")}</option>
                        {[...new Set([...mats, ...(Number(filterMat) ? [Number(filterMat)] : [])])].map(n =>
                          <option key={n} value={n}>{n}</option>)}
                      </select>
                    </label>
                    <label>{t("secretary.queue.filterType")}
                      <select value={filterType} onChange={event => setFilterType(event.target.value)}>
                        <option value="">{t("secretary.queue.any")}</option>
                        <option value="tul">{t("secretary.boutFormats.tul")}</option>
                        <option value="sparring">{t("secretary.boutFormats.sparring")}</option>
                        <option value="scored">{t("secretary.queue.scored")}</option>
                      </select>
                    </label>
                    {finishedCount > 0 && <label><input type="checkbox" checked={showFinished}
                      onChange={event => setShowFinished(event.target.checked)} />
                      {t("secretary.queue.showFinished", { total: finishedCount })}</label>}
                    {saved && <button type="button" className="secretary-button" disabled={busy || unsaved}
                      onClick={() => { setError(null); setShowBoutFormats(true); }}>
                      {t("secretary.queue.formats")}</button>}
                  </div>
                </details>
              </div>
              {tab === "plan" && (!saved || !networked) && <MatPlanner
                tournamentName={input.name}
                tournamentDate={bannerDate}
                dayPlan={input.dayPlan ?? defaultDayPlan}
                seniorIds={codeDivisions.filter(d => d.discipline !== "scored" &&
                  d.entrants?.some(e => "Athlete" in e.participant && juniorBelts.has(e.participant.Athlete))
                ).map(d => d.id)}
                onAutoPlan={networked || invalidMats.length || codeDivisions.some(d =>
                  d.formatLock || isDivisionFinished(d) || d.liveTiming?.onBoard || d.scoredPlayed
                ) ? undefined : ordered => {
                  const assignments = Object.fromEntries(ordered.map(d => [d.id, d.mat]));
                  const orderByDivision = Object.fromEntries(ordered.map((d, i) => [d.id, i + 1]));
                  setInput(prev => ({ ...prev, matByDivision: assignments, orderByDivision }));
                  setMatDrafts({});
                  setAllowAlternating(true);
                  setPlanDirty(true);
                  setError(null);
                  setFilterMat("");
                  setFilterType("");
                  setCategorySearch("");
                }}
                divisions={codeDivisions.map(d => ({ ...d, code: input.categoryCodes?.[d.id] ?? d.code }))}
                visibleIds={visibleDivisions.filter(({ division, finished }) =>
                  !finished && !(saved && division.formatLock)).map(({ division }) => division.id)}
                busy={busy}
                created={input.extraMats ?? []}
                onCreate={number => {
                  setInput(prev => ({ ...prev, extraMats: [...new Set([...(prev.extraMats ?? []), number])] }));
                  setPlanDirty(true);
                }}
                onAssign={(ids, number) => {
                  const assignments = Object.fromEntries(ids.map(id => [id, number]));
                  setMatDrafts(prev => ({ ...prev, ...Object.fromEntries(ids.map(id => [id, String(number)])) }));
                  setInput(prev => ({ ...prev, matByDivision: { ...prev.matByDivision, ...assignments } }));
                  setPlanDirty(true);
                  setError(null);
                }}
              />}
              <span className="secretary-muted" role="status">{moveStatus}</span>
              {tab === "plan" && (
                <div className="secretary-actions">
                  <p className="secretary-muted">{t(allowAlternating ? "secretary.queue.alternatingHint" : "secretary.queue.orderHint")} {t("secretary.order.dragHint")}</p>
                  <label>
                    <input
                      type="checkbox"
                      checked={allowAlternating}
                      disabled={busy}
                      onChange={(e) => setAllowAlternating(e.target.checked)}
                    />{" "}
                    {t("secretary.queue.allowAlternating")}
                  </label>
                </div>
              )}
              {tab === "plan" && selectedOrderId && (() => {
                const picked = visibleDivisions.find(({ division, finished }) => division.id === selectedOrderId && !finished);
                if (!picked) return null;
                const { division } = picked;
                const block = swappable.get(
                  allowAlternating
                    ? [dayOf(division), matOf(division)].join("/")
                    : [dayOf(division), matOf(division), programmeBlock(division)].join("/"),
                ) ?? [];
                const idx = block.indexOf(division.id);
                return (
                  <div className="secretary-actions secretary-order-bar" role="region" aria-label={t("secretary.order.title")}>
                    <strong>{t("secretary.order.selected", { name: division.name })}</strong>
                    <button type="button" className="secretary-button" disabled={busy || idx <= 0}
                      onClick={() => moveDivisionToEdge(division.id, block, "top")}>{t("secretary.order.top")}</button>
                    <button type="button" className="secretary-button" disabled={busy || idx <= 0}
                      onClick={() => moveDivision(division.id, block[idx - 1])}>↑</button>
                    <button type="button" className="secretary-button" disabled={busy || idx < 0 || idx === block.length - 1}
                      onClick={() => moveDivision(division.id, block[idx + 1])}>↓</button>
                    <button type="button" className="secretary-button" disabled={busy || idx < 0 || idx === block.length - 1}
                      onClick={() => moveDivisionToEdge(division.id, block, "bottom")}>{t("secretary.order.bottom")}</button>
                    <button type="button" className="secretary-button" onClick={() => setSelectedOrderId(null)}>
                      {t("secretary.order.clearSelect")}
                    </button>
                  </div>
                );
              })()}
              {!visibleDivisions.length && <p role="status">{t(finishedCount ? "secretary.queue.allDone" : "secretary.noCategoryMatches")}</p>}
              <div className="secretary-table-wrap">
                <table className="secretary-table">
                  <thead><tr>
                    <th scope="col">{t("secretary.category")}</th>
                    <th scope="col">{t("categoryCodes.code")}</th>
                    <th scope="col">{t("secretary.athletes")}</th>
                    <th scope="col">{t("secretary.bouts")}</th>
                    <th scope="col">{t("secretary.mat")}</th>
                    {tab === "groups" && saved && <th scope="col">{t("secretary.draw.editColumn")}</th>}
                      {tab === "plan" && <th scope="col">{t("secretary.reporting")}</th>}
                    {tab === "plan" && <th scope="col">{t("secretary.order.title")}</th>}
                  </tr></thead>
                  <tbody>{visibleDivisions.map(({ division, finished }) => {
                    const block = swappable.get(
                      allowAlternating && tab === "plan"
                        ? [dayOf(division), matOf(division)].join("/")
                        : [dayOf(division), matOf(division), programmeBlock(division)].join("/"),
                    ) ?? [];
                    const index = block.indexOf(division.id);
                    const fmt = division.boutFormat;
                    const canDrag = tab === "plan" && !busy && !finished && !division.formatLock;
                    return (
                    <tr
                      key={division.id}
                      className={finished ? "secretary-division-finished" : undefined}
                      data-finished={finished ? "true" : undefined}
                      data-selected-order={tab === "plan" && selectedOrderId === division.id ? "true" : undefined}
                      data-drop-target={tab === "plan" && dropTargetId === division.id ? "true" : undefined}
                      draggable={canDrag}
                      onDragStart={canDrag ? (event) => {
                        setDraggedDivisionId(division.id);
                        event.dataTransfer.effectAllowed = "move";
                        event.dataTransfer.setData("text/plain", division.id);
                      } : undefined}
                      onDragOver={tab === "plan" && draggedDivisionId && draggedDivisionId !== division.id && !finished ? (event) => {
                        event.preventDefault();
                        event.dataTransfer.dropEffect = "move";
                        if (dropTargetId !== division.id) setDropTargetId(division.id);
                      } : undefined}
                      onDragLeave={tab === "plan" && dropTargetId === division.id ? () => setDropTargetId(null) : undefined}
                      onDrop={tab === "plan" && draggedDivisionId && !finished ? (event) => {
                        event.preventDefault();
                        const source = draggedDivisionId || event.dataTransfer.getData("text/plain");
                        if (source && source !== division.id) reorderDivisionTo(source, division.id);
                        setDraggedDivisionId(null);
                        setDropTargetId(null);
                      } : undefined}
                      onDragEnd={() => { setDraggedDivisionId(null); setDropTargetId(null); }}
                    >
                      <th scope="row">
                        {finished && <span className="secretary-division-check" aria-hidden="true">✓</span>}
                        <span className="secretary-division-name">{division.name}</span>
                        {saved && fmt && !finished && <button type="button" className="secretary-queue-format"
                          disabled={busy || unsaved || Boolean(division.formatLock)}
                          aria-label={t("secretary.queue.edit", { name: division.name })}
                          onClick={() => { setError(null); setFormatCategory(division.id); setShowBoutFormats(true); }}>
                          {fmt.kind === "powerMeter" ? t("secretary.boutFormats.strikeCount", { count: fmt.strikes })
                            : fmt.kind === "tul" ? t("secretary.queue.patterns", { total: fmt.tuls })
                            : `${fmt.rounds} × ${Math.floor(fmt.roundSeconds / 60)}:${String(fmt.roundSeconds % 60).padStart(2, "0")}`}
                          {fmt.kind !== "powerMeter" && fmt.later && t("secretary.queue.stages")}
                        </button>}
                        {tab === "plan" && Boolean(division.matches?.length) && (
                          <button type="button" className="secretary-button"
                            disabled={busy || (saved && unsaved)}
                            aria-label={t("secretary.draw.openEditorFor", { name: division.name })}
                            onClick={() => {
                              setError(null);
                              setDrawDivision(division.id);
                              setEditDrawId(division.id);
                            }}>{t("secretary.draw.openEditor")}</button>
                        )}
                      </th>
                      <td>{input.categoryCodes?.[division.id] ?? division.code ?? "—"}</td>
                      <td>
                        {division.athleteCount}
                        {!finished && division.athleteCount === 2 && division.discipline !== "scored" && (
                          <span className="secretary-pair-badge">{t("secretary.queue.finalPair")}</span>
                        )}
                      </td>
                      <td>{division.discipline === "scored" ? t("secretary.scoredAttempts", { count: division.performanceCount ?? 0 }) : division.boutCount}</td>
                      <td>{finished ? matOf(division) || "—" : saved && (networked || division.formatLock) ? (
                        <button className="secretary-button" type="button" disabled={busy || unsaved}
                          aria-label={t("secretary.queue.transfer", { name: division.name, mat: matOf(division) || "—" })}
                          onClick={() => setTransferId(division.id)}>{matOf(division) || "—"} ⇄</button>
                      ) : <div className="mat-quick">
                        {quickMats.length <= 5 && quickMats.map(number => {
                          const active = isValidMatDraft(division.id) && matOf(division) === number;
                          const label = t("secretary.matPlanner.quick", { name: division.name, mat: number });
                          return <button type="button" className="secretary-button" key={number}
                            aria-label={label} title={label} aria-pressed={active} disabled={busy}
                            onClick={() => { if (!active) assignMat(division.id, String(number)); }}>
                            {number}
                          </button>;
                        })}
                        <input
                          type="number"
                          min={0}
                          max={50}
                          step={1}
                          disabled={busy}
                          aria-label={t("secretary.matFor", { name: division.name })}
                          value={matDrafts[division.id] ?? input.matByDivision?.[division.id] ?? division.mat}
                          aria-invalid={!isValidMatDraft(division.id)}
                          onFocus={() => setEditingMat(division.id)}
                          onBlur={() => setEditingMat(null)}
                          onChange={(event) => assignMat(division.id, event.target.value)}
                        />
                      </div>}</td>
                      {tab === "groups" && saved && <td>{Boolean(division.matches?.length) && (
                        <button className="secretary-button" type="button" disabled={busy || unsaved}
                          aria-label={t("secretary.draw.openEditorFor", { name: division.name })}
                          onClick={() => {
                            setError(null);
                            setDrawDivision(division.id);
                            setEditDrawId(division.id);
                          }}>{t("secretary.draw.openEditor")}</button>
                      )}</td>}
                      {tab === "plan" && <td><input type="checkbox" checked={reporting(division)} disabled={busy}
                        aria-label={t("secretary.reportingFor", { name: division.name })} onChange={(e) => {
                          setInput({ ...input, reportingByDivision: { ...input.reportingByDivision, [division.id]: e.target.checked } });
                          setPlanDirty(true);
                        }} /></td>}
                      {tab === "plan" && <td className="secretary-order">
                        {canDrag && (
                          <button
                            type="button"
                            className="secretary-drag-handle"
                            aria-pressed={selectedOrderId === division.id}
                            aria-label={t("secretary.order.select", { name: division.name })}
                            title={t("secretary.order.dragHint")}
                            onClick={() => setSelectedOrderId((prev) => (prev === division.id ? null : division.id))}
                          >
                            ⋮⋮
                          </button>
                        )}
                        <button className="secretary-button" type="button" disabled={busy || index <= 0} onClick={() => moveDivision(division.id, block[index - 1])}
                          aria-label={t("secretary.order.up", { name: division.name })}>↑</button>
                        <button className="secretary-button" type="button" disabled={busy || index < 0 || index === block.length - 1} onClick={() => moveDivision(division.id, block[index + 1])}
                          aria-label={t("secretary.order.down", { name: division.name })}>↓</button>
                      </td>}
                    </tr>
                    );
                  })}</tbody>
                </table>
              </div>
              {tab === "plan" && <div className="secretary-actions">
                <label>{t("secretary.sort.title")}{" "}<select value={sortBy} disabled={busy}
                  onChange={(event) => setSortBy(event.target.value as typeof sortBy)}>
                  <option value="blackBelt">{t("secretary.sort.blackBelt")}</option>
                  <option value="reporting">{t("secretary.sort.reporting")}</option>
                </select></label>
                <button type="button" className="secretary-button" disabled={busy} onClick={sortDivisions}>{t("secretary.sort.apply")}</button>
              </div>}
              {tab === "groups" && !saved && Boolean(summary.athletes?.length) && <Teams
                worldCup={input.worldCupTeams ?? false} regionalQuota={input.regionalTeamQuota ?? false}
                onRulesChange={(worldCupTeams, regionalTeamQuota) => void run(async () => {
                  const next = { ...input, worldCupTeams, regionalTeamQuota, categoryCodes: undefined };
                  setSummary(await previewSecretaryTournament(next));
                  setInput(next);
                })}
                athletes={summary.athletes ?? []} teams={input.teams ?? []} busy={busy} onChange={(teams) => void run(async () => {
                  const next = { ...input, teams, categoryCodes: undefined };
                  setSummary(await previewSecretaryTournament(next));
                  setInput(next);
                })} />}
              {tab === "groups" && saved && drawn && (
                <section className="secretary-day" aria-labelledby="secretary-draw-heading">
                  <h3 id="secretary-draw-heading">{t("secretary.draw.title")}</h3>
                  <label>{t("secretary.category")}{" "}<select value={drawn.id} onChange={(e) => setDrawDivision(e.target.value)}>
                    {drawnDivisions.map((division) => <option key={division.id} value={division.id}>{division.name}</option>)}
                  </select></label>
                  <table className="secretary-table">
                    <thead><tr><th>{t("secretary.draw.bout")}</th><th>{t("secretary.draw.round")}</th><th>{t("secretary.draw.red")}</th><th>{t("secretary.draw.blue")}</th><th scope="col">{t("lan.winner")}</th></tr></thead>
                    <tbody>{drawn.matches?.map((bout, index) => <tr key={`${bout.round}-${bout.number}-${index}`}>
                      <td>{bout.number || "—"}</td><td>{bout.round}</td><td>{bout.red || "—"}</td><td>{bout.blue || "—"}</td><td>{bout.winner || "—"}</td>
                    </tr>)}</tbody>
                  </table>
                </section>
              )}
              {tab === "plan" && <CategoryCodes divisions={codeDivisions} codes={input.categoryCodes} persisted={persistedCodes} busy={busy}
                onChange={(categoryCodes) => { setInput({ ...input, categoryCodes }); setPlanDirty(true); }} />}
              {tab === "plan" && <DayEstimate explicitOrder={explicitOrder} tournamentName={input.name} divisions={sortedDivisions.map((d) => ({ ...d, order: orderOf(d) }))} assignments={input.matByDivision} codes={input.categoryCodes} busy={busy}
                live={saved} planDirty={planDirty} stale={paceStale || draftDirty || editorDirty || weightDirty} date={input.date}
                plan={input.dayPlan ?? defaultDayPlan} onChange={(dayPlan) => {
                  setInput({ ...input, dayPlan });
                  setPlanDirty(true);
                }} />}
            </>
          ) : <><p className="secretary-muted">{t("secretary.noPreview")}</p>
            <button type="button" className="secretary-button secretary-primary" disabled={busy} onClick={() => changeTab("entries")}>{t("secretaryFlow.goEntries")}</button></>}
        </section>
        )}
      </div>
      {!saved && showRegulationImport && (
        <RegulationImportDialog
          current={input}
          onClose={() => setShowRegulationImport(false)}
          onApply={(patch) => {
            const sampleClear = input.signups.trim() === t("secretary.sampleSignups").trim()
              ? { signups: "" } : {};
            const next = changedCategorySettings(input, { ...sampleClear, ...patch });
            editDraft(next);
            setNotice(t("secretary.regulation.appliedNotice"));
          }}
        />
      )}
      {saved && showBracketPrint && <BracketPrintDialog divisions={sortedDivisions} onClose={() => setShowBracketPrint(false)} />}
      {saved && transfer && <TransferCategory division={transfer} matHints={matTransferHints} onClose={() => setTransferId(null)}
        onSaved={() => {
          setTransferId(null);
          void run(async () => {
            const fresh = await loadSecretaryTournament();
            if (fresh) startWorkspace(fresh, { sameTournament: true });
          });
        }} />}
      {saved && showBoutFormats && <Dialog title={t("secretary.boutFormats.title")} wide
        onClose={requestCloseBoutFormats}
        actions={[{ label: t("operator.details.close"), disabled: busy, onClick: requestCloseBoutFormats }]}>
        {error && <p className="secretary-error" role="alert">{error}</p>}
        <BoutFormats divisions={sortedDivisions} initial={sortedDivisions.find(d => d.id === formatCategory)} busy={busy} onDirtyChange={setFormatsDirty} onSave={(formats) => void run(async () => {
          startWorkspace(await saveSecretaryBoutFormats(formats), { preservePlan: true, sameTournament: true });
          closeBoutFormats();
          setNotice(t("secretary.boutFormats.saved"));
        })} />
      </Dialog>}
      {editDraw && <Dialog title={t("secretary.draw.editTitle", { name: editDraw.name })} wide
        onClose={() => setEditDrawId(null)}
        actions={[{ label: t("operator.events.close"), onClick: () => setEditDrawId(null) }]}>
        {error && <p className="secretary-error" role="alert">{error}</p>}
        <BracketEditor key={editDraw.id} group={editDraw} busy={busy} onApply={(edit) => changeBracket(edit, saved)} />
      </Dialog>}
      {workbookMapping && <WorkbookMapping key={workbookMapping.revision} {...workbookMapping} busy={busy} error={error} onClose={() => setWorkbookMapping(null)}
        onReload={() => void loadWorkbook(workbookMapping.kind, workbookMapping.replaceSource)}
        onImport={(action) => void run(async () => {
        const workbook = await action();
        const isSample = input.signups.trim() === t("secretary.sampleSignups").trim();
        const clearSample: Partial<SecretaryInput> = isSample ? {
          signups: "",
          ...(input.name.trim() === t("secretary.sampleName").trim() ? { name: "" } : {}),
        } : {};
        let next: SecretaryInput;
        if (workbook.kind === "ldj") {
          next = changedRoster(input, { ...clearSample, ldjFiles: [...(input.ldjFiles ?? []), { ...workbook.data, id: Math.max(0, ...(input.ldjFiles ?? []).map((file) => file.id)) + 1 }] });
        } else {
          const source = workbookMapping.workbook.sourceName;
          const result = replaceSignupFile(input.signupRows ?? [], workbook.data, source, workbookMapping.replaceSource);
          if (result.duplicate) throw t("secretary.workbooks.duplicateSignup", {
            athlete: result.duplicate.fullName, row: result.duplicate.rowNo,
            source: result.existing.sourceFile || t("secretary.workbooks.title"), existingRow: result.existing.rowNo,
          });
          next = changedRoster(input, { ...clearSample, signupRows: result.rows });
        }
        await previewSecretaryTournament({ ...next, name: next.name.trim() || workbookMapping.workbook.sourceName, date: next.date ?? dateOf(new Date()) });
        setWorkbookMapping(null);
        const resetsPlan = next.teams !== input.teams && hasRosterAdjustments(input);
        const replacesFile = workbook.kind === "signup" && Boolean(workbookMapping.replaceSource);
        if (resetsPlan || replacesFile) setConfirmRosterImport(next);
        else editDraft(next);
      })} />}
      {confirmRosterImport && <Dialog title={t("secretary.workbooks.applyImport")} onClose={() => setConfirmRosterImport(null)} actions={[
        { label: t("secretary.mapping.cancel"), onClick: () => setConfirmRosterImport(null) },
        { label: t("secretary.mapping.apply"), tone: "main", onClick: () => { editDraft(confirmRosterImport); setConfirmRosterImport(null); } },
      ]}><p>{t(confirmRosterImport.teams !== input.teams && hasRosterAdjustments(input) ? "secretary.workbooks.resetPlanHint" : "secretary.workbooks.replaceHint")}</p></Dialog>}
      {confirmCategoryChange && <Dialog title={t("secretaryUx.resetSettings")} onClose={() => setConfirmCategoryChange(null)} actions={[
        { label: t("secretary.privateExport.cancel"), onClick: () => setConfirmCategoryChange(null) },
        { label: t("secretaryUx.apply"), tone: "danger", onClick: () => { editDraft(confirmCategoryChange); setConfirmCategoryChange(null); } },
      ]}><p>{t("secretaryUx.resetHint")}</p></Dialog>}
      {confirmNew && <Dialog title={t("secretary.new")} onClose={() => setConfirmNew(false)} actions={[
        { label: t("secretary.privateExport.cancel"), onClick: () => setConfirmNew(false) },
        { label: t("secretary.new"), tone: "danger", onClick: () => {
          setConfirmNew(false); clearDraft();
        } },
      ]}><p>{t("secretary.newDraftHint")}</p></Dialog>}
      {confirmGroupOverride && <Dialog title={t("secretary.groupEditor.confirmOverrideTitle")} onClose={() => { setError(null); setConfirmGroupOverride(null); }} actions={[
        { label: t("secretary.privateExport.cancel"), onClick: () => { setError(null); setConfirmGroupOverride(null); } },
        { label: t("secretary.groupEditor.confirmOverrideApply"), tone: "danger", onClick: () => {
          const overrideEdit: SecretaryGroupEdit = { ...confirmGroupOverride.edit, override: true };
          setConfirmGroupOverride(null);
          void run(async () => {
            if (saved) {
              startWorkspace(await editSecretaryGroup(overrideEdit), { preservePlan: true, sameTournament: true });
              return;
            }
            const affected = new Set([overrideEdit.source, overrideEdit.target]);
            const keptBracketEdits = (input.bracketEdits ?? []).filter((b) => !affected.has(b.group));
            const keptCodesEntries = Object.entries(input.categoryCodes ?? {}).filter(([id]) => !affected.has(id));
            const keptCodes = keptCodesEntries.length > 0 ? Object.fromEntries(keptCodesEntries) : undefined;
            const next: SecretaryInput = {
              ...input,
              groupEdits: [...(input.groupEdits ?? []), overrideEdit],
              bracketEdits: keptBracketEdits,
              categoryCodes: keptCodes,
            };
            const nextSummary = await previewSecretaryTournament(next);
            setSummary(nextSummary);
            setInput(next);
            persistDraft(next);
            setDraftDirty(true);
          });
        } },
      ]}><p>{t("secretary.groupEditor.confirmOverrideBody", { source: confirmGroupOverride.sourceName, target: confirmGroupOverride.targetName })}</p></Dialog>}
      {inspectedRowIndex !== null && input.signupRows?.[inspectedRowIndex] && (() => {
        const rows = input.signupRows;
        const currentRow = rows[inspectedRowIndex];
        const norm = (s: string) => s.trim().replace(/\s+/g, " ").toLowerCase().replace(new RegExp(rosterPresets.yo, "g"), rosterPresets.ye);
        const rowDivs = (summary?.divisions ?? []).filter((d) =>
          (d.entrants ?? []).some((e) => norm(e.name) === norm(currentRow.fullName)),
        );
        const suggestions = {
          clubs: [...new Set(rows.map((r) => r.club).filter(Boolean))].sort(),
          coaches: [...new Set(rows.map((r) => r.coach).filter(Boolean))].sort(),
          regions: [...new Set(rows.map((r) => r.region).filter(Boolean))].sort(),
          districts: [...new Set(rows.map((r) => r.district).filter(Boolean))].sort(),
          departments: [...new Set(rows.map((r) => r.department).filter(Boolean))].sort(),
        };
        const applyRows = async (nextRows: SecretarySignupRow[]): Promise<boolean> => {
          let ok = true;
          if (saved) {
            ok = await run(async () => {
              startWorkspace(await updateSecretaryRoster(nextRows, input.ldjFiles ?? []), { preservePlan: true, sameTournament: true });
              setNotice(t("secretary.rosterManager.updated"));
            });
          } else {
            const next = changedRoster(input, { signupRows: nextRows });
            if (next.teams !== input.teams && hasRosterAdjustments(input)) {
              setConfirmRosterImport(next);
              setInspectedRowIndex(null);
              return true;
            }
            if (summary) {
              ok = await run(async () => {
                const nextSummary = await previewSecretaryTournament({ ...next, date: currentDate });
                setInput(next);
                persistDraft(next);
                setSummary(nextSummary);
                setDraftDirty(true);
              });
            } else {
              editDraft(next);
            }
          }
          if (ok) setInspectedRowIndex(null);
          return ok;
        };
        return (
          <AthleteModal
            initial={currentRow}
            isNew={false}
            busy={busy}
            error={error}
            divisions={rowDivs}
            suggestions={suggestions}
            onSave={(updated) => applyRows(rows.map((r, i) => (i === inspectedRowIndex ? updated : r)))}
            onDelete={() => applyRows(rows.filter((_, i) => i !== inspectedRowIndex))}
            onClose={() => setInspectedRowIndex(null)}
          />
        );
      })()}
      {pendingTransition && <Dialog title={t("secretary.unsaved.title")} onClose={() => setPendingTransition(null)} actions={[
        { label: t("secretary.unsaved.stay"), tone: "main", onClick: () => setPendingTransition(null) },
        ...(pendingTransition.leaveDestination && !saved && hasDraftContent(input) && canSaveDraftFile ? [{
          label: t("secretary.unsaved.saveAndLeave"),
          onClick: () => {
            const destination = pendingTransition.leaveDestination!;
            setPendingTransition(null);
            void run(() => saveDraftFile(destination));
          },
        }] : []),
        { label: t("secretary.unsaved.discard"), tone: "danger", onClick: () => {
          const action = pendingTransition.action;
          setPendingTransition(null);
          action();
        } },
      ]}><p>{t("secretary.unsaved.body")}</p></Dialog>}
      {privateExport && <Dialog title={t("secretary.privateExport.title")} onClose={() => setPrivateExport(null)} actions={[
        { label: t("secretary.privateExport.cancel"), onClick: () => setPrivateExport(null) },
        { label: t("secretary.privateExport.confirm"), tone: "main", onClick: () => {
          const target = privateExport;
          setPrivateExport(null);
          void run(async () => {
            if (target === "generalProtocol" || target === "finalProtocol") {
              if (await exportSecretaryProtocol(target === "finalProtocol", true)) setNotice(t("secretary.publish.protocolSaved"));
            } else if (target === "tournament") {
              const report = await exportSecretaryTournament(true);
              if (report) setBackupMissing(report.missingJournals);
            } else if (await exportSecretaryWorkbook(target, true)) {
              setNotice(t("secretary.workbooks.saved"));
            }
          });
        } },
      ]}>
        <p>{t(privateExport === "tournament" ? "secretary.privateExport.database"
          : typeof privateExport === "string" ? "secretary.publish.privateProtocol" : "secretary.privateExport.body")}</p>
      </Dialog>}
    </main>
  );
}
