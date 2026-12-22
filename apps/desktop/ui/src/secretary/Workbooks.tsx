import { useTranslation } from "react-i18next";
import { useEffect, useState } from "react";
import { Dialog } from "../operator/Dialog";
import type { SecretarySignupRow, SecretaryWorkbook, SecretaryWorkbookImport } from "../api";

export type LdjWorkbook = Extract<SecretaryWorkbook, { kind: "ldj" }>;

export function Workbooks({ busy, signups, ldjFiles, onImport, onExport, onClearSignups, onRemoveLdj, onSaveWeights, onReplaceSignup, onRemoveSignup, onWeightDirtyChange }: {
  busy: boolean;
  signups: SecretarySignupRow[];
  ldjFiles: LdjWorkbook["data"][];
  onImport: (kind: SecretaryWorkbookImport["kind"]) => void;
  onExport: (workbook: SecretaryWorkbook) => void;
  onClearSignups: () => void;
  onRemoveLdj: (index: number) => void;
  onSaveWeights?: (weights: Record<number, string>) => void;
  onWeightDirtyChange?: (dirty: boolean) => void;
  onReplaceSignup: (source: string) => void;
  onRemoveSignup: (source: string) => void;
}) {
  const { t } = useTranslation();
  const [remove, setRemove] = useState<(() => void) | null>(null);
  const [weightDraft, setWeightDraft] = useState<Record<string, { value: string; checked: boolean }>>({});
  const rowKey = (row: SecretarySignupRow) => JSON.stringify([row.sourceFile ?? "", row.rowNo, row.fullName, row.birthDate]);
  const changes: Record<number, string> = {};
  signups.forEach((row, index) => {
    const entry = weightDraft[rowKey(row)];
    if (entry && entry.value.trim() !== row.weight.trim()) {
      changes[index] = entry.value.trim();
    }
  });
  const weightDirty = Object.keys(changes).length > 0;
  useEffect(() => { onWeightDirtyChange?.(weightDirty); }, [onWeightDirtyChange, weightDirty]);
  const invalidWeight = (value: string) => value !== "" && (
    !/^\d+(?:[.,]\d{1,3})?$/.test(value) || Number(value.replace(",", ".")) <= 0 || Number(value.replace(",", ".")) > 300
  );
  const hasInvalidWeight = Object.values(changes).some(invalidWeight);
  const showWeightError = Object.entries(changes).some(([index, value]) => {
    const row = signups[Number(index)];
    return row && weightDraft[rowKey(row)]?.checked && invalidWeight(value);
  });
  const hasWeightCategories = signups.some((row) => row.weightCategory);
  const signupFiles = [...new Set(signups.flatMap((row) => row.sourceFile ? [row.sourceFile] : []))];
  const blankLdj: LdjWorkbook = { kind: "ldj", data: { id: 0, source_name: "", region: "", rows: [] } };
  return (
    <section className="secretary-panel" aria-labelledby="secretary-workbooks">
      <h2 id="secretary-workbooks">{t("secretary.workbooks.title")}</h2>
      <div className="secretary-actions">
        <button type="button" className="secretary-button" disabled={busy} onClick={() => onImport("signup")}>{t("secretary.workbooks.importSignup")}</button>
        <button type="button" className="secretary-button" disabled={busy} onClick={() => onExport({ kind: "signup", data: [] })}>{t("secretary.workbooks.blankSignup")}</button>
      </div>
      <details className="secretary-option">
        <summary>{t("secretaryFlow.extra")}</summary>
        <div className="secretary-actions">
        <button type="button" className="secretary-button" disabled={busy || !signups.length} onClick={() => onExport({ kind: "signup", data: signups })}>{t("secretary.workbooks.exportSignup")}</button>
      </div>
      <div className="secretary-actions">
        <button type="button" className="secretary-button" disabled={busy} onClick={() => onImport("ldj")}>{t("secretary.workbooks.importLdj")}</button>
        <button type="button" className="secretary-button" disabled={busy} onClick={() => onExport(blankLdj)}>{t("secretary.workbooks.blankLdj")}</button>
      </div>
      </details>
      {signups.length > 0 && <>
        {signupFiles.map((source) => <div className="secretary-actions" key={source}>
          <span>{source} · {t("secretary.workbooks.signupCount", { count: signups.filter((row) => row.sourceFile === source).length })}</span>
          <button type="button" className="secretary-button" disabled={busy} onClick={() => onReplaceSignup(source)}>{t("secretary.workbooks.replaceSignup")}</button>
          <button type="button" className="secretary-button" disabled={busy} onClick={() => setRemove(() => () => onRemoveSignup(source))}>{t("secretary.workbooks.removeSignup")}</button>
        </div>)}
        <div className="secretary-actions">
          <p role="status">{t("secretary.workbooks.signupCount", { count: signups.length })}</p>
          <button type="button" className="secretary-button" disabled={busy} onClick={() => setRemove(() => onClearSignups)}>{t("secretary.workbooks.clearSignup")}</button>
        </div>
        {onSaveWeights && <p id="signup-weight-hint">{t("secretary.workbooks.weightBatchHint")}</p>}
        <div className="secretary-import-table">
          <table className="secretary-table">
            <thead><tr><th>{t("secretary.mandate.athlete")}</th><th>{t("secretary.mandate.club")}</th>{hasWeightCategories && <th>{t("secretary.workbooks.weightCategory")}</th>}<th>{t("secretary.mandate.weight")}</th></tr></thead>
            <tbody>{signups.map((row, index) => {
              const key = rowKey(row);
              const draft = weightDraft[key];
              return <tr key={key}>
              <th scope="row">{row.fullName}</th><td>{row.club}</td>{hasWeightCategories && <td>{row.weightCategory || "—"}</td>}<td>{onSaveWeights
                ? <input type="text" inputMode="decimal" aria-label={t("secretary.workbooks.weightFor", { name: row.fullName })}
                    aria-describedby="signup-weight-hint" aria-invalid={draft?.checked && invalidWeight(changes[index] ?? "") || undefined}
                    disabled={busy} value={draft ? draft.value : row.weight}
                    onChange={(event) => {
                      const value = event.target.value;
                      setWeightDraft((current) => ({ ...current, [key]: { value, checked: current[key]?.checked ?? false } }));
                    }}
                    onBlur={() => setWeightDraft((current) => current[key] ? { ...current, [key]: { ...current[key], checked: true } } : current)} />
                : row.weight || "—"}</td>
            </tr>;
            })}</tbody>
          </table>
        </div>
        {showWeightError && <p role="alert" className="secretary-error">{t("secretary.workbooks.weightBatchError")}</p>}
        {onSaveWeights && <button type="button" className="secretary-button"
          disabled={busy || hasInvalidWeight || !weightDirty}
          onClick={() => onSaveWeights(changes)}>
          {t("secretary.workbooks.saveWeights")}
        </button>}
      </>}
      {ldjFiles.map((file, index) => <div className="secretary-actions" key={`${file.source_name}-${index}`}>
        <span>{file.source_name || file.region} · {t("secretary.workbooks.ldjCount", { count: file.rows.length })}</span>
        <button type="button" className="secretary-button" disabled={busy} onClick={() => onExport({ kind: "ldj", data: file })}>{t("secretary.workbooks.exportLdj")}</button>
        <button type="button" className="secretary-button" disabled={busy} onClick={() => setRemove(() => () => onRemoveLdj(index))}>{t("secretary.workbooks.removeLdj")}</button>
      </div>)}
      {remove && <Dialog title={t("secretaryUx.removeImport")} onClose={() => setRemove(null)} actions={[
        { label: t("secretary.privateExport.cancel"), onClick: () => setRemove(null) },
        { label: t("secretaryUx.remove"), tone: "danger", onClick: () => { remove(); setRemove(null); } },
      ]}><p>{t("secretaryUx.removeImportHint")}</p></Dialog>}
    </section>
  );
}
