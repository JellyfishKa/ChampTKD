import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { useBoutFormat } from "../components/BoutFormatEditor";
import type { SecretaryBoutFormat, SecretaryDivision } from "../api";

function formatBadge(format: SecretaryBoutFormat | undefined, t: TFunction): string | null {
  if (!format) return null;
  if (format.kind === "powerMeter") return t("secretary.boutFormats.strikeCount", { count: format.strikes });
  const base = format.kind === "tul"
    ? t(`secretary.boutFormats.stages.${format.tuls === 1 ? "oneTul" : "twoTuls"}`)
    : `${format.rounds} × ${Math.floor(format.roundSeconds / 60)}:${String(format.roundSeconds % 60).padStart(2, "0")}`;
  return format.later ? `${base} · ${t("secretary.boutFormats.stages.staged")}` : base;
}

export default function BoutFormats({ divisions, busy, onSave, onDirtyChange, initial }: {
  initial?: SecretaryDivision;
  divisions: SecretaryDivision[];
  busy: boolean;
  onDirtyChange?: (dirty: boolean) => void;
  onSave: (formats: Record<string, SecretaryBoutFormat>) => void;
}) {
  const { t } = useTranslation();
  const [kind, setKind] = useState<SecretaryBoutFormat["kind"]>(initial?.boutFormat?.kind ?? "tul");
  const [mat, setMat] = useState(initial ? String(initial.mat) : "");
  const [categoryIds, setCategoryIds] = useState<string[]>(initial ? [initial.id] : []);
  const disciplines = divisions.filter(({ boutFormat }) => boutFormat?.kind === kind);
  const mats = Array.from(new Set(disciplines.map(({ mat }) => mat))).sort((a, b) => a - b);
  const categories = disciplines.filter((division) => !mat || String(division.mat) === mat);
  const available = categories.filter(d => !d.formatLock);
  const availableIds = new Set(available.map(({ id }) => id));
  const targets = available.filter(({ id }) => categoryIds.includes(id));
  const selectionChanged = targets.length !== categoryIds.length;
  const editor = useBoutFormat(targets.map(({ boutFormat }) => boutFormat!));
  useEffect(() => { onDirtyChange?.(editor.changed); }, [editor.changed, onDirtyChange]);
  const select = (ids: string[], preserveDraft = false) => {
    const filtered = ids.filter((id) => availableIds.has(id));
    setCategoryIds(filtered);
    // A previous 1–2 strike draft must never silently replace a legacy format.
    const addsLegacy = available.some(({ id, boutFormat }) =>
      filtered.includes(id) && !categoryIds.includes(id) && boutFormat?.kind === "powerMeter" && boutFormat.strikes > 2);
    if (!preserveDraft || addsLegacy) {
      editor.reset();
    } else if (filtered.length > 0) {
      if (!selectionChanged && !editor.mixed) {
        editor.keepDraftFor(available.filter(d => filtered.includes(d.id)).map(d => d.boutFormat!));
      } else {
        editor.reset();
      }
    }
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
          const value = event.target.value;
          setKind(value === "sparring" || value === "powerMeter" ? value : "tul");
          setMat("");
          select([]);
        }}>
          <option value="tul">{t("secretary.boutFormats.tul")}</option>
          <option value="sparring">{t("secretary.boutFormats.sparring")}</option>
          {divisions.some(d => d.boutFormat?.kind === "powerMeter") &&
            <option value="powerMeter">{t("secretary.boutFormats.powerMeter")}</option>}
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
            onClick={() => select(available.map(({ id }) => id), true)}>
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
          {categories.map(({ id, code, name, mat, formatLock, boutFormat }) => {
            const badge = formatBadge(boutFormat, t);
            return (
              <div className="secretary-bout-category-row" key={id}>
                <label>
                  <input type="checkbox" name="categories" value={id} disabled={!!formatLock} checked={!formatLock && categoryIds.includes(id)}
                    onChange={(event) => {
                      const checked = event.currentTarget.checked;
                      select(checked ? [...categoryIds, id] : categoryIds.filter((selectedId) => selectedId !== id), true);
                    }} />
                  <span>{code ? `${code} · ${name}` : `${mat} · ${name}`}{formatLock && " · " + t("secretary.boutFormats.stages." + formatLock)}</span>
                </label>
                {badge && <span className="secretary-bout-format-badge">{badge}</span>}
              </div>
            );
          })}
        </div>
      </>}
    </fieldset>
    {categories.some(d => d.formatLock === "shared") && <p className="secretary-muted">{t("secretary.errors.sharedFormat")}</p>}
    {selectionChanged ? <div className="secretary-actions">
      <p role="alert" className="secretary-error">{t("secretary.boutFormats.stages.changed")}</p>
      <button type="button" className="secretary-button" disabled={busy} onClick={() => {
        setCategoryIds(targets.map(d => d.id));
        if (targets.length) editor.keepDraftFor(targets.map(d => d.boutFormat!));
        else editor.reset();
      }}>{t("secretary.boutFormats.stages.removeUnavailable")}</button>
    </div>
      : <p className="secretary-muted">{t("secretary.boutFormats.stages.choose")}</p>}
    {targets.some(({ boutFormat }) => boutFormat?.kind === "powerMeter" && boutFormat.strikes > 2) &&
      <p role="status">{t("secretary.boutFormats.legacyStrikes")}</p>}
    {targets.length > 0 && <fieldset className="bout-format-wrap" disabled={busy}>{editor.fields}</fieldset>}
    </div>
    <div className="secretary-actions bout-save">
      <button type="submit" className="secretary-button secretary-primary" disabled={busy || selectionChanged || editor.blocked}>
        {t("secretary.boutFormats.save")}
      </button>
      <button type="button" className="secretary-button" disabled={busy || !targets.length || !editor.dirty} onClick={editor.reset}>
        {t("secretary.boutFormats.reset")}
      </button>
      {targets.length > 0 && (
        <span className="secretary-muted bout-save-summary" role="status">
          {formatBadge(editor.valueFor(targets[0].boutFormat!), t)}
        </span>
      )}
    </div>
  </form>;
}
