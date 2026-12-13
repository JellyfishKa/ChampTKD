import { useEffect, useRef, useState, type ChangeEvent, type FormEvent } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  isCommandError,
  editSecretaryBracket,
  correctSecretaryEntry,
  registerSecretaryLateEntry,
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
  prepareSecretaryTournament,
  previewSecretaryTournament,
  saveSecretaryPlan,
  saveSecretaryBoutFormats,
  startLanHost,
  type LanHost,
  type SecretaryBracketEdit,
  type SecretaryInput,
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
import MatMonitor from "./MatMonitor";
import { Mandate } from "./Mandate";
import { GroupEditor } from "./GroupEditor";
import { BracketEditor } from "./BracketEditor";
import BoutFormats from "./BoutFormats";
import { BracketPrintDialog } from "./BracketPrintDialog";
import { SavedEntryEditor } from "./SavedEntryEditor";
import { RegisteredForms } from "./RegisteredForms";
import { ApplicantEditor } from "./ApplicantEditor";
import { Teams } from "./Teams";
import { GroupSettings } from "./GroupSettings";
import { Workbooks } from "./Workbooks";
import { WorkbookMapping } from "./WorkbookMapping";
import { changedCategorySettings, changedRoster, hasCategoryAdjustments, hasRosterAdjustments, replaceSignupFile } from "./roster";
import { Results } from "./Results";
import { Protests } from "./Protests";
import { Statistics } from "./Statistics";
import { CategoryCodes, validateCategoryCodes } from "./CategoryCodes";
import "./secretary.css";

