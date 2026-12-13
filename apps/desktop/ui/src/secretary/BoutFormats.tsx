import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useBoutFormat } from "../components/BoutFormatEditor";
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
  const disciplines = divisions.filter(({ boutFormat }) => boutFormat?.kind === kind);
  const mats = Array.from(new Set(disciplines.map(({ mat }) => mat))).sort((a, b) => a - b);
  const categories = disciplines.filter((division) => !mat || String(division.mat) === mat);
  const available = categories.filter(d => !d.formatLock);
  const targets = available.filter(({ id }) => categoryIds.includes(id));
  const selectionChanged = targets.length !== categoryIds.length;
  const editor = useBoutFormat(targets.map(({ boutFormat }) => boutFormat!));
  const select = (ids: string[]) => {
    setCategoryIds(ids);
    editor.reset();
  };
  const save = () => {
    if (busy || selectionChanged || editor.blocked) return;
    onSave(Object.fromEntries(targets.map(({ id, boutFormat }) => [id, editor.valueFor(boutFormat!)])));
  };

  return <form className="bout-bulk" onSubmit={(event) => { event.preventDefault(); save(); }}>
    <div className="secretary-form bout-scroll">
    <div className="secretary-form-row">
      <label>{t("secretary.boutFormats.discipline")}
        <select value={kind} disabled={busy} onChange={(event) => {
          setKind(event.target.value === "sparring" ? "sparring" : "tul");
          setMat("");
          select([]);
        }}>
          <option value="tul">{t("secretary.boutFormats.tul")}</option>
          <option value="sparring">{t("secretary.boutFormats.sparring")}</option>
        </select>
      </label>
      <label>{t("secretary.mat")}
        <select value={mat} disabled={busy} onChange={(event) => {
          setMat(event.target.value);
          select([]);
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
          <button type="button" className="secretary-button" disabled={!available.length || (!selectionChanged && targets.length === available.length)}
            onClick={() => select(available.map(({ id }) => id))}>
            {t("secretary.boutFormats.selectAll")}
          </button>
          <button type="button" className="secretary-button" disabled={!categoryIds.length}
            onClick={() => select([])}>
            {t("secretary.boutFormats.clearSelection")}
          </button>
          <p role="status" className="secretary-muted">
            {t("secretary.boutFormats.selected", { selected: targets.length, total: available.length })}
          </p>
        </div>
        <div className="secretary-bout-category-list">
          {categories.map(({ id, code, name, mat, formatLock }) => <label key={id}>
            <input type="checkbox" name="categories" value={id} disabled={!!formatLock} checked={!formatLock && categoryIds.includes(id)}
              onChange={(event) => {
                const checked = event.currentTarget.checked;
                select(checked ? [...categoryIds, id] : categoryIds.filter((selectedId) => selectedId !== id));
              }} />
            <span>{code ? `${code} · ${name}` : `${mat} · ${name}`}{formatLock && " · " + t("secretary.boutFormats.stages." + formatLock)}</span>
          </label>)}
        </div>
      </>}
    </fieldset>
    {categories.some(d => d.formatLock === "shared") && <p className="secretary-muted">{t("secretary.errors.sharedFormat")}</p>}
    {selectionChanged ? <p role="alert" className="secretary-error">{t("secretary.boutFormats.stages.changed")}</p>
      : <p className="secretary-muted">{t("secretary.boutFormats.stages.choose")}</p>}
    {targets.length > 0 && <fieldset className="bout-format-wrap" disabled={busy}>{editor.fields}</fieldset>}
    </div>
    <div className="secretary-actions bout-save">
      <button type="submit" className="secretary-button secretary-primary" disabled={busy || selectionChanged || editor.blocked}>
        {t("secretary.boutFormats.save")}
      </button>
    </div>
  </form>;
}
