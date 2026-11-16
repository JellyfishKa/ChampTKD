import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { registeredSecretaryWorkbooks, type SecretaryEntryCorrection, type SecretarySignupRow } from "../api";

const fields: (keyof SecretarySignupRow)[] = ["fullName", "birthDate", "sex", "sportQual", "techQual", "tulQual", "weight", "disciplines", "city", "region", "district", "department", "club", "coach"];

export function SavedEntryEditor({ busy, onSave }: { busy: boolean; onSave: (payload: SecretaryEntryCorrection) => Promise<boolean> }) {
  const { t } = useTranslation();
  const [rows, setRows] = useState<SecretarySignupRow[]>([]);
  const [documents, setDocuments] = useState<Record<number, string>>({});
  const [selected, setSelected] = useState<number | null>(null);
  const [row, setRow] = useState<SecretarySignupRow | null>(null);
  const [document, setDocument] = useState("");
  const [source, setSource] = useState<"mandate" | "email">("email");
  const [paid, setPaid] = useState(false);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let cancelled = false;
    void Promise.all([registeredSecretaryWorkbooks("signup"), registeredSecretaryWorkbooks("ldj")]).then(([signup, ldj]) => {
      if (cancelled) return;
      const list = signup.flatMap((form) => form.kind === "signup" ? form.data : []);
      const ldjRows = ldj.flatMap((form) => form.kind === "ldj" ? form.data.rows : []);
      setRows(list);
      const documents = Object.fromEntries(list.map((row) => [row.rowNo, ldjRows.find((item) => item.full_name === row.fullName && item.birth_date === row.birthDate && item.sex === row.sex)?.document ?? ""]));
      setDocuments(documents);
      setSelected(list[0]?.rowNo ?? null); setRow(list[0] ?? null); setDocument(documents[list[0]?.rowNo] ?? "");
    }).catch(() => { if (!cancelled) setFailed(true); });
    return () => { cancelled = true; };
  }, []);
  return <section className="secretary-panel">
    <h3>{t("secretary.applicant.savedTitle")}</h3>
    <p>{t("secretary.applicant.savedHint")}</p>
    {failed && <p role="alert">{t("secretary.errors.failed")}</p>}
    {row && <form className="secretary-form" onSubmit={(event) => { event.preventDefault(); if (selected != null) void onSave({ entryId: selected, row, document, source, paid }); }}>
      <label>{t("secretary.mandate.athlete")} <select disabled={busy} value={selected ?? ""} onChange={(e) => {
        const id = Number(e.target.value); setSelected(id); setRow(rows.find((row) => row.rowNo === id) ?? null); setDocument(documents[id] ?? "");
      }}>{rows.map((row) => <option value={row.rowNo} key={row.rowNo}>{row.fullName} · {row.birthDate}</option>)}</select></label>
      <div className="secretary-form-row">{fields.map((field) => <label key={field}>{t(`secretary.applicant.${field}`)}
        <input disabled={busy} value={String(row[field] ?? "")} onChange={(e) => setRow({ ...row, [field]: e.target.value })} />
      </label>)}<label>{t("secretary.applicant.document")}<input disabled={busy} value={document} onChange={(e) => setDocument(e.target.value)} /></label></div>
      <label>{t("secretary.mandate.source")} <select disabled={busy} value={source} onChange={(e) => { setSource(e.target.value as "email" | "mandate"); setPaid(e.target.value === "mandate"); }}>
        <option value="email">{t("secretary.mandate.sourceEmail")}</option><option value="mandate">{t("secretary.mandate.sourceMandate")}</option>
      </select></label>
      <label><input disabled={busy} type="checkbox" checked={paid} onChange={(e) => setPaid(e.target.checked)} />{t("secretary.mandate.paid")}</label>
      <button className="secretary-button" disabled={busy}>{t("secretary.mandate.apply")}</button>
    </form>}
  </section>;
}
