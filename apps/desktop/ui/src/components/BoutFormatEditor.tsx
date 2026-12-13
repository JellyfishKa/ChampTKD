import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryBoutFormat as Format } from "../api";
import "./bout-format.css";

const path = "secretary.boutFormats.";
const stages = path + "stages.";
const presets = ["final", "semi", "quarter", "eighth"];

type Fields = { tuls: 1 | 2; rounds: string; seconds: string };
type Draft = { first: Fields; later: Fields; stage: string; count: string; enabled: boolean };

function initially(format: Format): Draft {
  const first: Fields = format.kind === "tul"
    ? { tuls: format.tuls, rounds: "", seconds: "" }
    : { tuls: 1, rounds: String(format.rounds), seconds: String(format.roundSeconds) };
  const later = { ...first };
  if (format.kind === "tul" && format.later) later.tuls = format.later.tuls;
  if (format.kind === "sparring" && format.later) {
    if (!format.fixedRounds) later.rounds = String(format.later.rounds);
    later.seconds = String(format.later.roundSeconds);
  }
  const count = format.later?.count ?? 1;
  const stage = format.later?.from === "afterRounds" ? "after" : presets[count - 1] ?? "last";
  return { first, later, stage, count: String(count), enabled: !!format.later };
}

function applied(format: Format, draft: Draft): Format {
  const { first, later, stage, count, enabled } = draft;
  const from = stage === "after" ? "afterRounds" : "lastRounds";
  const boundary = { from, count: Number(count) } as const;
  if (format.kind === "tul") {
    return { kind: "tul", tuls: first.tuls, ...(enabled && { later: { ...boundary, tuls: later.tuls } }) };
  }
  const timing = (fields: Fields) => ({
    rounds: format.fixedRounds ? format.rounds : Number(fields.rounds),
    roundSeconds: Number(fields.seconds),
  });
  return { kind: "sparring", ...timing(first), ...(enabled && { later: { ...boundary, ...timing(later) } }) };
}

export function useBoutFormat(formats: Format[]) {
  const [changes, setChanges] = useState<Draft | null>(null);
  const [confirmed, setConfirmed] = useState(false);
  const editable = formats.filter(f => f.kind !== "sparring" || !f.fixedRounds);
  const candidates = editable.length ? editable : formats;
  const source = candidates.find(f => f.later) ?? candidates[0];
  const initial = source && initially(source);
  const draft = changes ?? initial;
  const reset = () => { setChanges(null); setConfirmed(false); };
  // Compare the values that saving the initial suggestion would actually change.
  // Team round counts are fixed by their own category, even in a mixed selection.
  const mixed = formats.length > 1 && formats.some(f =>
    JSON.stringify(applied(f, initial)) !== JSON.stringify(applied(f, initially(f))));
  return {
    reset,
    blocked: !source || (mixed && !confirmed),
    valueFor: (format: Format) => applied(format, draft),
    fields: source && <BoutFormatEditor kind={source.kind} draft={draft} setDraft={setChanges}
      fixed={!editable.length} hasTeams={editable.length < formats.length}
      hasStages={formats.some(f => f.later)} mixed={mixed} confirmed={confirmed} onConfirm={setConfirmed} />,
  };
}

function BoutFormatEditor({ kind, draft, setDraft, fixed, hasTeams, hasStages, mixed, confirmed, onConfirm }: {
  kind: Format["kind"]; draft: Draft; setDraft: (value: Draft) => void; fixed: boolean; hasTeams: boolean;
  hasStages: boolean; mixed: boolean; confirmed: boolean; onConfirm: (checked: boolean) => void;
}) {
  const { t } = useTranslation();
  const { stage, count, enabled } = draft;
  function fields(key: "first" | "later") {
    const value = draft[key];
    const change = (patch: Partial<Fields>) => setDraft({ ...draft, [key]: { ...value, ...patch } });
    const later = key === "later";
    const seconds = Number(value.seconds);
    const time = Math.floor(seconds / 60) + ":" + String(seconds % 60).padStart(2, "0");
    return <div className="bout-fields">
      {kind === "tul" ? <label>{t(later ? stages + "laterTuls" : path + "tuls")}
        <select value={value.tuls} onChange={e => change({ tuls: e.target.value === "2" ? 2 : 1 })}>
          <option value="1">1</option><option value="2">2</option>
        </select>
      </label> : <>
        <label>{t(later ? stages + "laterRounds" : path + "rounds")}
          <input type="number" min={1} max={9} step={1} required disabled={fixed}
            value={value.rounds} onChange={e => change({ rounds: e.target.value })} />
        </label>
        <label>{t(later ? stages + "laterSeconds" : path + "seconds")}
          <input type="number" min={1} max={5999} step={1} required
            value={value.seconds} onChange={e => change({ seconds: e.target.value })} />
        </label>
        {Number.isInteger(seconds) && seconds > 0 && seconds <= 5999 && value.rounds &&
          <span>{t(stages + "duration", { rounds: value.rounds, time })}</span>}
      </>}
    </div>;
  }
  const preset = ({ rounds, seconds }: Fields) => {
    const standard = [60, 90, 120].includes(Number(seconds));
    if (hasTeams && !standard) return false;
    return fixed || (standard && [1, 2].includes(Number(rounds))) ||
      (Number(seconds) === 180 && Number(rounds) === 1);
  };
  return <div className="bout-format">
    {mixed && <p role="status">{t(stages + "mixed")}</p>}
    {enabled && <strong>{t(stages + "early")}</strong>}
    {fields("first")}
    {hasTeams && <p>{t(stages + "fixed")}</p>}
    <label className="bout-check">
      <input type="checkbox" checked={enabled} onChange={e => setDraft({
        ...draft, enabled: e.target.checked,
        later: !hasStages && !enabled ? draft.first : draft.later,
      })} />
      {t(stages + "enabled")}
    </label>
    {!enabled && hasStages && <p role="status">{t(stages + "remove")}</p>}
    {enabled && <div className="bout-stage">
      <div className="bout-fields">
        <label>{t(stages + "stage")}
          <select value={stage} onChange={e => {
            const next = e.target.value;
            const index = presets.indexOf(next);
            setDraft({ ...draft, stage: next, count: index < 0 ? count : String(index + 1) });
          }}>
            {[...presets, "last", "after"].map(name => <option key={name} value={name}>{t(stages + name)}</option>)}
          </select>
        </label>
        {(stage === "after" || stage === "last") && <label>{t(stages + (stage === "after" ? "countAfter" : "countLast"))}
          <input type="number" min={1} max={31} step={1} required value={count} onChange={e => setDraft({ ...draft, count: e.target.value })} />
        </label>}
      </div>
      {stage === "after" && <p>{t(stages + "hint")}</p>}
      <p>{t(stages + "bronze")}</p>
      <strong>{t(stages + "late")}</strong>
      {fields("later")}
    </div>}
    {kind === "sparring" && <p>{t(path + (preset(draft.first) && (!enabled || preset(draft.later)) ? "rachok" : "customTiming"))}</p>}
    {mixed && <label className="bout-check">
      <input type="checkbox" required checked={confirmed} onChange={e => onConfirm(e.target.checked)} />
      {t(stages + "replace")}
    </label>}
  </div>;
}
