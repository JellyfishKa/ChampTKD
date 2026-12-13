import workbookFields from "./workbook-fields.json";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { importMappedSecretaryWorkbook, type SecretaryWorkbookImport, type SecretaryWorkbookPreview } from "../api";
import { Dialog } from "../operator/Dialog";

const { signupFields, ldjFields } = workbookFields;
const aliases: Record<string, string[]> = workbookFields.headerAliases;
const normal = (value: string) => value.toLowerCase().replace(/[\s.,:()№/—–_-]/g, "");
function matchesHeader(label: string, value: string) {
  const key = normal(value);
  return normal(label) === key || aliases[label]?.some((alias) => normal(alias) === key);
}
function suggested(rows: Record<string, Record<string, string>>) {
  const keys = Object.keys(rows);
  return Number(keys.find((key) => Object.values(rows[key]).some((value) => matchesHeader(workbookFields.name, value))) ?? keys[0] ?? 0);
}
function mapped(header: Record<string, string>, fields: string[]) {
  return Object.fromEntries(fields.flatMap((label) => {
    const column = Object.entries(header).find(([, value]) => matchesHeader(label, value));
    return column ? [[label, Number(column[0])]] : [];
  }));
}

export function WorkbookMapping({ workbook, kind, busy, error, onClose, onImport, onReload }: {
  workbook: SecretaryWorkbookPreview;
  kind: "signup" | "ldj";
  busy: boolean;
  error: string | null;
  onClose: () => void;
  onReload: () => void;
  onImport: (action: () => Promise<SecretaryWorkbookImport>) => void;
}) {
  const { t } = useTranslation();
  const fields = kind === "signup" ? signupFields : ldjFields;
  const [sheet, setSheet] = useState(0);
  const [headerRow, setHeaderRow] = useState(() => suggested(workbook.sheets[0]?.rows ?? {}));
  const [mapping, setMapping] = useState<Record<string, number>>(() => mapped(workbook.sheets[0]?.rows[headerRow] ?? {}, fields));
  const [region, setRegion] = useState("");
  const rows = workbook.sheets[sheet]?.rows ?? {};
  const isTeamSignup = kind === "signup" && rows[0]?.[0] === workbookFields.teamSignupMarker;
  const columns = [...new Set(Object.values(rows).flatMap((row) => Object.keys(row).map(Number)))].sort((a, b) => a - b);
  const sample = Object.entries(rows).filter(([index]) => Number(index) > headerRow).slice(0, 5);
  const failedLine = error?.match(/\b(\d+)\b/)?.[1];
  const failedRow = failedLine ? rows[Number(failedLine) - 1] : undefined;
  const required = kind === "signup" ? workbookFields.requiredSignup : workbookFields.requiredLdj;
  const values = Object.values(mapping);
  const missing = required.filter((field) => mapping[field] === undefined && !(field === workbookFields.requiredSignup[2] && kind === "signup" && workbookFields.programmes.some((name) => mapping[name] !== undefined)));
  const ready = required.every((field) => mapping[field] !== undefined || (field === workbookFields.requiredSignup[2] && kind === "signup" && workbookFields.programmes.some((name) => mapping[name] !== undefined))) && new Set(values).size === values.length;
  const reload = { label: t("secretary.workbooks.reload"), onClick: onReload, disabled: busy };
  if (isTeamSignup) {
    const problems = error?.replace(/^secretary\.errors\.teamSignup:\s*/, "").split("\n").filter(Boolean) ?? [];
    return <Dialog title={t("secretary.mapping.title")} onClose={busy ? () => {} : onClose} actions={[
      { label: t("secretary.mapping.cancel"), onClick: onClose, disabled: busy },
      reload,
      { label: t("secretary.mapping.apply"), disabled: busy, onClick: () => onImport(() => importMappedSecretaryWorkbook(workbook, sheet, 5, {}, "", kind)) },
    ]}>
      <p>{workbook.sourceName}</p>
      {problems.length > 0 && <div role="alert" className="secretary-error">
        <ul>{problems.map((problem, index) => <li key={index}>{problem}</li>)}</ul>
      </div>}
    </Dialog>;
  }
  return <Dialog title={t("secretary.mapping.title")} onClose={busy ? () => {} : onClose} actions={[
    { label: t("secretary.mapping.cancel"), onClick: onClose, disabled: busy },
    reload,
    { label: t("secretary.mapping.apply"), disabled: busy || !ready, onClick: () => onImport(() => importMappedSecretaryWorkbook(workbook, sheet, headerRow, mapping, region, kind)) },
  ]}>
    <p>{workbook.sourceName} · {t("secretary.mapping.help")}</p>
    {error && <p role="alert" className="secretary-error">{error}</p>}
    {failedRow && <p className="secretary-error">{failedLine}: {Object.values(failedRow).join(" · ")}</p>}
    {missing.length > 0 && <p role="status">{t("secretaryUx.mappingMissing", { fields: missing.join(", ") })}</p>}
    <fieldset disabled={busy}>
      <label>{t("secretary.mapping.sheet")}<select value={sheet} onChange={(e) => {
        const next = Number(e.target.value); const header = suggested(workbook.sheets[next].rows);
        setSheet(next); setHeaderRow(header); setMapping(mapped(workbook.sheets[next].rows[header] ?? {}, fields));
      }}>{workbook.sheets.map((item, index) => <option key={index} value={index}>{item.name}</option>)}</select></label>
      <label>{t("secretary.mapping.header")}<select value={headerRow} onChange={(e) => {
        const next = Number(e.target.value); setHeaderRow(next); setMapping(mapped(rows[next] ?? {}, fields));
      }}>{Object.keys(rows).map((index) => <option key={index} value={index}>{Number(index) + 1}: {Object.values(rows[index]).slice(0, 3).join(" · ")}</option>)}</select></label>
      {kind === "ldj" && <label>{t("secretary.mapping.region")}<input value={region} onChange={(e) => setRegion(e.target.value)} /></label>}
      <div className="secretary-table-wrap"><table className="secretary-table"><thead><tr><th>{t("secretary.mapping.field")}</th><th>{t("secretary.mapping.column")}</th><th>{t("secretary.mapping.example")}</th></tr></thead><tbody>
        {fields.map((field) => <tr key={field}><th><label htmlFor={`map-${field}`}>{field}{required.includes(field) ? " *" : ""}</label></th><td>
          <select id={`map-${field}`} aria-required={required.includes(field)} value={mapping[field] ?? ""} onChange={(e) => { const next = { ...mapping }; if (e.target.value === "") delete next[field]; else next[field] = Number(e.target.value); setMapping(next); }}>
            <option value="">{t("secretary.mapping.skip")}</option>
            {columns.map((column) => <option key={column} value={column} disabled={values.includes(column) && mapping[field] !== column}>{column + 1}: {rows[headerRow]?.[column] ?? "—"}</option>)}
          </select></td><td>{mapping[field] === undefined ? "—" : sample.map(([, row]) => row[mapping[field]]).filter(Boolean).slice(0, 2).join("; ") || "—"}</td></tr>)}
      </tbody></table></div>
      <p>{t("secretary.mapping.preview")}</p>
      <div className="secretary-table-wrap"><table className="secretary-table"><tbody>{sample.map(([rowNo, row]) => <tr key={rowNo}><th>{Number(rowNo) + 1}</th>{columns.map((column) => <td key={column}>{row[column] ?? ""}</td>)}</tr>)}</tbody></table></div>
    </fieldset>
  </Dialog>;
}
