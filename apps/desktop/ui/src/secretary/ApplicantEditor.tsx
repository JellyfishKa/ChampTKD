import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryInput, SecretarySignupRow, SecretaryLdjRow, SecretaryLdjDiscipline } from "../api";
import references from "./affiliationReferences.json";

const affiliationFields = ["region", "district", "department", "federation", "club", "coach"] as const;
type AffiliationField = typeof affiliationFields[number];
const signupFields: (keyof SecretarySignupRow)[] = ["fullName", "birthDate", "sex", "sportQual", "techQual", "weight", "disciplines", "city", "region", "district", "department", "federation", "club", "coach", "medical"];
const ldjFields: (keyof SecretaryLdjRow)[] = ["document", "full_name", "birth_date", "sex", "sport_qual", "tech_qual", "weight", "department", "club", "coach"];
const programmes: [string, SecretaryLdjDiscipline][] = [["standard", { Sparring: "Standard" }], ["fullLight", { Sparring: "FullLight" }], ["lightLow", { Sparring: "LightLow" }], ["tul", "Tul"], ["traditional", "Traditional"], ["breaking", "Breaking"], ["powerMeter", "PowerMeter"], ["childPower", "ChildPower"], ["specialTechnique", "SpecialTechnique"]];
const fieldLabel = (field: string) => ({ full_name: "fullName", birth_date: "birthDate", sport_qual: "sportQual", tech_qual: "techQual" }[field] ?? field);
export const tidyAffiliation = (value: string) => value.trim().replace(/\s+/g, " ");

export function ApplicantEditor({ input, busy, onChange }: {
  input: SecretaryInput; busy: boolean; onChange: (patch: Partial<SecretaryInput>) => void;
}) {
  const { t } = useTranslation();
  const [sourceKey, setSourceKey] = useState("signup");
  const [rowIndex, setRowIndex] = useState(0);
  const [defaults, setDefaults] = useState<Record<AffiliationField, string>>({ region: "", district: "", department: "", federation: "", club: "", coach: "" });
  const [overwrite, setOverwrite] = useState(false);
  const signups = input.signupRows ?? [];
  const files = input.ldjFiles ?? [];
  const keyOf = (file: typeof files[number]) => JSON.stringify([file.id, file.source_name]);
  const selectedFileIndex = files.findIndex((item) => keyOf(item) === sourceKey);
  const source = selectedFileIndex < 0 ? "signup" : String(selectedFileIndex);
  const fileIndex = Number(source);
  const file = source === "signup" ? undefined : files[fileIndex];
  const rows = source === "signup" ? signups : file?.rows ?? [];
  const selected = rows[rowIndex];
  const fields = source === "signup" ? signupFields : ldjFields;
  const suggestions = (field: AffiliationField) => [...new Set([
    ...((field === "region" || field === "department" || field === "district") ? references[field] : []),
    ...signups.map((row) => row[field] ?? ""),
    ...files.flatMap((item) => field === "region" ? [item.region] : field === "district" || field === "federation" ? [] : item.rows.map((row) => row[field])),
  ].map(tidyAffiliation).filter(Boolean))].sort();
  const apply = () => {
    const value = (previous: string, field: AffiliationField) => defaults[field].trim() && (overwrite || !previous.trim()) ? tidyAffiliation(defaults[field]) : previous;
    if (source === "signup") {
      onChange({ signupRows: signups.map((row) => ({ ...row, ...Object.fromEntries(affiliationFields.filter((field) => field !== "federation" || row.federation !== undefined || defaults.federation.trim()).map((field) => [field, value(row[field] ?? "", field)])) })) });
    } else if (file) {
      onChange({ ldjFiles: files.map((item, index) => index !== fileIndex ? item : {
        ...item, region: value(item.region, "region"), rows: item.rows.map((row) => ({ ...row,
          department: value(row.department, "department"), club: value(row.club, "club"), coach: value(row.coach, "coach"),
        })),
      }) });
    }
  };
  const changeField = (field: string, value: string | [SecretaryLdjDiscipline, boolean][]) => {
    if (source === "signup") onChange({ signupRows: signups.map((row, index) => index === rowIndex ? { ...row, [field]: value } : row) });
    else onChange({ ldjFiles: files.map((item, index) => index === fileIndex ? { ...item, rows: item.rows.map((row, index) => index === rowIndex ? { ...row, [field]: value } : row) } : item) });
  };
  return <section className="secretary-panel" aria-labelledby="applicant-title">
    <h3 id="applicant-title">{t("secretary.applicant.title")}</h3>
    <label>{t("secretary.applicant.source")} <select value={source} disabled={busy} onChange={(e) => { setSourceKey(e.target.value === "signup" ? "signup" : keyOf(files[Number(e.target.value)])); setRowIndex(0); }}>
      <option value="signup">{t("secretary.applicant.signups", { count: signups.length })}</option>
      {files.map((item, index) => <option key={index} value={index}>{item.source_name || item.region} ({item.rows.length})</option>)}
    </select></label>
    <p>{t("secretary.applicant.hint")}</p>
    <div className="secretary-form-row">{affiliationFields.filter((field) => source === "signup" || (field !== "district" && field !== "federation")).map((field) => <label key={field}>
      {t(`secretary.applicant.${field}`)}<input value={defaults[field]} disabled={busy} list={`affiliation-${field}`} onChange={(e) => setDefaults({ ...defaults, [field]: e.target.value })} />
      <datalist id={`affiliation-${field}`}>{suggestions(field).map((value) => <option key={value} value={value} />)}</datalist>
    </label>)}</div>
    <label><input type="checkbox" disabled={busy} checked={overwrite} onChange={(e) => setOverwrite(e.target.checked)} /> {t("secretary.applicant.overwrite")}</label>
    <button type="button" className="secretary-button" disabled={busy || !rows.length || !Object.values(defaults).some((v) => v.trim())} onClick={apply}>{t("secretary.applicant.apply", { count: rows.length })}</button>
    {rows.length > 0 && <details><summary>{t("secretary.applicant.editRow")}</summary>
      <label>{t("secretary.mandate.athlete")} <select value={rowIndex} disabled={busy} onChange={(e) => setRowIndex(Number(e.target.value))}>
        {rows.map((row, index) => <option key={index} value={index}>{"fullName" in row ? row.fullName : row.full_name} ({index + 1})</option>)}
      </select></label>
      {selected && <div className="secretary-form-row">{fields.map((field) => <label key={field}>{t(`secretary.applicant.${fieldLabel(field)}`)}
        <input disabled={busy} value={String((selected as unknown as Record<string, unknown>)[field] ?? "")} onChange={(e) => changeField(field, e.target.value)} />
      </label>)}</div>}
      {source !== "signup" && selected && <fieldset disabled={busy}><legend>{t("secretary.applicant.disciplines")}</legend>
        {programmes.map(([key, discipline]) => {
          const current = (selected as SecretaryLdjRow).disciplines;
          return <label key={key}><input type="checkbox" checked={current.some(([item, enabled]) => enabled && JSON.stringify(item) === JSON.stringify(discipline))} onChange={(e) => changeField("disciplines", [...current.filter(([item]) => JSON.stringify(item) !== JSON.stringify(discipline)), [discipline, e.target.checked]])} /> {t(`secretary.programmes.${key}`)}</label>;
        })}
      </fieldset>}
    </details>}
  </section>;
}
