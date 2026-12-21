import { invoke } from "@tauri-apps/api/core";
import { useEffect, useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { loadSecretaryTournament, type SecretaryInput, type SecretarySummary } from "../api";
import type { BoardScreen, BoardSide, BoutPhase, DeviceKind, RoundLine, Side, Votes } from "../lib/view";
import { defaultDayPlan } from "./DayEstimate";
import { computeLiveMatSchedule, tournamentDay } from "./liveEta";
import "./mat-monitor.css";

export interface MatLive {
  division: number | null;
  category: string | null;
  number: number | null;
  onBoard: boolean;
  phase: BoutPhase | null;
  screen: BoardScreen | null;
  time: string | null;
  round: RoundLine | null;
  tulName: string | null;
  red: BoardSide | null;
  blue: BoardSide | null;
  votes: Votes | null;
  winner: Side | null;
  device: DeviceKind;
  link: "Connected" | "PortOpenSilent" | "Searching" | "DriverMissing" | null;
  problem: "JournalFailed" | "DeviceRestarted" | "LinkLost" | "Resumed" | "JournalDamaged" | null;
  resultsBehind: number;
  syncFailed: boolean;
  boardState?: "ok" | "hidden" | "missing" | null;
}

interface MatStatus {
  mat: number;
  local: boolean;
  online: boolean;
  lastSeenMs: number | null;
  live: MatLive | null;
}
interface MatEvent extends Pick<MatLive, "division" | "number" | "phase" | "problem" | "votes" | "winner" | "syncFailed" | "resultsBehind"> {
  atMs: number;
  mat: number;
  kind: "connected" | "disconnected" | "bout" | "offBoard" | "phase" | "score" | "problem" | "recovered" | "result" | "verdict" | "transfer";
  transfer?: { fromMat: number; toMat: number; requestedBy: number };
  link?: MatLive["link"];
  screen?: BoardScreen | null;
  redCells?: (number | null)[] | null;
  blueCells?: (number | null)[] | null;
  redRemarks?: number | null;
  blueRemarks?: number | null;
  redWarnings?: number | null;
  blueWarnings?: number | null;
}
interface LogCollection {
  ready: number[];
  pending: number[];
  failed: number[];
  localError: boolean;
}
interface Overview { mats: MatStatus[]; events: MatEvent[]; journalError: boolean; collection?: LogCollection }
type ExportKind = "json" | "zip" | null;

function CompetitionLogs({ collection, exporting, setExporting }: {
  collection?: LogCollection;
  exporting: ExportKind;
  setExporting: (kind: ExportKind) => void;
}) {
  const { t } = useTranslation();
  const hint = useId();
  // The host keeps receiving logs after a save. Only the export result describes that ZIP.
  const [result, setResult] = useState<LogCollection | "failed" | null>(null);
  async function saveZip() {
    setExporting("zip");
    setResult(null);
    try {
      setResult(await invoke<LogCollection | null>("export_competition_logs"));
    } catch { setResult("failed"); }
    finally { setExporting(null); }
  }
  const matLabel = (mat: number) => t("monitor.logMat", { mat });
  const numbers = (ids: number[]) => ids.map(matLabel).join(", ");
  const incomplete: string[] = [];
  if (result && result !== "failed") {
    if (result.localError) incomplete.push(t("monitor.host"));
    incomplete.push(...[...result.pending, ...result.failed].sort((a, b) => a - b).map(matLabel));
  }
  return <div className="mat-logs">
    <div className="mat-logs-action">
      <button className="secretary-button" type="button" disabled={exporting !== null} aria-describedby={hint}
        onClick={() => void saveZip()}>{t(exporting === "zip" ? "monitor.zipSaving" : "monitor.zip")}</button>
      <p id={hint}>{t("monitor.zipHint")}</p>
    </div>
    {collection && <div className="mat-logs-state">
      {collection.ready.length > 0 && <span>{t("monitor.logsReady", { mats: numbers(collection.ready) })}</span>}
      {collection.pending.length > 0 && <span>{t("monitor.logsPending", { mats: numbers(collection.pending) })}</span>}
      {collection.failed.length > 0 && <span className="mat-alert">{t("monitor.logsFailed", { mats: numbers(collection.failed) })}</span>}
      {collection.localError && <span className="mat-alert">{t("monitor.logsLocalError")}</span>}
    </div>}
    {result === "failed" ? <p role="alert">{t("monitor.zipFailed")}</p> :
      <p role="status" className={incomplete.length ? "mat-alert" : undefined}>
        {result && (incomplete.length ? t("monitor.zipPartial", { sources: incomplete.join(", ") }) : t("monitor.zipSaved"))}
      </p>}
  </div>;
}

function clock(at: number) {
  return new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

function Judges({ live }: { live: MatLive }) {
  const { t } = useTranslation();
  const tul = live.screen === "tul" || live.screen === "traditional";
  const red = live.red;
  const blue = live.blue;
  if (!red || !blue) return null;
  const judges = Array.from({ length: tul ? 5 : 4 }, (_, n) => n);
  return (
    <details className="mat-judges">
      <summary>{t("monitor.judges")}</summary>
      <table>
        <caption>{t("monitor.cards")}</caption>
        <thead><tr>
          <th scope="col">{t("monitor.side")}</th>
          {judges.map((n) => <th scope="col" key={n}>№{n + 1}</th>)}
        </tr></thead>
        <tbody>
          {([red, blue]).map((side, i) => <tr key={i}>
            <th scope="row">{t(i ? "monitor.Blue" : "monitor.Red")}</th>
            {judges.map((n) => {
              const score = side.cells[n];
              return <td key={n}>{score == null ? "—" : tul ? (score / 10).toFixed(1) : score}</td>;
            })}
          </tr>)}
        </tbody>
      </table>
      {!tul && <p>{t("monitor.penalties", {
        red: red.remarks + " / " + red.warnings, blue: blue.remarks + " / " + blue.warnings,
      })}</p>}
    </details>
  );
}

function health(live: MatLive | null) {
  if (live?.problem) return live.problem;
  if (live?.link && live.link !== "Connected") return live.link;
  return null;
}

function Score({ live }: { live: MatLive }) {
  const { t } = useTranslation();
  const tul = live.screen === "tul" || live.screen === "traditional";
  const judges = Array.from({ length: tul ? 5 : 4 }, (_, n) => n);
  const fmt = (v: number | null | undefined) => (v == null ? "—" : tul ? (v / 10).toFixed(1) : String(v));
  return <div className="mat-board-live">
    <p className="mat-status">
      {live.phase && <strong>{t("operator.bout.phase." + live.phase)}</strong>}
      {live.number != null && <span>{t("monitor.bout")} №{live.number}</span>}
      {live.round && <span>{live.round.kind === "FirstTechnical"
        ? t("monitor.firstTechnical")
        : live.round.kind === "Extra" || live.round.index == null
          ? t("monitor.extra")
          : t("monitor.round") + " " + live.round.index + "/" + live.round.count}</span>}
      {live.time && <b>{live.time}</b>}
      {live.tulName && <b>{live.tulName}</b>}
    </p>
    {live.red && live.blue && <>
      <div className="mat-sides">
        <span>{live.red.name}</span>
        {live.votes && <strong aria-label={t("monitor.votes")}>
          {live.votes.red} · {live.votes.draw} · {live.votes.blue}
        </strong>}
        <span>{live.blue.name}</span>
      </div>
      <div className="mat-board-scores" aria-hidden="true">
        <div className="mat-board-col mat-board-red">
          {judges.map((n) => <span key={n}>{fmt(live.red?.cells[n])}</span>)}
        </div>
        <div className="mat-board-col mat-board-mid">
          {judges.map((n) => <span key={n}>№{n + 1}</span>)}
        </div>
        <div className="mat-board-col mat-board-blue">
          {judges.map((n) => <span key={n}>{fmt(live.blue?.cells[n])}</span>)}
        </div>
      </div>
      {!tul && <p className="mat-board-penalties">{t("monitor.penalties", {
        red: live.red.remarks + " / " + live.red.warnings, blue: live.blue.remarks + " / " + live.blue.warnings,
      })}</p>}
      {live.votes && <p className="mat-caption">{t("monitor.votes")}</p>}
      {live.winner && <p className="mat-board-winner" data-side={live.winner}>{t("monitor.onBoard")} · {live.winner === "Red" ? live.red.name : live.blue.name}</p>}
      <Judges live={live} />
    </>}
  </div>;
}

function EventLine({ event, divisionName }: { event: MatEvent; divisionName?: string }) {
  const { t } = useTranslation();
  const place = (mat: number) => t(mat ? "operator.assignment.matNumber" : "operator.assignment.unassigned", { mat });
  const { votes } = event;
  const tul = event.screen === "tul" || event.screen === "traditional";
  const points = (cells: (number | null)[]) => cells.map(v =>
    v == null ? "—" : tul ? (v / 10).toFixed(1) : v).join(" / ");
  return <li>
    <time title={new Date(event.atMs).toLocaleString()}>{clock(event.atMs)}</time>
    <b>{event.mat === 0 ? t("monitor.host") : t("monitor.mat") + " " + event.mat}</b>
    <span>
      {t("monitor.events." + event.kind)}
      {event.transfer && <> · {place(event.transfer.fromMat)} → {place(event.transfer.toMat)}</>}
      {event.division != null && " · " + (divisionName ?? `${t("monitor.division")} #${event.division}`)}
      {event.link && event.link !== "Connected" && " · " + t("monitor." + event.link)}
      {event.resultsBehind > 0 && " · " + t("monitor.pending") + " " + event.resultsBehind}
      {event.number != null && " · №" + event.number}
      {event.phase && " · " + t("operator.bout.phase." + event.phase)}
      {event.problem && " · " + t("monitor." + event.problem)}
      {event.syncFailed && " · " + t("monitor.syncFailed")}
      {votes && " · " + [votes.red, votes.draw, votes.blue].join(" / ")}
      {event.redCells && event.blueCells && <details>
        <summary>{t("monitor.judges")}</summary>
        <div>{t("monitor.Red")} · {points(event.redCells)}</div>
        <div>{t("monitor.Blue")} · {points(event.blueCells)}</div>
        {!tul && event.redRemarks != null && <div>{t("monitor.penalties", {
          red: [event.redRemarks, event.redWarnings].join("/"),
          blue: [event.blueRemarks, event.blueWarnings].join("/"),
        })}</div>}
      </details>}
      {event.winner && " · " + t("monitor.onBoard") + " · " + t("monitor." + event.winner)}
    </span>
  </li>;
}

function fixHintKey(
  issue: string | null,
  syncFailed: boolean,
  offline: boolean,
  boardState?: "ok" | "hidden" | "missing" | null,
): string | null {
  if (offline) return "monitor.fix.offline";
  if (issue && issue !== "Resumed") return `monitor.fix.${issue}`;
  if (boardState === "missing") return "monitor.fix.boardMissing";
  if (boardState === "hidden") return "monitor.fix.boardHidden";
  if (syncFailed) return "monitor.fix.syncFailed";
  return null;
}

type Plan = { input: SecretaryInput; preview: SecretarySummary | null };

export default function MatMonitor({ input, preview }: Plan) {
  const { t } = useTranslation();
  const [data, setData] = useState<Overview | null>(null);
  const [error, setError] = useState("");
  const [plan, setPlan] = useState<Plan>({ input, preview });
  const [planError, setPlanError] = useState(false);
  const [minute, setMinute] = useState(() => Math.floor(Date.now() / 60000));
  const [filter, setFilter] = useState("");
  const [exporting, setExporting] = useState<ExportKind>(null);
  const [notice, setNotice] = useState("");
  useEffect(() => {
    let disposed = false;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      let delay = 1500;
      try {
        const next = await invoke<Overview>("host_mat_monitor");
        if (!next?.mats || !next.events) throw new Error();
        if (!disposed) {
          setData(next);
          setError("");
          setMinute(Math.floor(Date.now() / 60000));
        }
      } catch (reason) {
        if (!disposed) {
          if (reason === "operator.assignment.hostOnly") {
            delay = 5000;
            setError("operator.assignment.hostOnly");
            setData(null);
          } else {
            setError("monitor.unavailable");
          }
        }
      }
      if (!disposed) timer = setTimeout(poll, delay);
    }
    void poll();
    return () => { disposed = true; clearTimeout(timer); };
  }, []);
  // Schedule refresh must never replace unsaved drafts in the parent editor.
  useEffect(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    async function refreshPlan() {
      try {
        const fresh = await loadSecretaryTournament();
        if (!stopped) {
          if (fresh) setPlan(fresh);
          setPlanError(!fresh);
        }
      } catch {
        if (!stopped) setPlanError(true);
      }
      if (!stopped) timer = setTimeout(refreshPlan, 15000);
    }
    void refreshPlan();
    return () => { stopped = true; clearTimeout(timer); };
  }, []);
  const estimates = useMemo(() => {
    const now = new Date(minute * 60000);
    return computeLiveMatSchedule(plan.preview?.divisions ?? [], plan.input.matByDivision,
      plan.input.categoryCodes, plan.input.dayPlan ?? defaultDayPlan, undefined,
      tournamentDay(plan.input.date, now));
  }, [plan, minute]);
  const divisionLabels = useMemo(() => {
    const map = new Map<string, string>();
    for (const div of plan.preview?.divisions ?? []) {
      const code = plan.input.categoryCodes?.[div.id] ?? div.code;
      map.set(div.id, code ? `${code} · ${div.name}` : div.name);
    }
    return map;
  }, [plan]);
  async function saveLog() {
    setExporting("json");
    setNotice("");
    try {
      if (await invoke<boolean>("export_mat_monitor")) setNotice("monitor.saved");
    } catch { setNotice("monitor.failed"); }
    finally { setExporting(null); }
  }
  if (error && !data) return <p role="alert" className="secretary-panel">{t(error)}</p>;
  if (!data) return <p role="status">{t("monitor.loading")}</p>;
  const ids = [...new Set([...data.mats.map(m => m.mat), ...estimates.map(e => e.mat)])].sort((a,b) => a-b);
  const participants = (e: MatEvent) => e.transfer
    ? [e.mat, ...[e.transfer.fromMat, e.transfer.toMat].filter(Boolean)] : [e.mat];
  const historyIds = [...new Set([...ids, ...data.events.flatMap(participants)])].sort((a,b) => a-b);
  const events = data.events.filter(e => !filter || participants(e).includes(Number(filter)));
  const connected = data.mats.filter(m => m.online).length;
  return <section className="mat-monitor" aria-labelledby="monitor-heading">
    <div className="mat-monitor-head">
      <h2 id="monitor-heading">{t("monitor.title")}</h2>
      <span role="status">{t("monitor.connected", { count: connected, total: ids.length })}</span>
    </div>
    {error && <p role="alert">{t("monitor.stale")}</p>}
    {planError && <p role="alert">{t("monitor.oldPlan")}</p>}
    {data.journalError && <p role="alert">{t("monitor.journalError")}</p>}
    {!ids.length && <p>{t("monitor.empty")}</p>}
    <div className="mat-monitor-grid">
      {ids.map(id => {
        const mat = data.mats.find(m => m.mat === id);
        const live = mat?.online ? mat.live : null;
        const issue = health(mat?.live ?? null);
        const boardIssue = mat?.online && mat.live?.boardState && mat.live.boardState !== "ok" ? mat.live.boardState : null;
        const fixKey = fixHintKey(issue, Boolean(mat?.live?.syncFailed), Boolean(mat && !mat.online), boardIssue);
        const finishing = estimates.filter(e => e.mat === id);
        return <article className="mat-card" key={id} data-offline={!mat?.online} data-alert={Boolean(fixKey) || undefined}>
          <div className="mat-status">
            <h3>{id === 0 ? t("monitor.host") : t("monitor.mat") + " " + id}{id !== 0 && mat?.local && " · " + t("monitor.local")}</h3>
            <span className="mat-link">{t(mat?.online ? "monitor.online" : mat ? "monitor.offline" : "monitor.notJoined")}</span>
          </div>
          {mat?.lastSeenMs != null && !mat.online && <p>{t("monitor.last")} {clock(mat.lastSeenMs)}</p>}
          {((mat?.live && (issue || boardIssue || mat.live.syncFailed || mat.live.resultsBehind > 0)) || (mat && !mat.online)) &&
            <div className="mat-alert" role="status">
              {mat?.live && !mat.online && (issue || mat.live.syncFailed || mat.live.resultsBehind > 0) && <p>{t("monitor.lastIssue")}</p>}
              {issue && <p>{t("monitor." + issue)}</p>}
              {boardIssue && <p>{t("monitor.board_" + boardIssue)}</p>}
              {mat?.live?.syncFailed && <p>{t("monitor.syncFailed")}</p>}
              {mat?.live && mat.live.resultsBehind > 0 && <p>{t("monitor.pending")} {mat.live.resultsBehind}</p>}
              {fixKey && <p className="mat-fix-hint">{t(fixKey)}</p>}
            </div>}
          {mat?.online && !live && <p>{t("monitor.noData")}</p>}
          {live && <>
            <p>{live.category ?? t("monitor.wait")}</p>
            {live.onBoard ? <Score key={String(live.division) + "/" + live.number} live={live} /> :
              <p>{live.phase ? t("operator.bout.phase." + live.phase) : t("monitor.wait")}</p>}
          </>}
          {!planError && (!mat || mat.online) && finishing.map(eta => <div className="mat-eta" key={eta.day}>
            {finishing.length > 1 && <span>{t("monitor.day")} {eta.day}</span>}
            {eta.finished ? t("monitor.finished") : <>
              <span>{t("monitor.finish")} <b>{eta.etaFinish}</b></span>
              <span>{eta.remainingMinutes} {t("monitor.minutes")}</span>
              {eta.paceSamples >= 3 && plan.input.dayPlan?.adjustPace !== false && (() => {
                const delta = Math.round((eta.paceFactor - 1) * 100);
                const paceText = delta > 0
                  ? t("monitor.paceSlower", { percent: delta })
                  : delta < 0
                    ? t("monitor.paceFaster", { percent: Math.abs(delta) })
                    : t("monitor.paceOnPace");
                return <span>{t("monitor.duration")}: {paceText}</span>;
              })()}
            </>}
          </div>)}
        </article>;
      })}
    </div>
    <CompetitionLogs collection={data.collection} exporting={exporting} setExporting={setExporting} />
    <details className="mat-history">
      <summary>
        {t("monitor.log")} · {data.events.length}
        {data.events[0] && ` (${clock(data.events[0].atMs)})`}
      </summary>
      <div className="mat-monitor-head">
        <label>{t("monitor.mat")} <select value={filter} onChange={(e) => setFilter(e.target.value)}>
          <option value="">{t("monitor.all")}</option>
          {historyIds.map(id => <option value={id} key={id}>{id === 0 ? t("monitor.host") : id}</option>)}
        </select></label>
        <button className="secretary-button" type="button" disabled={exporting !== null}
          onClick={() => void saveLog()}>{t("monitor.export")}</button>
        {notice && <span role="status">{t(notice)}</span>}
      </div>
      <ol>{events.map((event, n) => (
        <EventLine
          key={[event.atMs, event.mat, event.kind, events.length - n].join("/")}
          event={event}
          divisionName={event.division != null ? divisionLabels.get(String(event.division)) : undefined}
        />
      ))}</ol>
    </details>
  </section>;
}
