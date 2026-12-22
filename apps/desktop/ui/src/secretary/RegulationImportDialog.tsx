import { useRef, useState, type ChangeEvent } from "react";
import { useTranslation } from "react-i18next";
import type { SecretaryInput } from "../api";
import { Dialog } from "../operator/Dialog";
import { defaultDayPlan } from "./DayEstimate";
import {
  extractDocxText,
  extractPdfText,
  parseRegulationText,
  type ParsedRegulation,
  type SecretaryDate,
} from "./regulationParser";

function dateToInput(d?: SecretaryDate): string {
  if (!d) return "";
  return `${d.year}-${String(d.month).padStart(2, "0")}-${String(d.day).padStart(2, "0")}`;
}

function inputToDate(raw: string): SecretaryDate | undefined {
  const [year, month, day] = raw.split("-").map(Number);
  return year && month && day ? { year, month, day } : undefined;
}

export function RegulationImportDialog({
  current,
  onClose,
  onApply,
}: {
  current: SecretaryInput;
  onClose: () => void;
  onApply: (patch: Partial<SecretaryInput>) => void;
}) {
  const { t } = useTranslation();
  const [rawText, setRawText] = useState("");
  const [fileError, setFileError] = useState("");
  const [busy, setBusy] = useState(false);
  const [parsed, setParsed] = useState<ParsedRegulation | null>(null);

  // Editable draft values prefilled from parsed regulation or sensible defaults.
  const [name, setName] = useState(current.name);
  const [dateStr, setDateStr] = useState(dateToInput(current.date));
  const [endDateStr, setEndDateStr] = useState(dateToInput(current.endDate));
  const [ageRule, setAgeRule] = useState<NonNullable<SecretaryInput["ageRule"]>>(current.ageRule ?? "ByYear");
  const [tiedThird, setTiedThird] = useState<NonNullable<SecretaryInput["tiedThird"]>>(current.tiedThird ?? "ShareTwoBronzes");
  const [separation, setSeparation] = useState<NonNullable<SecretaryInput["separation"]>>(current.separation ?? "Hierarchy");
  const [templateFallback, setTemplateFallback] = useState<number>(current.legacySchemeId ?? 0);

  const [fromPdf, setFromPdf] = useState(false);
  const parseRequestRef = useRef(0);

  function runParse(text: string, isPdf = false, yearOverride?: number) {
    setFromPdf(isPdf);
    const result = parseRegulationText(text, { fromPdf: isPdf, yearOverride });
    setParsed(result);
    if (!yearOverride) {
      setName(result.name ?? current.name);
      setDateStr(dateToInput(result.date ?? current.date));
      setEndDateStr(dateToInput(result.endDate));
      setAgeRule(result.ageRule ?? current.ageRule ?? "ByYear");
      setTiedThird(result.tiedThird ?? current.tiedThird ?? "ShareTwoBronzes");
      setSeparation(result.separation ?? current.separation ?? "Hierarchy");
      setTemplateFallback(current.legacySchemeId ?? 0);
    }
  }

  async function onPickFile(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    const requestId = ++parseRequestRef.current;
    setParsed(null);
    if (file.size > 15 * 1024 * 1024) {
      setFileError(t("secretary.regulation.readFailed"));
      return;
    }
    setFileError("");
    setBusy(true);
    try {
      const lower = file.name.toLowerCase();
      let text = "";
      let isPdf = false;
      if (lower.endsWith(".docx")) {
        text = await extractDocxText(await file.arrayBuffer());
      } else if (lower.endsWith(".pdf")) {
        isPdf = true;
        text = await extractPdfText(await file.arrayBuffer());
      } else {
        text = await file.text();
      }
      if (requestId !== parseRequestRef.current) return;
      setRawText(text);
      runParse(text, isPdf);
    } catch {
      if (requestId !== parseRequestRef.current) return;
      setParsed(null);
      setFileError(t("secretary.regulation.readFailed"));
    } finally {
      if (requestId === parseRequestRef.current) setBusy(false);
    }
  }

  function apply() {
    if (!parsed) return;
    const patch: Partial<SecretaryInput> = {
      name: name.trim() || current.name,
      date: inputToDate(dateStr) ?? current.date,
      endDate: inputToDate(endDateStr),
      ageRule,
      tiedThird,
      separation,
    };
    if (parsed.categoryRules) {
      patch.categoryRules = parsed.categoryRules;
      patch.legacySchemeId = undefined;
    } else if (templateFallback > 0) {
      patch.legacySchemeId = templateFallback;
      patch.categoryRules = "";
    }
    if (parsed.dayPlanPatch) {
      patch.dayPlan = { ...(current.dayPlan ?? defaultDayPlan), ...parsed.dayPlanPatch };
    }
    onApply(patch);
    onClose();
  }

  const isMissing = (field: ParsedRegulation["missing"][number]) => parsed?.missing.includes(field) ?? false;

  return (
    <Dialog
      title={t("secretary.regulation.title")}
      onClose={onClose}
      actions={[
        { label: t("secretary.privateExport.cancel"), onClick: onClose },
        ...(parsed
          ? [{ label: t("secretary.regulation.apply"), onClick: apply, tone: "main" as const }]
          : []),
      ]}
    >
      <div className="secretary-form">
        <p className="secretary-muted">{t("secretary.regulation.intro")}</p>
        <div className="secretary-actions">
          <label className="secretary-button secretary-primary">
            {t(busy ? "secretary.regulation.reading" : "secretary.regulation.pickFile")}
            <input type="file" accept=".docx,.pdf,.txt,.md" hidden disabled={busy} onChange={(e) => void onPickFile(e)} />
          </label>
          <button
            type="button"
            className="secretary-button"
            disabled={busy || !rawText.trim()}
            onClick={() => runParse(rawText)}
          >
            {t("secretary.regulation.parseText")}
          </button>
        </div>
        {fileError && <p role="alert">{fileError}</p>}

        <details open={!parsed}>
          <summary>{t("secretary.regulation.pasteLabel")}</summary>
          <textarea
            rows={5}
            value={rawText}
            disabled={busy}
            placeholder={t("secretary.regulation.pastePlaceholder")}
            onChange={(e) => {
              parseRequestRef.current++;
              setRawText(e.target.value);
              setParsed(null);
            }}
          />
        </details>

        {parsed && (
          <div className="secretary-day">
            {parsed.warnings.includes("scannedPdf") && (
              <p role="alert">{t("secretary.regulation.scannedPdf")}</p>
            )}
            {parsed.warnings.includes("lateStartTime") && (
              <p role="alert">{t("secretary.regulation.lateStartTime", { time: parsed.details.startTime ?? "" })}</p>
            )}
            {parsed.warnings.includes("missingWeights") && (
              <p role="alert">{t("secretary.regulation.missingWeights")}</p>
            )}
            {parsed.warnings.includes("ambiguousTulsCount") && (
              <p role="alert">{t("secretary.regulation.ambiguousTulsCount")}</p>
            )}
            <p role="status">
              {parsed.missing.length === 0
                ? t("secretary.regulation.allFound", { count: parsed.categoryRows.length })
                : t("secretary.regulation.missingSummary", {
                  found: parsed.categoryRows.length,
                  missing: parsed.missing.length,
                })}
            </p>
            {parsed.missing.length > 0 && (
              <p className="secretary-muted">{t("secretary.regulation.whereHint")}</p>
            )}

            {(parsed.details.startTime ||
              parsed.details.venue ||
              parsed.details.chiefJudge ||
              parsed.details.chiefSecretary ||
              parsed.details.boutFormatNote ||
              parsed.details.sparringAgeNote) && (
              <details>
                <summary>{t("secretary.regulation.detailsTitle")}</summary>
                <ul>
                  {parsed.details.startTime && <li><strong>{t("secretary.regulation.startTime")}:</strong> {parsed.details.startTime}</li>}
                  {parsed.details.venue && <li><strong>{t("secretary.regulation.venue")}:</strong> {parsed.details.venue}</li>}
                  {parsed.details.chiefJudge && <li><strong>{t("secretary.regulation.chiefJudge")}:</strong> {parsed.details.chiefJudge}</li>}
                  {parsed.details.chiefSecretary && <li><strong>{t("secretary.regulation.chiefSecretary")}:</strong> {parsed.details.chiefSecretary}</li>}
                  {parsed.details.boutFormatNote && <li><strong>{t("secretary.regulation.boutFormat")}:</strong> {parsed.details.boutFormatNote}</li>}
                  {parsed.details.sparringAgeNote && <li><strong>{t("secretary.regulation.sparringAge")}:</strong> {parsed.details.sparringAgeNote}</li>}
                </ul>
              </details>
            )}

            <div className="secretary-form-row">
              <label>
                {t("secretary.name")} {isMissing("name") && <strong>({t("secretary.regulation.fillNeeded")})</strong>}
                <input value={name} onChange={(e) => setName(e.target.value)} />
              </label>
              <label>
                {t("secretary.date")} {isMissing("date") && <strong>({t("secretary.regulation.fillNeeded")})</strong>}
                <input
                  type="date"
                  value={dateStr}
                  onChange={(e) => {
                    const next = e.target.value;
                    setDateStr(next);
                    const nextYear = inputToDate(next)?.year;
                    if (nextYear && rawText.trim()) {
                      runParse(rawText, fromPdf, nextYear);
                    }
                  }}
                />
              </label>
              <label>
                {t("secretary.groupSettings.endDate")}
                <input type="date" value={endDateStr} onChange={(e) => setEndDateStr(e.target.value)} />
              </label>
            </div>

            <div className="secretary-form-row">
              <label>
                {t("secretary.groupSettings.age")} {isMissing("ageRule") && <strong>({t("secretary.regulation.pickOption")})</strong>}
                <select value={ageRule} onChange={(e) => setAgeRule(e.target.value as typeof ageRule)}>
                  {(["ByYear", "FullYearsOnDate", "ItfMinusOne"] as const).map((v) => (
                    <option key={v} value={v}>{t(`secretary.groupSettings.${v}`)}</option>
                  ))}
                </select>
              </label>
              <label>
                {t("secretary.groupSettings.third")} {isMissing("tiedThird") && <strong>({t("secretary.regulation.pickOption")})</strong>}
                <select value={tiedThird} onChange={(e) => setTiedThird(e.target.value as typeof tiedThird)}>
                  {(["ShareTwoBronzes", "Reround"] as const).map((v) => (
                    <option key={v} value={v}>{t(`secretary.groupSettings.${v}`)}</option>
                  ))}
                </select>
              </label>
              <label>
                {t("secretary.groupSettings.separation")} {isMissing("separation") && <strong>({t("secretary.regulation.pickOption")})</strong>}
                <select value={separation} onChange={(e) => setSeparation(e.target.value as typeof separation)}>
                  {(["Hierarchy", "None", "Club", "Region", "ClubAndRegion", "Department", "District", "Coach"] as const).map((v) => (
                    <option key={v} value={v}>{t(`secretary.groupSettings.${v}`)}</option>
                  ))}
                </select>
              </label>
            </div>

            {parsed.categoryRows.length > 0 ? (
              <details open>
                <summary>{t("secretary.regulation.categoriesFound", { count: parsed.categoryRows.length })}</summary>
                <p className="secretary-muted">{t("secretary.regulation.categoriesHint")}</p>
                <ul>
                  {parsed.categoryRows.slice(0, 12).map((row, idx) => (
                    <li key={idx}>
                      <strong>{row[0]}</strong>
                      {row[8] ? ` · ${t("secretary.regulation.weights")}: ${row[8]}` : ""}
                    </li>
                  ))}
                  {parsed.categoryRows.length > 12 && (
                    <li className="secretary-muted">
                      {t("secretary.regulation.moreCategories", { count: parsed.categoryRows.length - 12 })}
                    </li>
                  )}
                </ul>
              </details>
            ) : (
              <div>
                <p role="status"><strong>{t("secretary.regulation.noCategoriesTitle")}</strong></p>
                <p className="secretary-muted">{t("secretary.regulation.noCategoriesHint")}</p>
                <label>
                  {t("secretary.groupSettings.template")}
                  <select value={templateFallback} onChange={(e) => setTemplateFallback(Number(e.target.value))}>
                    {[0, 20, 2201, 2129, 3256].map((id) => (
                      <option key={id} value={id}>{t(`secretary.groupSettings.templates.${id}`)}</option>
                    ))}
                  </select>
                </label>
              </div>
            )}
          </div>
        )}
      </div>
    </Dialog>
  );
}
