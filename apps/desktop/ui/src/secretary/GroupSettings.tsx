import { useTranslation } from "react-i18next";
import { useCallback, useState } from "react";
import type { SecretaryInput } from "../api";
import { Dialog } from "../operator/Dialog";
import { CategorySchemeEditor } from "./CategorySchemeEditor";

export function GroupSettings({ input, busy, onChange, onDirtyChange }: {
  input: SecretaryInput;
  busy: boolean;
  onChange: (input: SecretaryInput) => void;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const { t } = useTranslation();
  const [pending, setPending] = useState<SecretaryInput | null>(null);
  const [showCustom, setShowCustom] = useState(Boolean(input.categoryRules));
  const [editorDirty, setEditorDirty] = useState(false);
  const [revision, setRevision] = useState(0);
  const editorChanged = useCallback((dirty: boolean) => { setEditorDirty(dirty); onDirtyChange?.(dirty); }, [onDirtyChange]);
  function change(fields: Partial<SecretaryInput>, fromEditor = false) {
    const drawOnly = Object.keys(fields).every((key) => key === "drawMode" || key === "separation");
    const next = drawOnly ? { ...input, ...fields, bracketEdits: undefined }
      : { ...input, ...fields, groupEdits: undefined, bracketEdits: undefined, matByDivision: undefined, orderByDivision: undefined, reportingByDivision: undefined, categoryCodes: undefined };
    const hasAdjustments = input.bracketEdits?.length || (!drawOnly && (input.groupEdits?.length || Object.keys(input.matByDivision ?? {}).length || Object.keys(input.categoryCodes ?? {}).length || Object.keys(input.orderByDivision ?? {}).length || Object.keys(input.reportingByDivision ?? {}).length));
    const replacesRules = input.categoryRules?.trim() && fields.categoryRules !== undefined && fields.categoryRules !== input.categoryRules;
    if (hasAdjustments || replacesRules || (editorDirty && !fromEditor)) setPending(next);
    else commit(next);
  }
  function commit(next: SecretaryInput) {
    onChange(next); setShowCustom(Boolean(next.categoryRules)); setPending(null); setRevision((value) => value + 1); editorChanged(false);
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
    <label>{t("secretary.groupSettings.template")}<select value={showCustom || input.categoryRules ? "custom" : input.legacySchemeId ?? 0} onChange={(e) => {
      if (e.target.value === "custom") setShowCustom(true);
      else change({ legacySchemeId: Number(e.target.value) || undefined, categoryRules: "" });
    }}>
      {[0, 20, 2201, 2129, 3256].map((id) => <option key={id} value={id}>{t(`secretary.groupSettings.templates.${id}`)}</option>)}
      <option value="custom">{t("secretaryUx.customActive")}</option>
    </select></label>
    <details open={showCustom || Boolean(input.categoryRules)} onToggle={(event) => setShowCustom(event.currentTarget.open)}><summary>{t("secretary.groupSettings.custom")}</summary>
      <CategorySchemeEditor key={`${revision}:${input.categoryRules ?? ""}`} value={input.categoryRules ?? ""} busy={busy} onDirtyChange={editorChanged} onApply={(categoryRules) => change({ categoryRules, legacySchemeId: undefined }, true)} />
      <button type="button" className="secretary-button" onClick={() => change({ categoryRules: t("secretary.groupSettings.exampleRows"), legacySchemeId: undefined })}>{t("secretary.groupSettings.example")}</button>
      <button type="button" className="secretary-button" onClick={() => change({ categoryRules: "", legacySchemeId: undefined })}>{t("secretary.groupSettings.standard")}</button>
    </details>
    {pending && <Dialog title={t("secretaryUx.resetSettings")} onClose={() => setPending(null)} actions={[
      { label: t("secretary.privateExport.cancel"), onClick: () => setPending(null) },
      { label: t("secretaryUx.apply"), onClick: () => commit(pending) },
    ]}><p>{t("secretaryUx.resetHint")}</p>{input.categoryRules && <p>{t("secretaryUx.replaceRulesHint")}</p>}</Dialog>}
  </fieldset>;
}
