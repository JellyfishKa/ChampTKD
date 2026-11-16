import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import workbookFields from "./workbook-fields.json";

const keys = ["name", "mode", "sex", "ageFrom", "ageTo", "qualFrom", "qualTo", "discipline", "weights", "format", "tuls", "attempts"] as const;
const grammar = workbookFields.schemeGrammar;
const blank = () => ["", "individual", "M", "6", "", "", "", grammar.programmes[0], "", "standard", "1", ""];
export function parseCategoryRules(text: string): string[][] | null {
  const lines = text.split(/\r?\n/).filter((line) => line.trim());
  const header = (lines[0] ?? "").split("\t").map((field) => field.trim());
  if (header.length >= 9 && grammar.headerNames.includes(header[0]) && grammar.headerModes.includes(header[1]?.toLowerCase()) && grammar.headerSexes.includes(header[2]?.toLowerCase()) && grammar.headerDisciplines.includes(header[7]?.toLowerCase())) lines.shift();
  return lines.every((line) => line.split("\t").length >= 9 && line.split("\t").length <= 12)
    ? lines.map((line) => {
      const row = [...line.split("\t"), ...Array(12).fill("")].slice(0, 12);
      row[1] = (grammar.modeAliases as Record<string, string>)[row[1].trim().toLowerCase()] ?? row[1].trim().toLowerCase();
      row[2] = (grammar.sexAliases as Record<string, string>)[row[2].trim().toLowerCase()] ?? row[2].trim().toUpperCase();
      row[7] = grammar.programmes.find((name) => name.toLowerCase() === row[7].trim().toLowerCase()) ?? row[7];
      row[9] = (grammar.formatAliases as Record<string, string>)[row[9].trim().toLowerCase()] ?? row[9];
      return row;
    }) : null;
}
export const serializeCategoryRules = (rows: string[][]) => rows.map((row) => row.join("\t")).join("\n");

/** Draft grammar editor only. Core preview remains authoritative for sport rules. */
export function CategorySchemeEditor({ value, busy, onApply, onDirtyChange }: { value: string; busy: boolean; onApply: (value: string) => void; onDirtyChange?: (dirty: boolean) => void }) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(value);
  const [invalid, setInvalid] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const rows = parseCategoryRules(draft);
  const dirty = draft !== value;
  useEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);
  function change(row: number, column: number, text: string) {
    if (!rows) return;
    const next = rows.map((fields, index) => index === row ? fields.map((field, i) => i === column ? text : field) : fields);
    if (column === 7 || column === 1) {
      const fields = next[row];
      if (fields[1] !== "individual" || !grammar.programmes.slice(0, 3).includes(fields[7])) fields[8] = "";
      if (fields[7] !== grammar.programmes[3]) { fields[9] = "standard"; fields[10] = "1"; }
      if (!grammar.programmes.slice(5).includes(fields[7])) fields[11] = "";
    }
    setDraft(serializeCategoryRules(next)); setInvalid(false);
  }
  const options = (column: number): [string, string][] | undefined => {
    if (column === 1) return ["individual", "team", "pair"].map((key) => [key, t(`categoryScheme.${key}`)]);
    if (column === 2) return [["M", t("categoryScheme.male")], ["F", t("categoryScheme.female")]];
    if (column === 5 || column === 6) return [["", t("categoryScheme.open")], ...Array.from({ length: 19 }, (_, i): [string, string] => [i < 10 ? `${10 - i} ${grammar.gup}` : `${i - 9} ${grammar.dan}`, i < 10 ? t("statistics.gup", { number: 10 - i }) : t("statistics.dan", { number: i - 9 })])];
    if (column === 7) return grammar.programmes.map((name, index) => [name, t(`secretary.programmes.${["standard", "fullLight", "lightLow", "tul", "traditional", "breaking", "powerMeter", "childPower", "specialTechnique"][index]}`)]);
    if (column === 9) return [["standard", t("categoryScheme.standard")], ["festival", t("categoryScheme.festival")]];
    if (column === 10) return [["1", "1"], ["2", "2"]];
    return undefined;
  };
  return <div ref={box} className="category-scheme-editor">
    <p>{t("categoryScheme.hint")}</p>
    {rows?.map((fields, row) => <fieldset key={row} disabled={busy} className="secretary-day">
      <legend>{t("categoryScheme.row", { number: row + 1 })}</legend>
      <div className="secretary-form-row">{keys.map((key, column) => {
        if ((column === 8 && (fields[1] !== "individual" || !grammar.programmes.slice(0, 3).includes(fields[7])))
          || ((column === 9 || column === 10) && fields[7] !== grammar.programmes[3])
          || (column === 11 && !grammar.programmes.slice(5).includes(fields[7]))) return null;
        const choices = options(column);
        return <label key={key}>{t(`categoryScheme.${key}`)} {row + 1}
          {choices ? <select value={fields[column]} onChange={(event) => change(row, column, event.target.value)}>
            {!choices.some(([value]) => value === fields[column]) && <option value={fields[column]}>{fields[column] || "—"}</option>}
            {choices.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select> : <input value={fields[column]} type={[3, 4, 11].includes(column) ? "number" : "text"}
            min={column === 4 ? Number(fields[3] || 0) : column === 11 ? 1 : 0} max={column === 11 ? 5 : 120}
            maxLength={column === 0 ? 160 : undefined} required={column === 0 || column === 3}
            onChange={(event) => change(row, column, event.target.value)} />}
        </label>;
      })}</div>
      {fields[8] && <p>{t("categoryScheme.weightHint", { limits: fields[8] })}</p>}
      <button type="button" className="secretary-button" disabled={busy} onClick={() => setDraft(serializeCategoryRules(rows.filter((_, index) => index !== row)))}>{t("categoryScheme.remove", { number: row + 1 })}</button>
    </fieldset>)}
    {!rows && <p role="alert">{t("categoryScheme.invalidColumns")}</p>}
    <button type="button" className="secretary-button" disabled={busy || !rows || rows.length >= 500} onClick={() => setDraft(serializeCategoryRules([...(rows ?? []), blank()]))}>{t("categoryScheme.add")}</button>
    <details><summary>{t("categoryScheme.advanced")}</summary>
      <p>{t("secretary.groupSettings.help")}</p>
      <label>{t("secretary.groupSettings.columns")}<textarea rows={5} disabled={busy} value={draft} onChange={(event) => { setDraft(event.target.value); setInvalid(false); }} /></label>
    </details>
    {invalid && <p role="alert">{t("categoryScheme.invalid")}</p>}
    <p role="status">{t(dirty ? "categoryScheme.pending" : "categoryScheme.current", { count: rows?.length ?? 0 })}</p>
    <div className="secretary-actions">
      <button type="button" className="secretary-button secretary-primary" disabled={busy || !dirty || !rows} onClick={() => {
        const invalidField = [...(box.current?.querySelectorAll<HTMLInputElement>("input") ?? [])].find((field) => !field.checkValidity());
        if (invalidField) { setInvalid(true); invalidField.reportValidity(); return; }
        onApply(draft); setInvalid(false);
      }}>{t("categoryScheme.apply")}</button>
      <button type="button" className="secretary-button" disabled={busy || !dirty} onClick={() => { setDraft(value); setInvalid(false); }}>{t("categoryScheme.cancel")}</button>
    </div>
  </div>;
}
