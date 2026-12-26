import { useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryBoutFormat as Format } from "../api";
import {
  appendStage, applied, duplicateIds, initially, mixedFormats, ordered, presets, validCount,
  type Draft, type Fields, type Stage,
} from "./boutFormat";
import "./bout-format.css";

const path = "secretary.boutFormats.";
const stages = path + "stages.";

export function useBoutFormat(formats: Format[]) {
  const [changes, setChanges] = useState<Draft | null>(null);
  const [confirmed, setConfirmed] = useState(false);
  const editable = formats.filter(f => f.kind !== "sparring" || !f.fixedRounds);
  const candidates = editable.length ? editable : formats;
  const source = candidates.find(f => f.kind !== "powerMeter" && f.later) ?? candidates[0];
  const initial = source && initially(source);
  const draft = changes ?? initial;
  const reset = () => { setChanges(null); setConfirmed(false); };
  const keepDraftFor = (next: Format[]) => {
    setConfirmed(false);
    if (!changes || source?.kind !== "sparring" || !next.length) return;
    const solo = next.filter(f => f.kind === "sparring" && !f.fixedRounds);
    if (editable.length && solo.length) return;
    // A team's fixed rounds are never a default for newly selected solo bouts.
    const candidates = solo.length ? solo : next;
    const base = initially(candidates.find(f => f.kind !== "powerMeter" && f.later) ?? candidates[0]);
    setChanges({ ...changes,
      first: { ...changes.first, rounds: base.first.rounds },
      later: changes.later.map(rule => {
        const sameStage = base.later.find(r => (r.stage === "after") === (rule.stage === "after") && r.count === rule.count);
        const rounds = sameStage?.fields.rounds ?? base.first.rounds;
        return { ...rule, fields: { ...rule.fields, rounds } };
      }),
    });
  };
  const mixed = mixedFormats(formats, initial);
  const invalidStrikes = source?.kind === "powerMeter" && draft.strikes !== 1 && draft.strikes !== 2;
  const active = draft?.enabled ? draft.later : [];
  const duplicates = duplicateIds(active);
  return {
    reset,
    keepDraftFor,
    mixed,
    dirty: changes !== null || confirmed,
    changed: (mixed && confirmed) || (changes !== null && (!source ||
      JSON.stringify(applied(source, changes)) !== JSON.stringify(applied(source, initial)))),
    blocked: !source || invalidStrikes || (mixed && !confirmed) || duplicates.size > 0 || !active.every(validCount),
    valueFor: (format: Format) => applied(format, draft),
    fields: source && <BoutFormatEditor kind={source.kind} draft={draft} setDraft={setChanges}
      fixed={!editable.length} hasTeams={editable.length < formats.length} duplicates={duplicates}
      hasStages={formats.some(f => f.kind !== "powerMeter" && f.later)} mixed={mixed} confirmed={confirmed} onConfirm={setConfirmed} />,
  };
}

function clock(value: Fields) {
  const seconds = Number(value.seconds);
  return Number.isInteger(seconds) && seconds > 0 && seconds <= 5999 && value.rounds
    ? Math.floor(seconds / 60) + ":" + String(seconds % 60).padStart(2, "0") : "";
}

