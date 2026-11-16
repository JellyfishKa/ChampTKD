import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryWorkbookImport } from "../api";
import { registeredSecretaryWorkbooks } from "../api";

export function RegisteredForms({ busy, onExport }: { busy: boolean; onExport: (form: SecretaryWorkbookImport) => void }) {
  const { t } = useTranslation();
  const [forms, setForms] = useState<SecretaryWorkbookImport[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState(false);
  const prepare = async (kind: SecretaryWorkbookImport["kind"]) => {
    setLoading(true); setError(false);
    try { setForms(await registeredSecretaryWorkbooks(kind)); }
    catch { setError(true); }
    finally { setLoading(false); }
  };
  return <section className="secretary-panel">
    <h3>{t("secretary.workbooks.registeredTitle")}</h3>
    <p>{t("secretary.workbooks.registeredHint")}</p>
    <div className="secretary-actions">
      <button type="button" className="secretary-button" disabled={busy || loading} onClick={() => void prepare("signup")}>{t("secretary.workbooks.registeredSignup")}</button>
      <button type="button" className="secretary-button" disabled={busy || loading} onClick={() => void prepare("ldj")}>{t("secretary.workbooks.registeredLdj")}</button>
    </div>
    {error && <p role="alert">{t("secretary.errors.failed")}</p>}
    {forms.map((form, index) => <div className="secretary-actions" key={index}>
      <span>{form.kind === "ldj" ? form.data.source_name : t("secretary.workbooks.registeredSignup")}</span>
      <button type="button" className="secretary-button" disabled={busy || loading} onClick={() => onExport(form)}>{t("secretary.privateExport.confirm")}</button>
    </div>)}
  </section>;
}
