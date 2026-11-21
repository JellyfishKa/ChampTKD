import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryBoutFormat, SecretaryDivision } from "../api";

export default function BoutFormats({ divisions, busy, onSave }: {
  divisions: SecretaryDivision[];
  busy: boolean;
  onSave: (formats: Record<string, SecretaryBoutFormat>) => void;
}) {
  const { t } = useTranslation();
  const [kind, setKind] = useState<SecretaryBoutFormat["kind"]>("tul");
  const [mat, setMat] = useState("");
  const [categoryIds, setCategoryIds] = useState<string[]>([]);
  const [draft, setDraft] = useState<{ tuls?: 1 | 2; rounds?: string; roundSeconds?: string }>({});
  const disciplines = divisions.filter(({ boutFormat }) => boutFormat?.kind === kind);
  const mats = Array.from(new Set(disciplines.map(({ mat }) => mat))).sort((a, b) => a - b);
  const categories = disciplines.filter((division) => !mat || String(division.mat) === mat);
  const targets = categories.filter(({ id }) => categoryIds.includes(id));
  const current = targets[0]?.boutFormat;
  const editableRounds = targets.find(({ boutFormat }) =>
    boutFormat?.kind === "sparring" && !boutFormat.fixedRounds)?.boutFormat;
  const tuls = draft.tuls ?? (current?.kind === "tul" ? current.tuls : 1);
  const rounds = draft.rounds ?? (editableRounds?.kind === "sparring" ? String(editableRounds.rounds) : "2");
  const seconds = draft.roundSeconds ?? (current?.kind === "sparring" ? String(current.roundSeconds) : "120");
  const hardwarePreset = ([60, 90, 120].includes(Number(seconds)) && [1, 2].includes(Number(rounds)))
    || (Number(seconds) === 180 && Number(rounds) === 1);
  const roundsFixed = targets.length > 0 && targets.every(({ boutFormat }) => boutFormat?.kind === "sparring" && boutFormat.fixedRounds);
  const save = () => {
    if (!targets.length || busy) return;
    const formats = Object.fromEntries(targets.map(({ id, boutFormat }) => [id, kind === "tul"
      ? { kind, tuls } as const
      : { kind, rounds: boutFormat?.kind === "sparring" && boutFormat.fixedRounds ? boutFormat.rounds : Number(rounds), roundSeconds: Number(seconds) } as const]));
    onSave(formats);
  };

  return <form className="secretary-form" onSubmit={(event) => { event.preventDefault(); save(); }}>
    <div className="secretary-form-row">
      <label>{t("secretary.boutFormats.discipline")}
        <select value={kind} disabled={busy} onChange={(event) => {
          setKind(event.target.value === "sparring" ? "sparring" : "tul");
          setMat("");
          setCategoryIds([]);
          setDraft({});
        }}>
          <option value="tul">{t("secretary.boutFormats.tul")}</option>
          <option value="sparring">{t("secretary.boutFormats.sparring")}</option>
        </select>
      </label>
      <label>{t("secretary.mat")}
        <select value={mat} disabled={busy} onChange={(event) => {
          setMat(event.target.value);
          setCategoryIds([]);
          setDraft({});
        }}>
          <option value="">{t("secretary.boutFormats.allMats")}</option>
          {mats.map((number) => <option key={number} value={number}>{number}</option>)}
        </select>
      </label>
    </div>
    <fieldset className="secretary-bout-categories" disabled={busy}>
      <legend>{t("secretary.boutFormats.categories")}</legend>
      {categories.length === 0 ? <p className="secretary-muted">{t("secretary.boutFormats.empty")}</p> : <>
        <div className="secretary-actions">
          <button type="button" className="secretary-button" disabled={targets.length === categories.length}
            onClick={() => setCategoryIds(categories.map(({ id }) => id))}>
            {t("secretary.boutFormats.selectAll")}
          </button>
          <button type="button" className="secretary-button" disabled={!targets.length}
            onClick={() => setCategoryIds([])}>
            {t("secretary.boutFormats.clearSelection")}
          </button>
          <p role="status" className="secretary-muted">
            {t("secretary.boutFormats.selected", { selected: targets.length, total: categories.length })}
          </p>
        </div>
        <div className="secretary-bout-category-list">
          {categories.map(({ id, code, name, mat }) => <label key={id}>
            <input type="checkbox" name="categories" value={id} checked={categoryIds.includes(id)}
              onChange={(event) => {
                const checked = event.currentTarget.checked;
                setCategoryIds((ids) => checked ? [...ids, id] : ids.filter((selectedId) => selectedId !== id));
              }} />
            <span>{code ? `${code} · ${name}` : `${mat} · ${name}`}</span>
          </label>)}
        </div>
      </>}
    </fieldset>
    {kind === "tul" ? <label>{t("secretary.boutFormats.tuls")}
      <select value={tuls} disabled={busy} onChange={(event) => setDraft({ tuls: event.target.value === "2" ? 2 : 1 })}>
        <option value="1">1</option><option value="2">2</option>
      </select>
    </label> : <>
      <div className="secretary-form-row">
        <label>{t("secretary.boutFormats.rounds")}
          <input type="number" min={1} max={9} step={1} required disabled={busy || roundsFixed}
            value={roundsFixed ? "5" : rounds} onChange={(event) => setDraft({ ...draft, rounds: event.target.value })} />
        </label>
        <label>{t("secretary.boutFormats.seconds")}
          <input type="number" min={1} max={5999} step={1} required disabled={busy}
            value={seconds} onChange={(event) => setDraft({ ...draft, roundSeconds: event.target.value })} />
        </label>
      </div>
      <p className="secretary-muted">{t(roundsFixed || hardwarePreset
        ? "secretary.boutFormats.rachok" : "secretary.boutFormats.customTiming")}</p>
    </>}
    <div className="secretary-actions">
      <button type="submit" className="secretary-button secretary-primary" disabled={busy || !targets.length}>
        {t("secretary.boutFormats.save")}
      </button>
    </div>
  </form>;
}