const errorKinds = new Set([
  "missingName", "tooLong", "noEntries", "rowColumns", "rowRequired", "rowYear", "rowSex",
  "rowWeight", "duplicateEntry", "invalidMat", "noBouts", "failed", "exists", "invalidDate", "invalidPlan",
  "alreadyStarted", "rowAthlete", "rowAdmission", "workbook", "workbookHeaders", "workbookRegion", "workbookFlag",
  "invalidLdj", "rowQual", "rowDiscipline", "duplicateAthlete",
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
  const [input, setInput] = useState<SecretaryInput>({ name: "", signups: "" });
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
  const [draftDirty, setDraftDirty] = useState(false);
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
  const [pendingTransition, setPendingTransition] = useState<(() => void) | null>(null);
  const [mat, setMat] = useState(1);
  const [practice, setPractice] = useState(false);
  const [sortBy, setSortBy] = useState<"tul" | "sparring" | "blackBelt" | "reporting">("tul");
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
  const [showBoutFormats, setShowBoutFormats] = useState(false);
  const [showBracketPrint, setShowBracketPrint] = useState(false);
  const [busy, setBusy] = useState(false);
  const [initialLoading, setInitialLoading] = useState(true);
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
    if (!saved || busy || (tab !== "plan" && !(lanHost && tab === "groups" && !unsaved))) return;
    if (draftDirty || editorDirty || weightDirty) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    async function refresh() {
      try {
        const workspace = await loadSecretaryTournament();
        if (active && workspace) {
          setSummary(workspace.preview);
          if (!planDirty) setInput(workspace.input);
          setPaceStale(false);
        } else if (active) {
          setPaceStale(true);
        }
      } catch {
        if (active) setPaceStale(true);
      } finally {
        if (active) timer = setTimeout(() => void refresh(), tab === "plan" ? 10_000 : 2_000);
      }
    }
    if (tab === "plan") void refresh();
    else timer = setTimeout(() => void refresh(), 2_000);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [lanHost, saved, unsaved, busy, tab, planDirty, draftDirty, editorDirty, weightDirty]);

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
    void loadSecretaryTournament().then((workspace) => {
      if (active && workspace && !edited.current && !inFlight.current) {
        setInput(workspace.input);
        setSummary(workspace.preview);
        setSaved(true);
        setHasWorkspace(true);
        setTab("groups");
        setMat(workspace.preview.divisions[0]?.mat ?? 1);
      }
    }, () => { if (active) setInitialLoadFailed(true); })
      .finally(() => { if (active) setInitialLoading(false); });
    return () => { active = false; };
  }, []);

  function startWorkspace(
    workspace: SecretaryWorkspace,
    options: { preservePlan?: boolean; sameTournament?: boolean } = {},
  ) {
    const { preservePlan = false, sameTournament = false } = options;
    setWorkspaceRevision((revision) => revision + 1);
    if (!sameTournament) {
      setPractice(false);
      setLanHost(null);
      setJournalReport(null);
      setBackupMissing(null);
    }
    const keepPlan = preservePlan && planDirty;
    setInput(keepPlan ? { ...workspace.input, matByDivision: input.matByDivision,
      orderByDivision: input.orderByDivision, reportingByDivision: input.reportingByDivision,
      dayPlan: input.dayPlan, categoryCodes: input.categoryCodes } : workspace.input);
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

  function editDraft(next: SecretaryInput) {
    edited.current = true;
    setInput(next);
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
    if (dirty) setPendingTransition(() => action);
    else action();
  }

  function closeBoutFormats() {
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
    transition(() => { window.location.hash = destination; });
  }

  function clearDraft() {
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
      const match = /^secretary\.errors\.(\w+)(?::(\d+))?$/.exec(message);
      if (isCommandError(error) && (error.kind === "SecretaryBoutOnBoard" || error.kind === "SecretaryEmptyMat")) {
        setError(t(error.kind === "SecretaryEmptyMat" ? "secretary.errors.emptyMat" : "secretary.errors.boutOnBoard"));
      } else {
        const key = match?.[1];
        setError(key && errorKinds.has(key) ? t(`secretary.errors.${key}`, { line: match?.[2] ?? "—" }) : message);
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
      if (input.signups || draftDirty || planDirty || editorDirty) setPendingTransition(() => replace);
      else replace();
    });
  }

  function openMat() {
    return run(async () => {
      await openSecretaryMat(selectedMat, practice);
      onOpened();
    });
  }

  function moveDivision(id: string, offset: number) {
    if (!summary) return;
    const ids = sortedDivisions.map((division) => division.id);
    const index = ids.indexOf(id);
    const next = index + offset;
    if (next < 0 || next >= ids.length) return;
    [ids[index], ids[next]] = [ids[next], ids[index]];
    setDivisionOrder(ids);
  }

  function setDivisionOrder(ids: string[]) {
    setInput({ ...input, orderByDivision: Object.fromEntries(ids.map((division, order) => [division, order + 1])) });
    setPlanDirty(true);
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
    if (division.boutCount <= 0 || !division.matches?.length) return false;
    return division.matches.filter((m) => Boolean(m.winner)).length >= division.boutCount;
  };
  const sortedDivisions = [...(summary?.divisions ?? [])].sort((a, b) => orderOf(a) - orderOf(b));
  const query = categorySearch.trim().toLocaleLowerCase();
  const visibleDivisions = sortedDivisions.map((division, index) => ({ division, index }))
    .filter(({ division }) => !query || [division.name, input.categoryCodes?.[division.id] ?? division.code]
      .some((value) => value?.toLocaleLowerCase().includes(query)));
  const codeDivisions = sortedDivisions.map((division) => ({ ...division, mat: input.matByDivision?.[division.id] ?? division.mat }));
  const persistedCodes = saved ? summary?.divisions : undefined;
  const codeErrors = validateCategoryCodes(codeDivisions, input.categoryCodes ?? {}, persistedCodes);
  const invalidMats = Object.entries(matDrafts).filter(([, value]) => !/^\d+$/.test(value) || Number(value) < 0 || Number(value) > 50);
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
      }
    });
  }
  const ldjFiles = input.ldjFiles ?? [];
  const dateOf = (value: Date) => ({ year: value.getFullYear(), month: value.getMonth() + 1, day: value.getDate() });
  const currentDate = input.date ?? dateOf(new Date());
  const date = `${currentDate.year}-${String(currentDate.month).padStart(2, "0")}-${String(currentDate.day).padStart(2, "0")}`;
  const reporting = (division: SecretarySummary["divisions"][number]) => input.reportingByDivision?.[division.id] ?? division.reporting ?? false;
  function sortDivisions() {
    const matches = (division: SecretarySummary["divisions"][number]) => {
      if (sortBy === "blackBelt") return Boolean(division.blackBelt);
      if (sortBy === "reporting") return reporting(division);
      return division.discipline === sortBy;
    };
    setDivisionOrder([...sortedDivisions].sort((a, b) => Number(matches(b)) - Number(matches(a))).map((division) => division.id));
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

  return (
    <main className="secretary" data-route="secretary" aria-busy={busy}>
      <header className="secretary-header">
        <div className="secretary-identity"><h1>{t("route.secretary")}</h1>{input.name && <p>{input.name}</p>}</div>
        <ServiceSettings className="secretary-button" />
        <button type="button" className="secretary-button" disabled={busy} onClick={() => back("#/home")}>{t("route.home")}</button>
        {matOpen && <button type="button" className="secretary-button" disabled={busy} onClick={() => back()}>{t("secretary.back")}</button>}
      </header>
      {matOpen && <LiveMatStatus saved={saved} workspaceRevision={workspaceRevision} />}
      {saved && unsaved && <p className="secretary-panel" role="status">{t("secretary.unsavedBanner")}</p>}
      <nav className="secretary-tabs" data-start={firstStep} aria-label={t("route.secretary")}>
        {primaryTabs.map((step) => sectionButton(step))}
        {firstStep && <p className="secretary-remaining">{t("secretaryFlow.stages")}</p>}
        {saved || firstStep ? <details className="secretary-more" ref={extraNav}>
          <summary className="secretary-button" data-current={moreTabs.includes(tab)}>
            {moreTabs.includes(tab) ? tabLabel(tab) : t("secretaryFlow.more")}
          </summary>
          <div className="secretary-actions">{moreTabs.map((step) => sectionButton(step))}</div>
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
      </details>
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

      </div>
      {initialLoadFailed && <p className="secretary-error" role="alert">{t("secretary.errors.failed")}</p>}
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
        {!saved && tab === "entries" && ((input.signupRows?.length ?? 0) > 0 || ldjFiles.length > 0) && <ApplicantEditor input={input} busy={busy} onChange={reviewRosterEdit} />}
        {saved && tab === "entries" && <SavedEntryEditor key={JSON.stringify(input.correctionLog)} busy={busy} onDirtyChange={setEditorDirty} onSave={(payload) => run(async () => {
          startWorkspace(await correctSecretaryEntry(payload), { preservePlan: true, sameTournament: true });
          setTab("mandate");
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
          <h2 id="secretary-groups" tabIndex={-1} ref={summaryHeading}>{t(tab === "plan" ? "secretary.tabs.plan" : "secretary.groups")}</h2>
          {summary ? (
            <>
              <LaunchPanel className="secretary-launch-wrap">
                {LaunchPanel === "details" && <summary>{t("secretaryFlow.switch")}</summary>}
              <div className="secretary-actions secretary-launch" data-practice={saved && practice}>
                {!saved && <p>{t(tab === "groups" ? "secretaryFlow.review" : "secretaryFlow.plan")}</p>}
                {!saved && tab === "groups" && <button type="button" className="secretary-button" disabled={busy} onClick={() => changeTab("plan")}>{t("secretaryFlow.goPlan")}</button>}
                {saved ? (
                  <>
                    {planDirty ? <button type="button" className="secretary-button secretary-primary" disabled={busy || codeErrors.length > 0 || invalidMats.length > 0} onClick={() => void run(async () => {
                      startWorkspace(await saveSecretaryPlan(input), { sameTournament: true });
                      if (tab === "plan") setPaceStale(true);
                    })}>{t("secretary.savePlan")}</button> : <>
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
                  <button type="button" className="secretary-button secretary-primary" disabled={busy || codeErrors.length > 0 || invalidMats.length > 0 || !summary.divisionCount || Boolean(summary.unassigned?.length)} onClick={() => void run(async () => {
                    const prepared = { ...input, dayPlan: input.dayPlan ?? defaultDayPlan };
                    startWorkspace({ input: prepared, preview: await prepareSecretaryTournament(prepared) });
                  })}>{t("secretary.prepare")}</button>
                )}
              </div>
              </LaunchPanel>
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
              <dl className="secretary-counts">
                <div><dt>{t("secretary.athletes")}</dt><dd>{summary.athleteCount}</dd></div>
                <div><dt>{t("secretary.clubs")}</dt><dd>{summary.clubCount}</dd></div>
                <div><dt>{t("secretary.categories")}</dt><dd>{summary.divisionCount}</dd></div>
                <div><dt>{t("secretary.bouts")}</dt><dd>{summary.boutCount}</dd></div>
              </dl>
              {tab === "groups" && <GroupEditor summary={summary} saved={saved} busy={busy}
                onRegister={(group, row) => void run(async () => startWorkspace(await registerSecretaryLateEntry(group, row, true), { preservePlan: true, sameTournament: true }))}
                onGroup={(edit) => void run(async () => {
                  const next = { ...input, groupEdits: [...(input.groupEdits ?? []), edit], bracketEdits: [], categoryCodes: undefined };
                  setSummary(await previewSecretaryTournament(next)); setInput(next);
                })}
                onBracket={changeBracket} />}
              <label>{t("secretary.categorySearch")}
                <input type="search" value={categorySearch} onChange={(event) => setCategorySearch(event.target.value)} />
              </label>
              {query && !visibleDivisions.length && <p role="status">{t("secretary.noCategoryMatches")}</p>}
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
                  <tbody>{visibleDivisions.map(({ division, index }) => {
                    const finished = isDivisionFinished(division);
                    return (
                    <tr key={division.id} className={finished ? "secretary-division-finished" : undefined} data-finished={finished ? "true" : undefined}>
                      <th scope="row">
                        {finished && <span className="secretary-division-check" aria-hidden="true">✓</span>}
                        <span className="secretary-division-name">{division.name}</span>
                      </th>
                      <td>{input.categoryCodes?.[division.id] ?? division.code ?? "—"}</td>
                      <td>{division.athleteCount}</td>
                      <td>{division.discipline === "scored" ? t("secretary.scoredAttempts", { count: division.performanceCount ?? 0 }) : division.boutCount}</td>
                      <td><input
                        type="number"
                        min={0}
                        max={50}
                        step={1}
                        disabled={busy}
                        aria-label={t("secretary.matFor", { name: division.name })}
                        value={matDrafts[division.id] ?? input.matByDivision?.[division.id] ?? division.mat}
                        aria-invalid={invalidMats.some(([id]) => id === division.id)}
                        onChange={(event) => assignMat(division.id, event.target.value)}
                      /></td>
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
                        <button className="secretary-button" type="button" disabled={busy || index === 0} onClick={() => moveDivision(division.id, -1)}
                          aria-label={t("secretary.order.up", { name: division.name })}>↑</button>
                        <button className="secretary-button" type="button" disabled={busy || index === sortedDivisions.length - 1} onClick={() => moveDivision(division.id, 1)}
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
                  <option value="tul">{t("secretary.sort.tul")}</option>
                  <option value="sparring">{t("secretary.sort.sparring")}</option>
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
              {tab === "plan" && <DayEstimate tournamentName={input.name} divisions={sortedDivisions.map((d) => ({ ...d, order: orderOf(d) }))} assignments={input.matByDivision} codes={input.categoryCodes} busy={busy}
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
      {saved && showBracketPrint && <BracketPrintDialog divisions={sortedDivisions} onClose={() => setShowBracketPrint(false)} />}
      {saved && showBoutFormats && <Dialog title={t("secretary.boutFormats.title")} wide
        onClose={requestCloseBoutFormats}
        actions={[{ label: t("operator.details.close"), disabled: busy, onClick: requestCloseBoutFormats }]}>
        {error && <p className="secretary-error" role="alert">{error}</p>}
        <BoutFormats divisions={sortedDivisions} busy={busy} onDirtyChange={setFormatsDirty} onSave={(formats) => void run(async () => {
          startWorkspace(await saveSecretaryBoutFormats(formats), { preservePlan: true, sameTournament: true });
          closeBoutFormats();
          setNotice(t("secretary.boutFormats.saved"));
        })} />
      </Dialog>}
      {saved && editDraw && <Dialog title={t("secretary.draw.editTitle", { name: editDraw.name })}
        onClose={() => setEditDrawId(null)}
        actions={[{ label: t("operator.events.close"), onClick: () => setEditDrawId(null) }]}>
        {error && <p className="secretary-error" role="alert">{error}</p>}
        <BracketEditor key={editDraw.id} group={editDraw} busy={busy} onApply={(edit) => changeBracket(edit, true)} />
      </Dialog>}
      {workbookMapping && <WorkbookMapping key={workbookMapping.revision} {...workbookMapping} busy={busy} error={error} onClose={() => setWorkbookMapping(null)}
        onReload={() => void loadWorkbook(workbookMapping.kind, workbookMapping.replaceSource)}
        onImport={(action) => void run(async () => {
        const workbook = await action();
        let next: SecretaryInput;
        if (workbook.kind === "ldj") {
          next = changedRoster(input, { ldjFiles: [...(input.ldjFiles ?? []), { ...workbook.data, id: Math.max(0, ...(input.ldjFiles ?? []).map((file) => file.id)) + 1 }] });
        } else {
          const source = workbookMapping.workbook.sourceName;
          const result = replaceSignupFile(input.signupRows ?? [], workbook.data, source, workbookMapping.replaceSource);
          if (result.duplicate) throw t("secretary.workbooks.duplicateSignup", {
            athlete: result.duplicate.fullName, row: result.duplicate.rowNo,
            source: result.existing.sourceFile || t("secretary.workbooks.title"), existingRow: result.existing.rowNo,
          });
          next = changedRoster(input, { signupRows: result.rows });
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
      {pendingTransition && <Dialog title={t("secretary.unsaved.title")} onClose={() => setPendingTransition(null)} actions={[
        { label: t("secretary.unsaved.stay"), tone: "main", onClick: () => setPendingTransition(null) },
        { label: t("secretary.unsaved.discard"), tone: "danger", onClick: () => {
          const action = pendingTransition;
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
