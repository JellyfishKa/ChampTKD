import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Dialog } from "../operator/Dialog";
import "./category-codes.css";

export type CategoryCodeDivision = { id: string; name: string; mat: number; code?: string | null };
type Codes = Record<string, string>;
type Issue = { id: string; kind: "format" | "mat" | "duplicate" | "overflow" };
const codePattern = /^[1-9](?:0[1-9]|[1-9][0-9])(?:0[1-9]|[1-9][0-9])$/;

function codeFor(division: CategoryCodeDivision, codes: Codes): string {
  return codes[division.id] ?? division.code ?? "";
}

export function validateCategoryCodes(divisions: CategoryCodeDivision[], codes: Codes = {}, persisted: CategoryCodeDivision[] = []): Issue[] {
  const issues: Issue[] = [];
  const seen = new Map<string, string>();
  for (const division of divisions) {
    const code = codeFor(division, codes);
    if (!code) continue;
    if (!codePattern.test(code)) { issues.push({ id: division.id, kind: "format" }); continue; }
    if (Number(code.slice(1, 3)) !== division.mat && !persisted.some((row) => row.id === division.id && row.code === code && row.mat === division.mat)) issues.push({ id: division.id, kind: "mat" });
    const first = seen.get(code);
    if (first) {
      if (!issues.some((issue) => issue.id === first && issue.kind === "duplicate")) issues.push({ id: first, kind: "duplicate" });
      issues.push({ id: division.id, kind: "duplicate" });
    } else seen.set(code, division.id);
  }
  return issues;
}

/** Codes follow visible plan order; counters are separate for every day and mat. */
export function numberCategoryCodes(divisions: CategoryCodeDivision[], codes: Codes = {}): { codes: Codes; issues: Issue[] } {
  const numbered: Codes = {};
  const issues: Issue[] = [];
  const counts = new Map<string, number>();
  for (const division of divisions) {
    const existing = codeFor(division, codes);
    const day = existing ? existing[0] : "1";
    if (!/^[1-9]$/.test(day)) { issues.push({ id: division.id, kind: "format" }); continue; }
    if (!Number.isInteger(division.mat) || division.mat < 1 || division.mat > 99) {
      issues.push({ id: division.id, kind: "mat" }); continue;
    }
    const prefix = day + String(division.mat).padStart(2, "0");
    const sequence = (counts.get(prefix) ?? 0) + 1;
    counts.set(prefix, sequence);
    if (sequence > 99) { issues.push({ id: division.id, kind: "overflow" }); continue; }
    numbered[division.id] = prefix + String(sequence).padStart(2, "0");
  }
  return { codes: issues.length ? codes : numbered, issues };
}

export function CategoryCodes({ divisions, codes = {}, persisted = [], onChange, busy }: {
  divisions: CategoryCodeDivision[];
  codes?: Codes;
  persisted?: CategoryCodeDivision[];
  onChange: (codes: Codes) => void;
  busy: boolean;
}) {
  const { t } = useTranslation();
  const [confirm, setConfirm] = useState(false);
  const [numberIssues, setNumberIssues] = useState<Issue[]>([]);
  const issues = [...validateCategoryCodes(divisions, codes, persisted), ...numberIssues];
  const update = (id: string, code: string) => { setNumberIssues([]); onChange({ ...codes, [id]: code }); };
  const assign = () => {
    const result = numberCategoryCodes(divisions, codes);
    setConfirm(false);
    setNumberIssues(result.issues);
    if (!result.issues.length) onChange(result.codes);
  };
  return <section className="category-codes" aria-labelledby="category-codes-title">
    <div className="secretary-panel-header"><h3 id="category-codes-title">{t("categoryCodes.title")}</h3>
      <button type="button" className="secretary-button" disabled={busy || !divisions.length} onClick={() => {
        if (divisions.some((division) => codeFor(division, codes))) setConfirm(true);
        else assign();
      }}>{t("categoryCodes.number")}</button>
    </div>
    <p className="secretary-muted">{t("categoryCodes.help")}</p>
    <p className="secretary-muted">{t("categoryCodes.saveHint")}</p>
    {issues.length > 0 && <p className="secretary-error" role="alert">{t("categoryCodes.fixErrors")}</p>}
    <div className="secretary-table-wrap"><table className="secretary-table category-codes-table">
      <thead><tr><th scope="col">{t("categoryCodes.category")}</th><th scope="col">{t("categoryCodes.day")}</th>
        <th scope="col">{t("categoryCodes.mat")}</th><th scope="col">{t("categoryCodes.code")}</th></tr></thead>
      <tbody>{divisions.map((division) => {
        const code = codeFor(division, codes);
        const errors = [...new Set(issues.filter((issue) => issue.id === division.id).map((issue) => issue.kind))];
        const errorId = `category-code-error-${division.id}`;
        return <tr key={division.id}><th scope="row">{division.name}</th><td>
          <select aria-label={t("categoryCodes.dayFor", { name: division.name })} disabled={busy} value={/^[1-9]/.test(code) ? code[0] : "1"} onChange={(event) => {
            const prefix = event.target.value + String(division.mat).padStart(2, "0");
            const occupied = new Set(divisions.filter((other) => other.id !== division.id).map((other) => codeFor(other, codes)));
            const preferred = prefix + (codePattern.test(code) ? code.slice(3) : "01");
            if (!occupied.has(preferred)) { update(division.id, preferred); return; }
            for (let number = 1; number <= 99; number += 1) {
              const candidate = prefix + String(number).padStart(2, "0");
              if (!occupied.has(candidate)) { update(division.id, candidate); return; }
            }
            setNumberIssues([{ id: division.id, kind: "overflow" }]);
          }}>{Array.from({ length: 9 }, (_, index) => <option key={index + 1} value={index + 1}>{index + 1}</option>)}</select>
        </td><td>{division.mat}</td><td>
          <input type="text" inputMode="numeric" aria-label={t("categoryCodes.codeFor", { name: division.name })} disabled={busy}
            aria-invalid={errors.length > 0} aria-describedby={errors.length ? errorId : undefined}
            value={code} placeholder="10101" onChange={(event) => update(division.id, event.target.value)} />
          {errors.length > 0 && <div id={errorId} className="category-code-errors">{errors.map((kind) => <p key={kind}>{t(`categoryCodes.errors.${kind}`)}</p>)}</div>}
        </td></tr>;
      })}</tbody>
    </table></div>
    {confirm && <Dialog title={t("categoryCodes.number")} onClose={() => setConfirm(false)} actions={[
      { label: t("categoryCodes.cancel"), onClick: () => setConfirm(false) },
      { label: t("categoryCodes.replace"), onClick: assign, tone: "main", disabled: busy },
    ]}><p>{t("categoryCodes.confirmReplace")}</p></Dialog>}
  </section>;
}
