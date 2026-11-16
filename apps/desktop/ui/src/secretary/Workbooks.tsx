import { useTranslation } from "react-i18next";
import { useState } from "react";
import { Dialog } from "../operator/Dialog";
import type { SecretarySignupRow, SecretaryWorkbook, SecretaryWorkbookImport } from "../api";

export type LdjWorkbook = Extract<SecretaryWorkbook, { kind: "ldj" }>;

export function Workbooks({ busy, signups, ldjFiles, onImport, onExport, onClearSignups, onRemoveLdj }: {
  busy: boolean;
  signups: SecretarySignupRow[];
  ldjFiles: LdjWorkbook["data"][];
  onImport: (kind: SecretaryWorkbookImport["kind"]) => void;
  onExport: (workbook: SecretaryWorkbook) => void;
  onClearSignups: () => void;
  onRemoveLdj: (index: number) => void;
}) {
  const { t } = useTranslation();
  const [remove, setRemove] = useState<(() => void) | null>(null);
  const blankLdj: LdjWorkbook = { kind: "ldj", data: { id: 0, source_name: "", region: "", rows: [] } };
  return (
    <section className="secretary-panel" aria-labelledby="secretary-workbooks">
      <h2 id="secretary-workbooks">{t("secretary.workbooks.title")}</h2>
      <div className="secretary-actions">
        <button type="button" className="secretary-button" disabled={busy} onClick={() => onImport("signup")}>{t("secretary.workbooks.importSignup")}</button>
        <button type="button" className="secretary-button" disabled={busy} onClick={() => onExport({ kind: "signup", data: [] })}>{t("secretary.workbooks.blankSignup")}</button>
        <button type="button" className="secretary-button" disabled={busy || !signups.length} onClick={() => onExport({ kind: "signup", data: signups })}>{t("secretary.workbooks.exportSignup")}</button>
      </div>
      <div className="secretary-actions">
        <button type="button" className="secretary-button" disabled={busy} onClick={() => onImport("ldj")}>{t("secretary.workbooks.importLdj")}</button>
        <button type="button" className="secretary-button" disabled={busy} onClick={() => onExport(blankLdj)}>{t("secretary.workbooks.blankLdj")}</button>
      </div>
      {signups.length > 0 && <>
        <div className="secretary-actions">
          <p role="status">{t("secretary.workbooks.signupCount", { count: signups.length })}</p>
          <button type="button" className="secretary-button" disabled={busy} onClick={() => setRemove(() => onClearSignups)}>{t("secretary.workbooks.clearSignup")}</button>
        </div>
        <div className="secretary-import-table">
          <table className="secretary-table">
            <thead><tr><th>{t("secretary.mandate.athlete")}</th><th>{t("secretary.mandate.club")}</th><th>{t("secretary.mandate.weight")}</th></tr></thead>
            <tbody>{signups.map((row, index) => <tr key={`${row.fullName}-${index}`}>
              <th scope="row">{row.fullName}</th><td>{row.club}</td><td>{row.weight || "—"}</td>
            </tr>)}</tbody>
          </table>
        </div>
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
