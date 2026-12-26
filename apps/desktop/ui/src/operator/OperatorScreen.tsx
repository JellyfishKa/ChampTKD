import { OperatorAttempt } from "../lib/useScopedGesture";
import {
  useCallback, useEffect, useId, useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent, type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import {
  editMatBracket, getEquipmentStatus, isCommandError, loadMatBracketEditor, logUiError, needsConfirmation,
  sendCommand, setDeviceMode, type DeviceChoice, type SecretaryBracketEdit, type SecretaryDivision,
} from "../api";
import { isTauri } from "@tauri-apps/api/core";
import type { UpcomingCategory } from "../board/BoardParts";
import { useOperatorView } from "../lib/useView";
import { CallSheetButton } from "../print/CallSheet";
import { PrintBracketButton } from "../print/PrintBracket";
import type { BoardView, BoutKey, BracketCell, DivisionRow, MatCommand, OperatorView, Side } from "../lib/view";
import { Banner, DeviceLine } from "./Banner";
import { AttendanceContext, AttendanceControl, useMatAttendance } from "./Attendance";
import { BoutJournal } from "./BoutJournal";
import { BoutPanel, boutInProgress, type Commands, type Notice } from "./BoutPanel";
import { BracketEditor } from "../secretary/BracketEditor";
import { Bracket, EntrantCard, keyOf, stageOfRound, useStageText } from "./Bracket";
import { ContextActions } from "./ContextActions";
import { Dialog } from "./Dialog";
import { HostCategoryAssignments } from "./HostCategoryAssignments";
import { ClockControls, EmulatorPanel } from "./EmulatorPanel";
import { EDIT_REFUSALS, ManualPanel } from "./ManualPanel";
import { MiniBoard, type BoardHealth } from "./MiniBoard";
import { PhoneRemotesPanel } from "./PhoneRemotesPanel";
import { ScoredPanel } from "./ScoredPanel";
import { TeamMatchPanel } from "./TeamMatchPanel";
import { TulPicker } from "./TulPicker";
import { useHotkeys } from "./useHotkeys";
import "./operator.css";

type Send = (cmd: MatCommand) => Promise<void>;
type BracketTarget = { number: number; side?: Side };
type MenuTarget = { anchor: HTMLElement; x: number; y: number };

/** Where a command's answer is told: over the bracket, or in the bout's panel. */
type Where = "bracket" | "bout" | "handsets";

/** Errors told in their own words in the bout's panel; `JournalBehind` is a warning, not a refusal. */
const TOLD: string[] = [
  "JournalBehind",
  "JournalNotWriting",
  "BoardNotCleared",
  "BoutRunning",
  "JudgeScoreChanged",
  "JudgeSourceLocked",
  "SetupRetryUnavailable",
  "PanelResumeUnavailable",
  "NothingToConfirm",
  "AssignedElsewhere",
  "WinnerDisplayUnavailable",
  "RuleTimer",
  "NoAnswer",
  "CommandFault",
  "Restarting",
  ...EDIT_REFUSALS,
];

/**
 * After a dialog closes, clicks are ignored this long: the second click of a double click on a
 * dialog's button must not land on the bracket underneath.
 */
export const AFTER_DIALOG_MS = 400;

const PANE_SIZES_KEY = "champtkd.opPaneSizes";
const PANE_BOUNDS = {
  left: [170, 460],
  right: [280, 620],
  board: [140, 460],
} as const;

type PaneKey = keyof typeof PANE_BOUNDS;
interface PaneSizes {
  left: number | null;
  right: number | null;
  board: number | null;
}

const DEFAULT_PANE_SIZES: PaneSizes = { left: null, right: null, board: null };

function clampPane(key: PaneKey, value: number): number {
  const [min, max] = PANE_BOUNDS[key];
  return Math.round(Math.min(max, Math.max(min, value)));
}

function visiblePaneSize(container: HTMLElement | null, which: PaneKey, saved: PaneSizes) {
  const selector = which === "left" ? ".op-divisions" : which === "right" ? ".op-right" : ".op-mini-board";
  const rect = container?.querySelector<HTMLElement>(selector)?.getBoundingClientRect();
  const visible = which === "board" ? rect?.height : rect?.width;
  return visible || saved[which] || (which === "right" ? 380 : 220);
}

function loadPaneSizes(): PaneSizes {
  try {
    const raw = window.localStorage.getItem(PANE_SIZES_KEY);
    if (!raw) return DEFAULT_PANE_SIZES;
    const parsed = JSON.parse(raw) as Partial<Record<PaneKey, unknown>>;
    const read = (key: PaneKey): number | null =>
      typeof parsed[key] === "number" && Number.isFinite(parsed[key]) ? clampPane(key, parsed[key]) : null;
    return { left: read("left"), right: read("right"), board: read("board") };
  } catch {
    return DEFAULT_PANE_SIZES;
  }
}

function savePaneSizes(sizes: PaneSizes) {
  try {
    if (sizes.left === null && sizes.right === null && sizes.board === null) {
      window.localStorage.removeItem(PANE_SIZES_KEY);
    } else {
      window.localStorage.setItem(PANE_SIZES_KEY, JSON.stringify(sizes));
    }
  } catch {
    // Ignore storage errors in restricted environments.
  }
}

/** What the window puts on the operator's screen, which covers it: notices on top, a bottom line. */
export interface ScreenFrame {
  /** The shell's word about the mat itself, over the banner. */
  notices?: ReactNode;
  /** The language switch and the version. */
  footer?: ReactNode;
}

/** The operator's screen: the mat's view, kept up to date, and its commands. */
export default function OperatorScreen({ notices, footer }: ScreenFrame) {
  const { t } = useTranslation();
  const { view, error } = useOperatorView();
  if (!view) {
    return (
      <div className="op-screen">
        <div className="op-notices">{notices}</div>
        <div className="op-no-view" role={error ? "alert" : "status"}>{error ? t("operator.noView") : t("home.loadingMat")}</div>
        <div className="op-footer">{footer}</div>
      </div>
    );
  }
  return (
    <OperatorPanels
      view={view}
      send={sendCommand}
      onSwitchDevice={(choice) => setDeviceMode(choice)}
      notices={notices}
      footer={footer}
    />
  );
}

/**
 * Left, the mat's categories; centre, the selected one's bracket; right, the small board and
 * the bout's actions. A command the mat refuses until confirmed is asked about in plain words,
 * then sent again with the confirmation. One command at a time: clicks while one is on its way
 * do nothing.
 */
function upcomingCategoryOf(divisions: DivisionRow[]): UpcomingCategory | null {
  const onBoardIdx = divisions.findIndex((d) => d.onBoard);
  const activeIdx = onBoardIdx >= 0 ? onBoardIdx : divisions.findIndex((d) => d.selected);
  if (activeIdx < 0) return null;
  const active = divisions[activeIdx];
  const remaining = Math.max(0, active.bouts - active.played);
  if (remaining === 0 || remaining > 4) return null;
  const next = divisions.slice(activeIdx + 1).find((d) => d.state !== "Finished" && d.bouts > d.played);
  return next ? { category: next.label, remaining } : null;
}

function shortBoardName(full: string): string {
  const parts = full.trim().split(/\s+/);
  return parts[0] ?? "";
}

function duelStickyScore(board: BoardView | null | undefined): {
  redName: string;
  redScore: string;
  blueScore: string;
  blueName: string;
  time: string | null;
} | null {
  if (!board || !("red" in board) || !("blue" in board)) return null;
  let redScore: string;
  let blueScore: string;
  if ("votes" in board && board.votes) {
    redScore = String(board.votes.red);
    blueScore = String(board.votes.blue);
  } else if ("tally" in board) {
    redScore = String(board.tally.red);
    blueScore = String(board.tally.blue);
  } else if (board.red.total !== null && board.blue.total !== null) {
    const isTenths = board.screen === "tul" || board.screen === "traditional";
    redScore = isTenths ? (board.red.total / 10).toFixed(1) : String(board.red.total);
    blueScore = isTenths ? (board.blue.total / 10).toFixed(1) : String(board.blue.total);
  } else {
    let redLeads = 0;
    let blueLeads = 0;
    const len = Math.min(board.red.cells.length, board.blue.cells.length);
    for (let i = 0; i < len; i += 1) {
      const r = board.red.cells[i];
      const b = board.blue.cells[i];
      if (r === null && b === null) continue;
      if ((r ?? -Infinity) > (b ?? -Infinity)) redLeads += 1;
      else if ((b ?? -Infinity) > (r ?? -Infinity)) blueLeads += 1;
    }
    redScore = String(redLeads);
    blueScore = String(blueLeads);
  }
  const time = "time" in board && typeof board.time === "string" ? board.time : null;
  return {
    redName: shortBoardName(board.red.name),
    redScore,
    blueScore,
    blueName: shortBoardName(board.blue.name),
    time,
  };
}

export function OperatorPanels({
  view,
  send,
  onSwitchDevice,
  notices,
  footer,
}: {
  view: OperatorView;
  send: Send;
  onSwitchDevice?: (choice: DeviceChoice) => Promise<void>;
} & ScreenFrame) {
  const { t } = useTranslation();
  const stageText = useStageText();
  const bracketHintId = useId();
  const [boardHealth, setBoardHealth] = useState<BoardHealth | null>(null);
  const upcoming = upcomingCategoryOf(view.divisions);
  const upcomingCategory = upcoming?.category ?? null;
  const upcomingRemaining = upcoming?.remaining ?? null;

  useEffect(() => {
    try {
      if (upcomingCategory !== null && upcomingRemaining !== null) {
        window.localStorage.setItem(
          "champtkd.upcoming",
          JSON.stringify({ category: upcomingCategory, remaining: upcomingRemaining }),
        );
      } else {
        window.localStorage.removeItem("champtkd.upcoming");
      }
    } catch {
      // Storage may be unavailable in restricted contexts.
    }
  }, [upcomingCategory, upcomingRemaining]);

  useEffect(() => () => {
    try { window.localStorage.removeItem("champtkd.upcoming"); } catch { /* ignore */ }
  }, []);

  useEffect(() => {
    if (typeof isTauri !== "function" || !isTauri()) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      try {
        const eq = await getEquipmentStatus();
        if (!active) return;
        if (eq.boardOn) {
          setBoardHealth({ tone: "ok", text: t("operator.board.healthOk", { monitor: eq.boardOn }) });
        } else if (eq.previewOn) {
          setBoardHealth({ tone: "ok", text: t("operator.board.healthWindow") });
        } else if (eq.boardMonitor && !eq.monitors.some((m) => m.name === eq.boardMonitor)) {
          setBoardHealth({ tone: "alert", text: t("operator.board.healthMissing") });
        } else {
          setBoardHealth({ tone: "warn", text: t("operator.board.healthHidden") });
        }
      } catch {
        // Equipment status is optional telemetry; do not disrupt the mat.
      }
      if (active) timer = setTimeout(() => void poll(), 10_000);
    };
    void poll();
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [t]);
  const [asking, setAsking] = useState<MatCommand | null>(null);
  /** The played bout whose details are open; looked up in each new view by its key. */
  const [detailsKey, setDetailsKey] = useState<BoutKey | null>(null);
  const [confirmReopen, setConfirmReopen] = useState(false);
  /** The played bout whose protocol is open over its details. */
  const [journalKey, setJournalKey] = useState<BoutKey | null>(null);
  const [phonesOpen, setPhonesOpen] = useState(false);
  const [miniBoardHidden, setMiniBoardHidden] = useState(false);
  const [notice, setNotice] = useState<(Notice & { where: Where }) | null>(null);
  const [busy, setBusy] = useState(false);
  const [editor, setEditor] = useState<{
    division: number;
    initialTarget?: BracketTarget;
    category?: SecretaryDivision;
    error?: unknown;
  } | null>(null);
  const [context, setContext] = useState<{ division: number; key: string; target: MenuTarget; side?: Side } | null>(null);
  const [paneSizes, setPaneSizes] = useState<PaneSizes>(loadPaneSizes);
  const [activeResizer, setActiveResizer] = useState<PaneKey | null>(null);
  const columnsRef = useRef<HTMLDivElement>(null);
  const paneSizesRef = useRef<PaneSizes>(paneSizes);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  useEffect(() => {
    paneSizesRef.current = paneSizes;
  }, [paneSizes]);
  useEffect(() => () => {
    dragCleanupRef.current?.();
  }, []);
  const boutTools = useRef<HTMLElement>(null);
  const inFlight = useRef(false);
  const dialogClosedAt = useRef(-Infinity);
  const confirmedAt = useRef(-Infinity);

  const resetPaneSizes = useCallback(() => {
    setPaneSizes(DEFAULT_PANE_SIZES);
    savePaneSizes(DEFAULT_PANE_SIZES);
  }, []);

  const startResize = useCallback((which: PaneKey, event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    dragCleanupRef.current?.();
    const startSize = visiblePaneSize(columnsRef.current, which, paneSizesRef.current);
    const startCoord = which === "board" ? event.clientY : event.clientX;
    setActiveResizer(which);

    const onMove = (move: PointerEvent) => {
      const delta = (which === "board" ? move.clientY : move.clientX) - startCoord;
      const raw = which === "right" ? startSize - delta : startSize + delta;
      const next = { ...paneSizesRef.current, [which]: clampPane(which, raw) };
      paneSizesRef.current = next;
      setPaneSizes(next);
    };
    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onStop);
      window.removeEventListener("pointercancel", onStop);
      dragCleanupRef.current = null;
    };
    const onStop = () => {
      cleanup();
      setActiveResizer(null);
      savePaneSizes(paneSizesRef.current);
    };
    dragCleanupRef.current = cleanup;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onStop);
    window.addEventListener("pointercancel", onStop);
  }, []);

  const stepResize = useCallback((which: PaneKey, event: ReactKeyboardEvent<HTMLDivElement>) => {
    const step = event.shiftKey ? 40 : 16;
    const [min, max] = PANE_BOUNDS[which];
    const current = visiblePaneSize(columnsRef.current, which, paneSizesRef.current);
    let nextValue: number | null = null;
    if (which === "board") {
      if (event.key === "ArrowDown") nextValue = current + step;
      else if (event.key === "ArrowUp") nextValue = current - step;
    } else {
      if (event.key === "ArrowLeft") nextValue = which === "right" ? current + step : current - step;
      else if (event.key === "ArrowRight") nextValue = which === "right" ? current - step : current + step;
    }
    if (event.key === "Home") nextValue = min;
    else if (event.key === "End") nextValue = max;
    if (nextValue === null) return;
    event.preventDefault();
    const next = { ...paneSizesRef.current, [which]: clampPane(which, nextValue) };
    paneSizesRef.current = next;
    setPaneSizes(next);
    savePaneSizes(next);
  }, []);

  const hasCustomPanes = paneSizes.left !== null || paneSizes.right !== null || paneSizes.board !== null;
  const columnsStyle: CSSProperties = {
    ...(paneSizes.left !== null ? { "--op-left-w": `${paneSizes.left}px` } : {}),
    ...(paneSizes.right !== null ? { "--op-right-w": `${paneSizes.right}px` } : {}),
    // Keep clock controls reachable after moving a large layout to a smaller window.
    ...(paneSizes.board !== null ? { "--op-board-h": `min(${paneSizes.board}px, max(50%, 100% - 15rem))` } : {}),
  } as CSSProperties;

  /** Clicks right after a dialog closed, or while a command is on its way, are dropped. */
  const ready = useCallback(
    () => !inFlight.current && performance.now() - dialogClosedAt.current >= AFTER_DIALOG_MS,
    [],
  );
  const closeDialog = useCallback(() => {
    dialogClosedAt.current = performance.now();
    setAsking(null);
    setDetailsKey(null);
    setConfirmReopen(false);
    setJournalKey(null);
  }, []);

  const run = useCallback(
    async (cmd: MatCommand, confirmed?: MatCommand, where: Where = "bracket") => {
      if (inFlight.current) return false;
      if (cmd === "ShowOnBoard" && performance.now() - confirmedAt.current < AFTER_DIALOG_MS) return false;
      inFlight.current = true;
      setBusy(true);
      setNotice(null);
      try {
        await send(cmd);
        if (typeof cmd === "object" && "ConfirmResult" in cmd) {
          confirmedAt.current = performance.now();
        }
        return true;
      } catch (e) {
        if (confirmed && needsConfirmation(e)) {
          setAsking(confirmed);
          return false;
        }
        // The result is saved and the next bout selected: only its journal is behind.
        if (isCommandError(e) && e.kind === "JournalBehind") {
          setNotice({ where, tone: "warning", text: t("operator.bout.notice.JournalBehind") });
          return true;
        }
        console.error("The mat refused a command", e);
        logUiError(`The mat refused ${JSON.stringify(cmd)}: ${isCommandError(e) ? `${e.kind}: ${e.message}` : String(e)}`);
        const kind = isCommandError(e) && TOLD.includes(e.kind) ? e.kind : null;
        setNotice({ where, tone: "error", text: kind ? t(`operator.bout.notice.${kind}`) : t("operator.failed") });
        return false;
      } finally {
        inFlight.current = false;
        setBusy(false);
      }
    },
    [send, t],
  );
  const commands: Commands = {
    run: (cmd, confirmed) => run(cmd, confirmed, "bout"),
    busy,
    ready,
    dialogClosed: () => {
      dialogClosedAt.current = performance.now();
    },
  };

  const division = view.selectedDivision;
  const row = view.divisions.find((d) => d.id === division?.id);
  const bout = view.bout;
  const handsets = view.device.kind !== "Hardware";
  const handsetBoard = bout?.onBoard && "red" in bout.board ? bout.board : null;
  const inProgress = boutInProgress(bout);
  const bracket = division?.bracket ?? null;
  const scored = division?.scored ?? null;
  const clockOnScreen = handsets && handsetBoard !== null && !scored;
  const stickyScore = miniBoardHidden && !scored ? duelStickyScore(bout?.board) : null;
  const openBracket = (initialTarget?: BracketTarget) => {
    if (inProgress || !bracket || !division || !ready() || editor) return;
    const request = { division: division.id, initialTarget };
    setEditor(request);
    void loadMatBracketEditor(request.division).then(
      (category) => setEditor((current) => current === request ? { ...request, category } : current),
      (error: unknown) => setEditor((current) => current === request ? { ...request, error } : current),
    );
  };
  const runPhoneCommand = useCallback(
    async (label: string, work: () => Promise<void>) => {
      if (inFlight.current || !ready()) return;
      inFlight.current = true;
      setBusy(true);
      try {
        await work();
      } catch (e) {
        if (isCommandError(e) && e.kind === "JournalBehind") {
          setNotice({ where: "bout", tone: "warning", text: t("operator.bout.notice.JournalBehind") });
          return;
        }
        console.error(label, e);
        logUiError(`${label}: ${isCommandError(e) ? `${e.kind}: ${e.message}` : String(e)}`);
        const kind = isCommandError(e) && TOLD.includes(e.kind) ? e.kind : null;
        throw Object.assign(new Error(kind ? t(`operator.bout.notice.${kind}`) : t("operator.failed")), { cause: e });
      } finally {
        inFlight.current = false;
        setBusy(false);
      }
    },
    [ready, t],
  );
  const switchDevice = useCallback(
    (choice: "Hardware" | "Manual") => {
      if (!onSwitchDevice || inFlight.current || !ready()) return;
      inFlight.current = true;
      setBusy(true);
      setNotice(null);
      void onSwitchDevice(choice)
        .catch((e: unknown) => {
          console.error("Failed to switch judging device", e);
          logUiError(`Failed to switch judging device to ${choice}: ${isCommandError(e) ? `${e.kind}: ${e.message}` : String(e)}`);
          const kind = isCommandError(e) && TOLD.includes(e.kind) ? e.kind : null;
          setNotice({ where: "bout", tone: "error", text: kind ? t(`operator.bout.notice.${kind}`) : t("operator.failed") });
        })
        .finally(() => {
          inFlight.current = false;
          setBusy(false);
        });
    },
    [onSwitchDevice, ready, t],
  );

  useHotkeys({
    F4: () => openBracket(),
    Space: handsets && handsetBoard && !scored
      ? () => {
          if (!ready()) return;
          const isRunning =
            ("paused" in handsetBoard && !handsetBoard.paused && !handsetBoard.inBreak && inProgress) ||
            (handsetBoard.screen === "traditional" && handsetBoard.stage === "running");
          void commands.run({ Press: { Timekeeper: isRunning ? "Pause" : "Start" } });
        }
      : undefined,
  });

  const closeEditor = () => {
    if (inFlight.current) return;
    dialogClosedAt.current = performance.now();
    setEditor(null);
  };

  const applyBracketEdit = async (edit: SecretaryBracketEdit) => {
    if (!editor?.category || !ready() || bout?.onBoard) return;
    inFlight.current = true;
    setBusy(true);
    try {
      const category = await editMatBracket(editor.division, edit);
      setEditor({ ...editor, category, error: undefined });
    } catch (error) {
      setEditor({ ...editor, error });
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const pickDivision = (r: DivisionRow) => {
    if (r.selected || !ready()) return;
    void run(
      { SelectDivision: { division: r.id, confirmed: false } },
      { SelectDivision: { division: r.id, confirmed: true } },
    );
  };
  // Stable while the division is the same: the bracket is drawn again only when it changes.
  const divisionId = division?.id ?? null;
  const attendance = useMatAttendance(bracket ? divisionId : null);
  const pickBout = useCallback(
    (cell: BracketCell) => {
      if (divisionId === null || !ready()) return;
      void run(
        { SelectBout: { division: divisionId, key: cell.key, confirmed: false } },
        { SelectBout: { division: divisionId, key: cell.key, confirmed: true } },
      );
    },
    [divisionId, ready, run],
  );
  const openDetails = useCallback(
    (cell: BracketCell) => {
      if (ready()) {
        setConfirmReopen(false);
        setDetailsKey(cell.key);
      }
    },
    [ready],
  );

  const requestContext = useCallback((cell: BracketCell, target: MenuTarget, side?: Side) => {
    if (divisionId !== null && ready()) setContext({ division: divisionId, key: keyOf(cell), target, side });
  }, [divisionId, ready]);
  const closeContext = useCallback(() => setContext(null), []);

  const cells = bracket ? [...bracket.rounds.flat(), ...(bracket.thirdPlace ? [bracket.thirdPlace] : [])] : [];
  const contextCell = context?.division === divisionId ? cells.find((cell) => keyOf(cell) === context?.key) : undefined;
  const played = contextCell?.state === "played";
  const editablePair = contextCell && !bout?.onBoard && contextCell.key !== "ThirdPlace"
    && contextCell.number !== null && ["ready", "selected"].includes(contextCell.state);
  const contextActions = [
    ...(played && !inProgress && !contextCell.red?.team && !contextCell.blue?.team ? [{
      label: t("operator.context.replay"), run: () => {
        if (!ready()) return;
        setDetailsKey(contextCell.key);
        setConfirmReopen(true);
      },
    }] : []),
    ...(played ? [
      { label: t("operator.context.result"), run: () => openDetails(contextCell) },
      { label: t("operator.context.protocol"), run: () => {
        if (ready()) setJournalKey(contextCell.key);
      } },
    ] : []),
    ...(contextCell?.state === "ready" ? [{
      label: t("operator.context.chooseBout"), run: () => pickBout(contextCell),
    }] : []),
    ...(contextCell?.state === "selected" || contextCell?.state === "onBoard" ? [{
      label: t("operator.context.controls"), run: () => boutTools.current?.focus(),
    }] : []),
    ...(editablePair && contextCell.number !== null ? [{
      label: t(context?.side ? "operator.context.moveAthlete" : "operator.context.editPair"),
      run: () => openBracket({ number: contextCell.number!, side: context?.side }),
    }] : []),
  ];
  const contextPerson = context?.side === "Red" ? contextCell?.red : context?.side === "Blue" ? contextCell?.blue : null;
  const contextLabel = contextPerson?.name ?? (contextCell?.number != null
    ? t("operator.bracket.bout", { number: contextCell.number })
    : t("operator.context.menu"));
  // The details follow the view: a result undone elsewhere closes them.
  const details = detailsKey
    ? (cells.find((c) => keyOf(c) === JSON.stringify(detailsKey) && c.state === "played") ?? null)
    : null;
  const entrants = bracket
    ? (bracket.rounds[0]?.reduce((n, c) => n + (c.red ? 1 : 0) + (c.blue ? 1 : 0), 0) ?? 0)
    : 0;
  const stageOf = (cell: BracketCell) => {
    if (!bracket) return "";
    if (bracket.thirdPlace && keyOf(bracket.thirdPlace) === keyOf(cell)) return stageText({ kind: "thirdPlace" });
    const r = bracket.rounds.findIndex((round) => round.some((c) => keyOf(c) === keyOf(cell)));
    return stageText(cell.position?.stage ?? stageOfRound(r, bracket.rounds.length));
  };
  const printTools = (
    <div className="op-print-group">
      <CallSheetButton />
      {division && bracket && <PrintBracketButton label={division.label} bracket={bracket} />}
      {/* The check takes the box and the board: not while a bout runs. */}
      {inProgress ? (
        <a className="op-equipment-link" aria-disabled="true" title={t("operator.equipmentBetweenBouts")}>
          {t("route.equipment")}
        </a>
      ) : (
        <a className="op-equipment-link" href="#/equipment">
          {t("route.equipment")}
        </a>
      )}
      {hasCustomPanes && (
        <button type="button" className="op-equipment-link" onClick={resetPaneSizes}>
          {t("operator.layout.resetPanes")}
        </button>
      )}
    </div>
  );

  const failure = notice?.where === "bracket" && (
    <div className="op-failed" role="alert">
      {notice.text}
    </div>
  );

  return (
    <div
      className="op-screen"
      onKeyDownCapture={(e) => {
        if (e.repeat && (e.key === "Enter" || e.key === " ") && e.target instanceof Element && e.target.closest("button")) {
          e.preventDefault();
        }
      }}
    >
      <div className="op-notices">{notices}</div>
      {view.banner && (
        <Banner
          banner={view.banner}
          resultsBehind={view.resultsBehind}
          busy={busy}
          panelResume={view.panelResume}
          onResumePanel={attempt => {
            if (ready()) void run({ ResumePanel: { attempt } }, undefined, "bout");
          }}
          onTakeOver={() => {
            if (ready()) void run("TakeOverManually", undefined, "bout");
          }}
        />
      )}
      <div className="op-columns" ref={columnsRef} style={columnsStyle}>
        <HostCategoryAssignments rows={view.divisions} onPick={pickDivision} />

        <div
          role="separator"
          aria-orientation="vertical"
          aria-label={t("operator.layout.resizeHint")}
          aria-valuemin={PANE_BOUNDS.left[0]}
          aria-valuemax={PANE_BOUNDS.left[1]}
          aria-valuenow={paneSizes.left ?? undefined}
          title={t("operator.layout.resizeHint")}
          tabIndex={0}
          className={`op-resizer-x${activeResizer === "left" ? " op-resizer-active" : ""}`}
          data-testid="resizer-left"
          onPointerDown={(event) => startResize("left", event)}
          onKeyDown={(event) => stepResize("left", event)}
          onDoubleClick={resetPaneSizes}
        />

        <section className="op-panel op-centre">
          {/* Printing: the call sheet of the mat's queue, and the selected category's bracket. */}
          <div className="pr-tools">
            <button
              type="button"
              className="op-equipment-link"
              onClick={() => setPhonesOpen(true)}
            >
              {view.hybridJudges?.some((s) => s === "Phone")
                ? t("phones.openButtonCount", {
                    count: view.hybridJudges.filter((s) => s === "Phone").length,
                  })
                : t("phones.openButton")}
            </button>
            {(!inProgress || scored) && <details className="op-match-tools">
              <summary className="op-equipment-link">{t("operator.layout.printTools")}</summary>
              {printTools}
            </details>}
          </div>
          {division ? (
            <>
              <div className="op-centre-head">
                <h1 className="op-centre-title" data-testid="bracket-title">
                  {division.label}
                </h1>
                {row && bracket && (
                  <div className="op-centre-sub" data-testid="bracket-sub">
                    {t("operator.bracket.sub", { entrants, played: row.played, bouts: row.bouts })}
                  </div>
                )}
                {bracket && <AttendanceControl key={division.id} source={attendance} label={division.label}
                  onClose={() => { dialogClosedAt.current = performance.now(); }} />}
                {bracket && (
                  <button
                    type="button"
                    className="op-button op-open-bracket"
                    disabled={inProgress}
                    title={inProgress ? t("operator.openBracketLocked") : undefined}
                    onClick={() => openBracket()}
                  >
                    {t("operator.openBracket")}
                    <span className="op-key">F4</span>
                  </button>
                )}
              </div>
              {failure}
              {bracket ? (
                <>
                  <div className="op-hint" id={bracketHintId}>{t("operator.bracket.hint")}</div>
                  <AttendanceContext.Provider value={attendance.view}>
                    <Bracket bracket={bracket} onSelect={pickBout} onOpen={openDetails} busy={busy} onContext={requestContext}
                      scrollHintId={bracketHintId} />
                  </AttendanceContext.Provider>
                </>
              ) : scored ? (
                <ScoredPanel
                  key={division.id}
                  scored={scored}
                  division={division.id}
                  label={division.label}
                  commands={{ ...commands, run }}
                />
              ) : (
                <div className="op-empty">{t("operator.bracket.noBracket")}</div>
              )}
              {view.teamMatch && bout && (
                <TeamMatchPanel
                  key={JSON.stringify([bout.division, bout.key])}
                  match={view.teamMatch}
                  onBoard={bout.onBoard}
                  commands={commands}
                />
              )}
            </>
          ) : (
            <>
              {failure}
              <div className="op-empty">{t("operator.bracket.choose")}</div>
            </>
          )}
        </section>

        <div
          role="separator"
          aria-orientation="vertical"
          aria-label={t("operator.layout.resizeHint")}
          aria-valuemin={PANE_BOUNDS.right[0]}
          aria-valuemax={PANE_BOUNDS.right[1]}
          aria-valuenow={paneSizes.right ?? undefined}
          title={t("operator.layout.resizeHint")}
          tabIndex={0}
          className={`op-resizer-x${activeResizer === "right" ? " op-resizer-active" : ""}`}
          data-testid="resizer-right"
          onPointerDown={(event) => startResize("right", event)}
          onKeyDown={(event) => stepResize("right", event)}
          onDoubleClick={resetPaneSizes}
        />

        <aside
          ref={boutTools}
          tabIndex={-1}
          className={`op-panel op-right${handsets && !scored ? " op-right-with-handsets" : ""}`}
          onScroll={(event) => {
            const pane = event.currentTarget;
            const mini = pane.querySelector<HTMLElement>(".op-mini-board");
            if (!mini) {
              setMiniBoardHidden(false);
              return;
            }
            const hidden = mini.getBoundingClientRect().top < pane.getBoundingClientRect().top + 4;
            setMiniBoardHidden((prev) => (prev === hidden ? prev : hidden));
          }}
          onFocusCapture={(event) => {
            const container = event.currentTarget;
            const target = event.target;
            if (!(target instanceof HTMLElement) || target === container) return;
            if (target.closest(".op-right-sticky, .op-clock-controls")) return;
            const sticky = container.querySelector<HTMLElement>(":scope > .op-right-sticky, :scope > .op-clock-controls");
            const containerRect = container.getBoundingClientRect();
            const targetRect = target.getBoundingClientRect();
            const topEdge = sticky
              ? Math.max(containerRect.top, sticky.getBoundingClientRect().bottom) + 4
              : containerRect.top + 4;
            if (targetRect.top < topEdge) {
              container.scrollTop -= topEdge - targetRect.top;
            } else if (targetRect.bottom > containerRect.bottom - 4) {
              container.scrollTop += targetRect.bottom - (containerRect.bottom - 4);
            }
          }}
        >
          {!scored?.powerMeter && (
            <DeviceLine
              device={view.device}
              onSwitchDevice={onSwitchDevice ? switchDevice : undefined}
              switchDisabled={busy || inProgress}
            />
          )}
          {handsets && scored?.powerMeter && (
            <div className="op-handset-mode" role="status" data-device={view.device.kind}>
              {t(`operator.handsets.mode.${view.device.kind}`)}
            </div>
          )}
          <MiniBoard
            board={scored ? {
              screen: "leaders",
              header: { mat: null, category: division?.label ?? "", position: null },
              rows: scored.rows,
            } : bout?.board ?? null}
            health={boardHealth}
            upcoming={upcoming}
          />
          <div
            role="separator"
            aria-orientation="horizontal"
            aria-label={t("operator.layout.resizeHint")}
            aria-valuemin={PANE_BOUNDS.board[0]}
            aria-valuemax={PANE_BOUNDS.board[1]}
            aria-valuenow={paneSizes.board ?? undefined}
            title={t("operator.layout.resizeHint")}
            tabIndex={0}
            className={`op-resizer-y${activeResizer === "board" ? " op-resizer-active" : ""}`}
            data-testid="resizer-board"
            onPointerDown={(event) => startResize("board", event)}
            onKeyDown={(event) => stepResize("board", event)}
            onDoubleClick={resetPaneSizes}
          />
          <OperatorAttempt.Provider value={JSON.stringify([view.resultRevision, bout?.division, bout?.key, bout?.onBoard])}>
          {(stickyScore || clockOnScreen) && (
            <div className="op-right-sticky">
              {stickyScore && (
                <div className="op-sticky-score" role="status" aria-label={t("operator.board.preview")}>
                  <span className="op-sticky-name op-sticky-red">{stickyScore.redName}</span>
                  <span className="op-sticky-nums">
                    <span>{stickyScore.redScore}</span>
                    {stickyScore.time && <span className="op-sticky-time">{stickyScore.time}</span>}
                    <span>{stickyScore.blueScore}</span>
                  </span>
                  <span className="op-sticky-name op-sticky-blue">{stickyScore.blueName}</span>
                </div>
              )}
              {clockOnScreen && <ClockControls commands={commands} />}
            </div>
          )}
          {view.winnerDisplay !== undefined && (
            <button type="button" className="op-button op-winner-display" disabled={busy} onClick={() => {
              if (ready()) void commands.run({ SetWinnerDisplay: { visible: !view.winnerDisplay } });
            }}>
              {t(view.winnerDisplay ? "operator.bout.hideWinner" : "operator.bout.showWinner")}
            </button>
          )}
          {!scored && (
            <>
              {!!view.tulPicker?.length && bout && (
                <TulPicker key={JSON.stringify([bout.division, bout.key])} picks={view.tulPicker} commands={commands} />
              )}
              {view.tulCapture && bout && (
                <section aria-label={t("operator.tul.capture")}>
                  <p role="status">{t("operator.tul.captureProgress", view.tulCapture)}</p>
                  <button type="button" className="op-button" disabled={busy || !view.tulCapture.canCapture}
                    onClick={() => void commands.run("CaptureTul")}>
                    {t("operator.tul.capture")}
                  </button>
                </section>
              )}
              <BoutPanel view={view} commands={commands} clockOnScreen={clockOnScreen}
                printTools={inProgress ? printTools : null} notice={notice?.where === "bout" ? notice : null} />
              {view.device.kind === "Emulator" && <EmulatorPanel board={handsetBoard} commands={commands} />}
              {view.device.kind === "Manual" && (
                <ManualPanel
                  boardKey={JSON.stringify([bout?.division, bout?.key, handsetBoard?.screen])}
                  board={handsetBoard}
                  commands={{ ...commands, run: (cmd) => run(cmd, undefined, "handsets") }}
                  notice={notice?.where === "handsets" ? notice : null}
                />
              )}
            </>
          )}
          </OperatorAttempt.Provider>
        </aside>
      </div>
      <div className="op-footer">{footer}</div>

      {phonesOpen && (
        <Dialog
          title={t("phones.title")}
          onClose={() => {
            dialogClosedAt.current = performance.now();
            setPhonesOpen(false);
          }}
          actions={[
            {
              label: t("operator.details.close"),
              onClick: () => {
                dialogClosedAt.current = performance.now();
                setPhonesOpen(false);
              },
            },
          ]}
        >
          <PhoneRemotesPanel
            deviceKind={view.device.kind}
            hybridJudges={view.hybridJudges}
            sourceChanges={view.sourceChanges}
            onConfirmSource={(change) =>
              runPhoneCommand("The mat refused ConfirmJudgeSource", () => send({ ConfirmJudgeSource: change }))
            }
            onSetJudgeSource={(judge, source) =>
              runPhoneCommand("The mat refused SetJudgeSource", () => send({ SetJudgeSource: { judge, source } }))
            }
            onClearHybrid={() =>
              runPhoneCommand("The mat refused ClearHybridOverrides", () => send("ClearHybridOverrides"))
            }
            onSwitchToSoftware={
              onSwitchDevice
                ? () => runPhoneCommand("Failed to switch judging device to Manual", () => onSwitchDevice("Manual"))
                : undefined
            }
            switchDisabled={inProgress || busy}
          />
        </Dialog>
      )}

      {context && contextCell && !editor && !details && !asking && (
        <ContextActions target={context.target} label={contextLabel} actions={contextActions}
          emptyLabel={t("operator.context.noActions")} onClose={closeContext} />
      )}

      {editor && division?.id === editor.division && bracket && (
        <Dialog
          title={division.label}
          onClose={closeEditor}
          actions={[{ label: t("operator.details.close"), disabled: busy, onClick: closeEditor }]}
          wide
        >
          {editor.error != null && (
            <p role="alert">
              {typeof editor.error === "string" ? t(editor.error, { defaultValue: t("operator.failed") }) : t("operator.failed")}
            </p>
          )}
          {editor.category ? (
            <BracketEditor group={editor.category} initialTarget={editor.initialTarget}
              busy={busy || Boolean(bout?.onBoard)} onApply={applyBracketEdit} />
          ) : editor.error == null ? (
            <p role="status">{t("home.loadingMat")}</p>
          ) : (
            <Bracket bracket={bracket} onSelect={pickBout} onOpen={openDetails} readOnly />
          )}
        </Dialog>
      )}

      {asking && (
        <Dialog
          title={t("operator.leave.title", { number: bout?.number ?? "" })}
          onClose={closeDialog}
          actions={[
            { label: t("operator.leave.stay", { number: bout?.number ?? "" }), onClick: closeDialog, tone: "main" },
            {
              label: t("operator.leave.leave"),
              tone: "danger",
              onClick: () => {
                closeDialog();
                void run(asking);
              },
            },
          ]}
        >
          {t("operator.leave.text", { number: bout?.number ?? "" })}
        </Dialog>
      )}

      {details && !journalKey && (!confirmReopen || inProgress) && (
        <Dialog
          title={t("operator.details.title", { number: details.number ?? "", stage: stageOf(details) })}
          onClose={closeDialog}
          actions={[
            { label: t("operator.details.close"), onClick: closeDialog },
            ...(inProgress
              ? []
              : [
                  {
                    label: t("operator.details.reopen"),
                    // It takes a result back, as the undo does.
                    tone: "danger" as const,
                    onClick: () => {
                      dialogClosedAt.current = performance.now();
                      setConfirmReopen(true);
                    },
                  },
                ]),
            { label: t("print.protocol.button"), onClick: () => setJournalKey(details.key) },
          ]}
        >
          <div className="op-details">
            {details.red && <EntrantCard side="Red" person={details.red} winner={details.winner} full />}
            {details.blue && <EntrantCard side="Blue" person={details.blue} winner={details.winner} full />}
            {details.winner && (
              <div className="op-details-won">
                {t("operator.details.won", {
                  name: (details.winner === "Red" ? details.red : details.blue)?.name ?? "",
                })}
              </div>
            )}
            <div className="op-details-note">
              {inProgress
                ? t("operator.details.notNow", { number: bout?.number ?? "" })
                : t("operator.details.reopenText")}
            </div>
          </div>
        </Dialog>
      )}

      {details && !journalKey && confirmReopen && !inProgress && (
        <Dialog
          title={t("operator.details.confirmReopen")}
          onClose={closeDialog}
          actions={[
            { label: t("operator.details.keepResult"), onClick: closeDialog, tone: "main", hotkey: "Esc" },
            {
              label: t("operator.details.removeResult"),
              tone: "danger",
              onClick: () => {
                if (!ready()) return;
                closeDialog();
                void run({ ReopenBout: { key: details.key, confirmed: true } });
              },
            },
          ]}
        >
          {t("operator.details.removeResultText")}
        </Dialog>
      )}

      {journalKey && division && cells.some((cell) => cell.state === "played" && keyOf(cell) === JSON.stringify(journalKey)) && (
        <BoutJournal division={division.id} boutKey={journalKey} onClose={() => setJournalKey(null)} />
      )}
    </div>
  );
}