function BoutFormatEditor({ kind, draft, setDraft, fixed, hasTeams, hasStages, mixed, confirmed, onConfirm, duplicates }: {
  kind: Format["kind"]; draft: Draft; setDraft: (value: Draft) => void; fixed: boolean; hasTeams: boolean;
  hasStages: boolean; mixed: boolean; confirmed: boolean; onConfirm: (checked: boolean) => void; duplicates: Set<number>;
}) {
  const { t } = useTranslation();
  const { later, enabled } = draft;
  const rules = enabled ? later : [];
  const stageControls = useRef(new Map<number, HTMLSelectElement>());
  const toggle = useRef<HTMLInputElement>(null);
  const focusAfterEdit = useRef<number | "toggle" | null>(null);
  useLayoutEffect(() => {
    const target = focusAfterEdit.current;
    if (target === null) return;
    focusAfterEdit.current = null;
    (target === "toggle" ? toggle.current : stageControls.current.get(target))?.focus();
  }, [later]);
  if (kind === "powerMeter") return <div className="bout-format">
    {mixed && <p role="status">{t(path + "mixedStrikes")}</p>}
    <fieldset className="bout-strikes">
      <legend>{t(path + "strikes")}</legend>
      {[1, 2].map(strikes => <label key={strikes} className="bout-check">
        <input type="radio" name="strikes" value={strikes} checked={draft.strikes === strikes}
          onChange={() => setDraft({ ...draft, strikes })} />
        {t(path + (strikes === 1 ? "oneStrike" : "twoStrikes"))}
      </label>)}
    </fieldset>
    {mixed && <label className="bout-check">
      <input type="checkbox" required checked={confirmed} onChange={e => onConfirm(e.target.checked)} />
      {t(path + "replaceStrikes")}
    </label>}
  </div>;
  function add() {
    const next = appendStage(draft);
    focusAfterEdit.current = next.later[next.later.length - 1].id;
    setDraft(next);
  }
  function update(rule: Stage, patch: Partial<Stage>) {
    setDraft({ ...draft, later: later.map(item => item === rule ? { ...item, ...patch } : item) });
  }
  function remove(index: number) {
    focusAfterEdit.current = later[index + 1]?.id ?? later[index - 1]?.id ?? "toggle";
    setDraft({ ...draft, enabled: later.length > 1, later: later.filter((_, i) => i !== index) });
  }
  function fields(rule?: Stage) {
    const value = rule?.fields ?? draft.first;
    const change = (patch: Partial<Fields>) => {
      const fields = { ...value, ...patch };
      if (rule) update(rule, { fields });
      else setDraft({ ...draft, first: fields });
    };
    const time = clock(value);
    return <div className="bout-fields">
      {kind === "tul" ? <label>{t(rule ? stages + "laterTuls" : path + "tuls")}
        <select value={value.tuls} onChange={e => change({ tuls: e.target.value === "2" ? 2 : 1 })}>
          <option value="1">1</option><option value="2">2</option>
        </select>
      </label> : <>
        <label>{t(rule ? stages + "laterRounds" : path + "rounds")}
          <input type="number" min={1} max={9} step={1} required disabled={fixed}
            value={value.rounds} onChange={e => change({ rounds: e.target.value })} />
        </label>
        <label>{t(rule ? stages + "laterSeconds" : path + "seconds")}
          <input type="number" min={1} max={5999} step={1} required
            value={value.seconds} onChange={e => change({ seconds: e.target.value })} />
        </label>
        {time && <span>{t(stages + "duration", { rounds: value.rounds, time })}</span>}
      </>}
    </div>;
  }
  const preset = ({ rounds, seconds }: Fields) => {
    const standard = [60, 90, 120].includes(Number(seconds));
    if (hasTeams && !standard) return false;
    return fixed || (standard && [1, 2].includes(Number(rounds))) ||
      (Number(seconds) === 180 && Number(rounds) === 1);
  };
  function stageName(rule: Stage) {
    if (!validCount(rule)) return "—";
    const count = Number(rule.count);
    if (rule.stage === "after") return t(stages + "afterLabel", { number: count + 1 });
    return presets[count - 1] ? t(stages + presets[count - 1]) : t(stages + "lastLabel", { number: count });
  }
  function describe(value: Fields) {
    if (kind === "tul") return t(stages + (value.tuls === 1 ? "oneTul" : "twoTuls"));
    const time = clock(value);
    if (!time) return "—";
    return hasTeams && !fixed ? t(stages + "teamDuration", { rounds: value.rounds, time })
      : value.rounds + " × " + time;
  }
  const sorted = ordered(rules);
  const fromStart = sorted.filter(r => r.stage === "after");
  const fromFinal = sorted.filter(r => r.stage !== "after");
  const bothDirections = fromStart.length > 0 && fromFinal.length > 0;
  const summaryLine = (rule: Stage) => <p key={rule.id}>
    <button type="button" className="bout-stage-jump" onClick={() => stageControls.current.get(rule.id)?.focus()}>
      {stageName(rule)} · {describe(rule.fields)}
    </button>
  </p>;
  return <div className="bout-format">
    {mixed && <p role="status">{t(stages + "mixed")}</p>}
    {enabled && <strong>{t(stages + "initial")}</strong>}
    {fields()}
    {hasTeams && <p>{t(stages + "fixed")}</p>}
    <label className="bout-check">
      <input ref={toggle} type="checkbox" checked={enabled} onChange={e => setDraft(
        e.target.checked && !later.length ? appendStage(draft) : { ...draft, enabled: e.target.checked }
      )} />
      {t(stages + "enabled")}
    </label>
    {!enabled && hasStages && <p role="status">{t(stages + "remove")}</p>}
    {rules.map((rule, index) => {
      const { stage, count } = rule;
      const title = t(stages + "title", { number: index + 1, name: stageName(rule) });
      const duplicate = duplicates.has(rule.id);
      return <div key={rule.id} className="bout-stage" role="group" aria-label={title}>
        <div className="bout-stage-head">
          <strong>{title}</strong>
          <button type="button" className="bout-stage-action" onClick={() => remove(index)}>
            {t(stages + "delete", { number: index + 1 })}
          </button>
        </div>
        <div className="bout-fields">
          <label>{t(stages + "stage")}
            <select ref={node => {
              if (node) stageControls.current.set(rule.id, node);
              else stageControls.current.delete(rule.id);
            }} value={stage} aria-invalid={duplicate} onChange={e => {
              const next = e.target.value;
              const presetIndex = presets.indexOf(next);
              update(rule, { stage: next, count: presetIndex < 0 ? count : String(presetIndex + 1) });
            }}>
              {[...presets, "last", "after"].map(name => <option key={name} value={name}>{t(stages + name)}</option>)}
            </select>
          </label>
          {(stage === "after" || stage === "last") && <label>{t(stages + (stage === "after" ? "countAfter" : "countLast"))}
            <input type="number" min={1} max={31} step={1} required value={count} aria-invalid={duplicate || !validCount(rule)}
              onChange={e => update(rule, { count: e.target.value })} />
          </label>}
        </div>
        {!validCount(rule) ? <p className="bout-error" role="alert">{t(stages + "range")}</p>
          : duplicate && <p className="bout-error" role="alert">{t(stages + "duplicate")}</p>}
        {fields(rule)}
      </div>;
    })}
    {enabled && <>
      {rules.every(({ fields }) => kind === "tul" ? fields.tuls === draft.first.tuls
        : fields.rounds === draft.first.rounds && fields.seconds === draft.first.seconds) &&
        <p role="status">{t(stages + "unchanged")}</p>}
      <button type="button" className="bout-stage-action" disabled={later.length >= 62}
        onClick={add}>{t(stages + "add")}</button>
      {duplicates.size === 0 && rules.every(validCount) && <div className="bout-summary">
        <strong>{t(stages + "summary")}</strong>
        <p>{t(stages + "initial")} · {describe(draft.first)}</p>
        {bothDirections && <strong>{t(stages + "fromStart")}</strong>}
        {fromStart.map(summaryLine)}
        {bothDirections && <strong>{t(stages + "fromFinal")}</strong>}
        {fromFinal.map(summaryLine)}
      </div>}
      {fromStart.length > 0 && <p>{t(stages + "hint")}</p>}
      {rules.length > 1 && <p>{t(stages + "priority")}</p>}
      <p>{t(stages + "bronze")}</p>
    </>}
    {kind === "sparring" && <p>{t(path + (preset(draft.first) && rules.every(r => preset(r.fields)) ? "rachok" : "customTiming"))}</p>}
    {mixed && <label className="bout-check">
      <input type="checkbox" required checked={confirmed} onChange={e => onConfirm(e.target.checked)} />
      {t(stages + "replace")}
    </label>}
  </div>;
}
