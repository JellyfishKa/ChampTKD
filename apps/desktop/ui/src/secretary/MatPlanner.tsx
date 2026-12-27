import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryDayPlan } from "../api";
import { autoMatPlan, juniorRedBlack, reservedForScoring, type PlanAssignment, type PlanDivision } from "./autoMatPlan";
import { defaultDayPlan } from "./DayEstimate";
import { PowerStandPlanner } from "./PowerStandPlanner";
import "./mat-planner.css";

type MatPlannerProps = {
  divisions: PlanDivision[];
  dayPlan?: SecretaryDayPlan;
  seniorIds?: string[];
  onAutoPlan?: (ordered: PlanAssignment[]) => void;
  visibleIds: string[];
  busy: boolean;
  onAssign: (ids: string[], mat: number) => void;
  created?: number[];
  onCreate?: (mat: number) => void;
  tournamentName?: string;
  tournamentDate?: string;
};

const numbers = Array.from({ length: 50 }, (_, i) => i + 1);

export function MatPlanner({ divisions, visibleIds, busy, onAssign, created, onCreate, dayPlan, seniorIds, onAutoPlan, tournamentName, tournamentDate }: MatPlannerProps) {
  const { t } = useTranslation();
  const panel = useId();
  const autoPanel = useId();
  const [autoOpen, setAutoOpen] = useState(false);
  const [powerStandsOpen, setPowerStandsOpen] = useState(false);
  const [local, setLocal] = useState<number[]>([]);
  const [open, setOpen] = useState(false);
  const [destination, setDestination] = useState(0);
  const [selected, setSelected] = useState<string[]>([]);
  const [message, setMessage] = useState("");
  const mats = new Set([...(created ?? local), ...divisions.map(d => d.mat)]);
  const available = numbers.filter(n => mats.has(n));
  const next = numbers.find(n => !mats.has(n));
  const target = available.includes(destination) ? destination : available[0];
  const byId = new Map(divisions.map(d => [d.id, d]));
  const shown = visibleIds.flatMap(id => byId.get(id) ?? []);
  const selectedIds = new Set(selected);
  const checked = shown.filter(d => selectedIds.has(d.id));
  const pending = shown.filter(d => !d.mat);
  const counts = new Map<number, number>();
  const workload = new Map<number, number>();
  for (const d of divisions) {
    counts.set(d.mat, (counts.get(d.mat) ?? 0) + 1);
    workload.set(d.mat, (workload.get(d.mat) ?? 0) + (d.discipline === "scored" ? d.performanceCount ?? 0 : d.boutCount ?? 0));
  }
  const programmes = (["tul", "sparring", "scored"] as const).map(type => ({
    type, ids: shown.filter(d => (d.discipline ?? "sparring") === type).map(d => d.id),
  })).filter(group => group.ids.length > 0);

  function create() {
    if (!next) return;
    if (onCreate) onCreate(next);
    else setLocal([...local, next]);
    setDestination(next);
    if (!autoOpen) setOpen(true);
    setMessage("");
  }

  function assign() {
    if (!target || !checked.length) return;
    onAssign(checked.map(d => d.id), target);
    setMessage(t("secretary.matPlanner.done", { mat: target, count: checked.length }));
    setSelected([]);
  }

  return <section className="mat-planner" aria-label={t("secretary.matPlanner.title")}>
    <div className="secretary-actions">
      <strong>{t("secretary.matPlanner.title")}</strong>
      {next ? <button type="button" className="secretary-button" disabled={busy} onClick={create}>
        {t("secretary.matPlanner.create", { mat: next })}
      </button> : <span>{t("secretary.matPlanner.limit")}</span>}
      {target && <button type="button" className="secretary-button" aria-expanded={open} aria-controls={panel}
        onClick={() => { setOpen(!open); setAutoOpen(false); }}>{t("secretary.matPlanner.pick", { count: shown.length })}</button>}
      {onAutoPlan && <button type="button" className="secretary-button" disabled={busy}
        aria-controls={autoPanel} aria-expanded={autoOpen}
        onClick={() => { setAutoOpen(!autoOpen); setOpen(false); setMessage(""); }}>
        {t("secretary.matPlanner.auto")}
      </button>}
      {divisions.some(d => d.discipline === "scored") && <button type="button" className="secretary-button" disabled={busy}
        onClick={() => setPowerStandsOpen(true)}>
        {t("secretary.powerStands.openButton")}
      </button>}
      <span>{t("secretary.matPlanner.pending", { count: divisions.filter(d => !d.mat).length })}</span>
    </div>
    <div className="mat-planner-load">
      {available.map(n => <span key={n}>{t("secretary.matPlanner.load", {
        mat: n, groups: counts.get(n) ?? 0, events: workload.get(n) ?? 0,
      })}</span>)}
    </div>
    <div id={autoPanel} hidden={!autoOpen}>
      {autoOpen && onAutoPlan && <AutoPlanner divisions={divisions} dayPlan={dayPlan ?? defaultDayPlan}
        seniorIds={seniorIds} available={available} busy={busy} onApply={ordered => {
          onAutoPlan(ordered);
          setSelected([]);
          setAutoOpen(false);
          setMessage(t("secretary.matPlanner.applied"));
        }} />}
    </div>
    <div id={panel} hidden={!open}>
      {open && target && <>
        <div className="secretary-actions">
          <label>{t("secretary.matPlanner.destination")}{" "}
            <select value={target} disabled={busy} onChange={e => setDestination(Number(e.target.value))}>
              {available.map(n => <option key={n} value={n}>{t("secretary.mat")} №{n} · {counts.get(n) ?? 0}</option>)}
            </select>
          </label>
          <label><input type="checkbox" disabled={busy || !shown.length}
            ref={node => { if (node) node.indeterminate = checked.length > 0 && checked.length < shown.length; }}
            checked={shown.length > 0 && shown.length === checked.length}
            onChange={e => setSelected(e.target.checked ? shown.map(d => d.id) : [])} /> {t("secretary.matPlanner.all")}</label>
          <button type="button" className="secretary-button" disabled={busy || !pending.length}
            onClick={() => setSelected(pending.map(d => d.id))}>{t("secretary.matPlanner.empty")}</button>
        </div>
        {programmes.length > 1 && <div className="secretary-actions mat-planner-programmes">
          {programmes.map(({ type, ids }) => <button key={type} type="button" className="secretary-button"
            disabled={busy} onClick={() => setSelected(ids)}>
            {t("secretary.matPlanner.selectProgramme", {
              programme: t(type === "scored" ? "secretary.queue.scored" : `secretary.boutFormats.${type}`),
              count: ids.length,
            })}
          </button>)}
        </div>}
        <div className="mat-planner-list">
          {shown.map(d => <label key={d.id}>
            <input type="checkbox" disabled={busy} checked={selectedIds.has(d.id)}
              onChange={e => setSelected(e.target.checked ? [...selected, d.id] : selected.filter(id => id !== d.id))} />
            <span>{d.code && d.code + " · "}{d.name} ({d.athleteCount})</span>
            <span>{d.mat ? t("secretary.mat") + " №" + d.mat : t("secretary.matPlanner.noMat")}</span>
          </label>)}
        </div>
        <button type="button" className="secretary-button secretary-primary" disabled={busy || !checked.length}
          onClick={assign}>{t("secretary.matPlanner.assign", { mat: target, count: checked.length })}</button>
      </>}
    </div>
    <span aria-live="polite">{message}</span>
    {powerStandsOpen && (
      <PowerStandPlanner
        divisions={divisions}
        tournamentName={tournamentName ?? ""}
        tournamentDate={tournamentDate}
        onClose={() => setPowerStandsOpen(false)}
      />
    )}
  </section>;
}

