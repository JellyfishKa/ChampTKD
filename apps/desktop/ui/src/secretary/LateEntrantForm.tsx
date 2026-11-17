import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { SecretarySignupRow } from "../api";
import { Dialog } from "../operator/Dialog";

export function LateEntrantForm({ busy, onAdd }: { busy: boolean; onAdd: (row: SecretarySignupRow) => void }) {
  const { t } = useTranslation();
  const [opened, setOpened] = useState(false);
  const [row, setRow] = useState<SecretarySignupRow>({ rowNo: 1, fullName: "", birthDate: "", sex: "M", sportQual: "", techQual: "", weight: "", disciplines: "", city: "", region: "", district: "", department: "", club: "", coach: "", medical: "" });
  const valid = row.fullName.trim() && row.birthDate && row.techQual.trim() && (row.club.trim() || row.region.trim());
  return <>
    <button className="secretary-button" type="button" disabled={busy} onClick={() => setOpened(true)}>{t("secretary.groupEditor.newEntrant")}</button>
    {opened && <Dialog title={t("secretary.groupEditor.newEntrant")} onClose={() => setOpened(false)} actions={[
      { label: t("secretary.privateExport.cancel"), onClick: () => setOpened(false) },
    ]}>
      <p>{t("secretary.groupEditor.newEntrantHint")}</p>
      <form onSubmit={(e) => { e.preventDefault(); if (valid && !busy) { onAdd(row); setOpened(false); } }}>
        {(["fullName", "birthDate", "techQual", "weight", "club", "region", "coach"] as const).map((field) => <label key={field}>{t(`secretary.groupEditor.fields.${field}`)}{" "}
          <input type={field === "birthDate" ? "date" : "text"} value={row[field]} required={["fullName", "birthDate", "techQual"].includes(field)} disabled={busy} maxLength={160} onChange={(e) => setRow({ ...row, [field]: e.target.value })} />
        </label>)}
        <label>{t("secretary.groupEditor.fields.sex")}{" "}<select value={row.sex} disabled={busy} onChange={(e) => setRow({ ...row, sex: e.target.value })}><option value="M">{t("secretary.groupEditor.male")}</option><option value="F">{t("secretary.groupEditor.female")}</option></select></label>
        <p>{t("secretary.groupEditor.confirmBody")}</p>
        <button className="secretary-button" type="submit" disabled={busy || !valid}>{t("secretary.groupEditor.add")}</button>
      </form>
    </Dialog>}
  </>;
}
