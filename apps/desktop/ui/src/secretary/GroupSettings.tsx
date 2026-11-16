import { useTranslation } from "react-i18next";
import type { SecretaryInput } from "../api";

export function GroupSettings({ input, busy, onChange }: {
  input: SecretaryInput;
  busy: boolean;
  onChange: (input: SecretaryInput) => void;
}) {
  const { t } = useTranslation();
  function change(fields: Partial<SecretaryInput>) {
    onChange({ ...input, ...fields, groupEdits: undefined, bracketEdits: undefined, matByDivision: undefined, orderByDivision: undefined, reportingByDivision: undefined, categoryCodes: undefined });
  }
  return <fieldset disabled={busy} className="secretary-day">
    <legend>{t("secretary.groupSettings.title")}</legend>
    <div className="secretary-form-row">
      <label>{t("secretary.groupSettings.drawMode")}<select value={input.drawMode ?? "Spread"} onChange={(e) => change({ drawMode: e.target.value as SecretaryInput["drawMode"] })}>
        {["Spread", "Legacy"].map((value) => <option key={value} value={value}>{t(`secretary.groupSettings.${value}`)}</option>)}
      </select></label>
      <label>{t("secretary.groupSettings.separation")}<select value={input.separation ?? "Club"} onChange={(e) => change({ separation: e.target.value as SecretaryInput["separation"] })}>
        {["None", "Club", "Region", "ClubAndRegion", "Department", "District", "Coach"].map((value) => <option key={value} value={value}>{t(`secretary.groupSettings.${value}`)}</option>)}
      </select></label>
      <label>{t("secretary.groupSettings.age")}<select value={input.ageRule ?? "ByYear"} onChange={(e) => change({ ageRule: e.target.value as SecretaryInput["ageRule"] })}>
        {["ByYear", "FullYearsOnDate", "ItfMinusOne"].map((value) => <option key={value} value={value}>{t(`secretary.groupSettings.${value}`)}</option>)}
      </select></label>
      <label>{t("secretary.groupSettings.third")}<select value={input.tiedThird ?? "ShareTwoBronzes"} onChange={(e) => change({ tiedThird: e.target.value as SecretaryInput["tiedThird"] })}>
        {["ShareTwoBronzes", "Reround"].map((value) => <option key={value} value={value}>{t(`secretary.groupSettings.${value}`)}</option>)}
      </select></label>
      <label>{t("secretary.groupSettings.pairQuota")}<select value={input.pairQuota ?? ""} onChange={(e) => change({ pairQuota: e.target.value ? e.target.value as SecretaryInput["pairQuota"] : undefined })}>
        {["", "one", "two", "russiancup"].map((value) => <option key={value} value={value}>{t(`secretary.groupSettings.pairQuota${value || "Off"}`)}</option>)}
      </select></label>
    </div>
    <label>{t("secretary.groupSettings.endDate")}<input type="date" value={input.endDate ? `${input.endDate.year}-${String(input.endDate.month).padStart(2, "0")}-${String(input.endDate.day).padStart(2, "0")}` : ""} onChange={(e) => {
      const [year, month, day] = e.target.value.split("-").map(Number);
      change({ endDate: year && month && day ? { year, month, day } : undefined });
    }} /></label>
    <label>{t("secretary.groupSettings.template")}<select value={input.legacySchemeId ?? 0} onChange={(e) => change({ legacySchemeId: Number(e.target.value) || undefined, categoryRules: "" })}>
      {[0, 20, 2201, 2129, 3256].map((id) => <option key={id} value={id}>{t(`secretary.groupSettings.templates.${id}`)}</option>)}
    </select></label>
    <details><summary>{t("secretary.groupSettings.custom")}</summary>
      <p>{t("secretary.groupSettings.help")}</p>
      <label>{t("secretary.groupSettings.columns")}<textarea rows={5} value={input.categoryRules ?? ""} onChange={(e) => change({ categoryRules: e.target.value, legacySchemeId: undefined })} /></label>
      <button type="button" className="secretary-button" onClick={() => change({ categoryRules: t("secretary.groupSettings.exampleRows"), legacySchemeId: undefined })}>{t("secretary.groupSettings.example")}</button>
      <button type="button" className="secretary-button" onClick={() => change({ categoryRules: "", legacySchemeId: undefined })}>{t("secretary.groupSettings.standard")}</button>
    </details>
  </fieldset>;
}
