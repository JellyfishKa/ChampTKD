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
  const [categoryId, setCategoryId] = useState("");
  const [draft, setDraft] = useState<{ tuls?: 1 | 2; rounds?: string; roundSeconds?: string }>({});
  const disciplines = divisions.filter(({ boutFormat }) => boutFormat?.kind === kind);
  const mats = Array.from(new Set(disciplines.map(({ mat }) => mat))).sort((a, b) => a - b);
  const categories = disciplines.filter((division) => !mat || String(division.mat) === mat);
  const selected = categories.find(({ id }) => id === categoryId) ?? categories[0];
  const targets = categoryId === "*" ? categories : selected ? [selected] : [];
  const current = selected?.boutFormat;
  const tuls = draft.tuls ?? (current?.kind === "tul" ? current.tuls : 1);
  const rounds = draft.rounds ?? (current?.kind === "sparring" ? String(current.rounds) : "2");
  const seconds = draft.roundSeconds ?? (current?.kind === "sparring" ? String(current.roundSeconds) : "120");
  const hardwarePreset = ([60, 90, 120].includes(Number(seconds)) && [1, 2].includes(Number(rounds)))
    || (Number(seconds) === 180 && Number(rounds) === 1);
  const roundsFixed = targets.length > 0 && targets.every(({ boutFormat }) => boutFormat?.kind === "sparring" && boutFormat.fixedRounds);
  const save = () => {
    const formats = Object.fromEntries(targets.map(({ id, boutFormat }) => [id, kind === "tul"
      ? { kind, tuls } as const
      : { kind, rounds: boutFormat?.kind === "sparring" && boutFormat.fixedRounds ? boutFormat.rounds : Number(rounds), roundSeconds: Number(seconds) } as const]));
    onSave(formats);
  };

  return <form className="secretary-form" onSubmit={(event) => { event.preventDefault(); save(); }}>
    <div className="secretary-form-row">
      <label>{t("secretary.boutFormats.discipline")}
        <select value={kind} disabled={busy} onChange={(event) => {
          setKind(event.target.value === "sparring" ? "sparring" : "tul"); setMat(""); setCategoryId(""); setDraft({});
        }}>
          <option value="tul">{t("secretary.boutFormats.tul")}</option>
          <option value="sparring">{t("secretary.boutFormats.sparring")}</option>
        </select>
      </label>
      <label>{t("secretary.mat")}
        <select value={mat} disabled={busy} onChange={(event) => {
          setMat(event.target.value); setCategoryId(""); setDraft({});
        }}>
          <option value="">{t("secretary.boutFormats.allMats")}</option>
          {mats.map((number) => <option key={number} value={number}>{number}</option>)}
        </select>
      </label>
    </div>
    <label>{t("secretary.category")}
      <select value={categoryId === "*" ? "*" : selected?.id ?? ""} disabled={busy || !categories.length}
        onChange={(event) => { setCategoryId(event.target.value); setDraft({}); }}>
        {!categories.length && <option value="">{t("secretary.boutFormats.empty")}</option>}
        {categories.map(({ id, code, name, mat }) => <option key={id} value={id}>{code ? `${code} · ${name}` : `${mat} · ${name}`}</option>)}
        {categories.length > 1 && <option value="*">{t("secretary.boutFormats.allCategories", { count: categories.length })}</option>}
      </select>
    </label>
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