function AutoPlanner({ divisions, available, dayPlan, seniorIds, busy, onApply }: {
  divisions: PlanDivision[];
  available: number[];
  dayPlan: SecretaryDayPlan;
  seniorIds?: string[];
  busy: boolean;
  onApply: (ordered: PlanAssignment[]) => void;
}) {
  const { t } = useTranslation();
  const [choices, setChoices] = useState<Record<number, boolean>>({});
  const [priority, setPriority] = useState<string[]>([]);
  const [destination, setDestination] = useState(0);
  const [tulFirst, setTulFirst] = useState(true);
  const reserved = available.filter(mat => reservedForScoring(divisions, mat));
  const mats = available.filter(mat => choices[mat] ?? !reserved.includes(mat));
  const firstMat = mats.includes(destination) ? destination : mats[0] ?? 0;
  const eligible = divisions.filter(d => d.discipline !== "scored");
  const preset = eligible.filter(d => seniorIds?.includes(d.id) || juniorRedBlack(d)).map(d => d.id);
  const preview = autoMatPlan(divisions, { mats, priority, firstMat, tulFirst, dayPlan });
  const panels = new Map<string, NonNullable<typeof preview>>();
  for (const job of preview ?? []) {
    const key = job.day + "/" + job.mat;
    const panel = panels.get(key) ?? [];
    panel.push(job);
    panels.set(key, panel);
  }
  return <div className="mat-auto">
    <p>{t("secretary.matPlanner.scope")}</p>
    <fieldset disabled={busy}>
      <legend>{t("secretary.matPlanner.mats")}</legend>
      <div className="secretary-actions">
        {available.map(mat => <label key={mat}>
          <input type="checkbox" checked={mats.includes(mat)}
            onChange={event => setChoices({ ...choices, [mat]: event.target.checked })} />
          {t("secretary.mat")} №{mat}{reserved.includes(mat) && " · " + t("secretary.matPlanner.reserved")}
        </label>)}
      </div>
      <label><input type="checkbox" checked={tulFirst} onChange={e => setTulFirst(e.target.checked)} />
        {t("secretary.matPlanner.tulFirst")}</label>
    </fieldset>
    <fieldset disabled={busy}>
      <legend>{t("secretary.matPlanner.priority", { count: priority.length })}</legend>
      <div className="secretary-actions">
        <button type="button" className="secretary-button" disabled={!preset.length}
          onClick={() => setPriority(preset)}>{t("secretary.matPlanner.preset")}</button>
        <button type="button" className="secretary-button" disabled={!priority.length}
          onClick={() => setPriority([])}>{t("secretary.matPlanner.clear")}</button>
        <label>{t("secretary.matPlanner.priorityMat")}
          <select value={firstMat} disabled={!mats.length} onChange={e => setDestination(Number(e.target.value))}>
            {mats.map(mat => <option key={mat} value={mat}>{mat}</option>)}
          </select>
        </label>
      </div>
      <p className="secretary-muted">{t("secretary.matPlanner.priorityHint")}</p>
      <div className="mat-planner-list">
        {eligible.map(d => <label key={d.id}>
          <input type="checkbox" checked={priority.includes(d.id)}
            onChange={e => setPriority(e.target.checked ? [...priority, d.id] : priority.filter(id => id !== d.id))} />
          <span>{d.code && d.code + " · "}{d.name}</span>
          <span>{d.athleteCount}</span>
        </label>)}
      </div>
    </fieldset>
    <strong>{t("secretary.matPlanner.preview")}</strong>
    {!preview && <p role="status">{t("secretary.matPlanner.unavailable")}</p>}
    {[...panels.values()].sort(([a], [b]) => a.day - b.day || a.mat - b.mat).map(items => {
      const { day, mat } = items[0];
      const minutes = Math.ceil(items.reduce((sum, item) => sum + item.seconds, 0) / 60);
      return <details key={day + "/" + mat}>
        <summary>{t("secretary.matPlanner.estimate", { day, mat, count: items.length, minutes })}</summary>
        <ol>{items.map(job => <li key={job.id}>
          {job.priority && <strong>{t("secretary.matPlanner.first")} · </strong>}{job.name}
        </li>)}</ol>
      </details>;
    })}
    <button type="button" className="secretary-button secretary-primary" disabled={busy || !preview}
      onClick={() => preview && onApply(preview.map(({ id, mat }) => ({ id, mat })))}>
      {t("secretary.matPlanner.apply")}
    </button>
  </div>;
}
