import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryDivision } from "../api";
import "./mat-planner.css";

type MatPlannerProps = {
  divisions: Pick<SecretaryDivision, "id" | "mat" | "name" | "code" | "athleteCount">[];
  visibleIds: string[];
  busy: boolean;
  onAssign: (ids: string[], mat: number) => void;
  created?: number[];
  onCreate?: (mat: number) => void;
};

const numbers = Array.from({ length: 50 }, (_, i) => i + 1);

export function MatPlanner({ divisions, visibleIds, busy, onAssign, created, onCreate }: MatPlannerProps) {
  const { t } = useTranslation();
  const panel = useId();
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
  for (const { mat } of divisions) counts.set(mat, (counts.get(mat) ?? 0) + 1);

  function create() {
    if (!next) return;
    if (onCreate) onCreate(next);
    else setLocal([...local, next]);
    setDestination(next);
    setOpen(true);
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
        onClick={() => setOpen(!open)}>{t("secretary.matPlanner.pick", { count: shown.length })}</button>}
      <span>{t("secretary.matPlanner.pending", { count: divisions.filter(d => !d.mat).length })}</span>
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
            checked={shown.length > 0 && shown.length === checked.length}
            onChange={e => setSelected(e.target.checked ? shown.map(d => d.id) : [])} /> {t("secretary.matPlanner.all")}</label>
          <button type="button" className="secretary-button" disabled={busy || !pending.length}
            onClick={() => setSelected(pending.map(d => d.id))}>{t("secretary.matPlanner.empty")}</button>
        </div>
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
  </section>;
}
