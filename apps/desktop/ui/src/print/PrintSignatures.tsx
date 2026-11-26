import { useTranslation } from "react-i18next";
import { useRef, useState } from "react";
import { getMatReportOfficials, type ReportOfficials } from "../api";

export function hasReportOfficials(officials?: ReportOfficials) {
  return Boolean(officials?.chiefJudge.trim() && officials?.chiefSecretary.trim());
}

export function PrintSignatures({ officials }: { officials?: ReportOfficials }) {
  const { t } = useTranslation();
  return (
    <footer className="pr-signatures">
      {(["chiefJudge", "chiefSecretary"] as const).map((role) => (
        <div key={role} className="pr-signature">
          <strong>{t(`print.signatures.${role}`)}</strong>
          <div className="pr-signature-details">
            <span className="pr-signature-line">{t("print.signatures.caption")}</span>
            {officials?.[role] && <span className="pr-signature-name">{officials[role]}</span>}
          </div>
        </div>
      ))}
    </footer>
  );
}

export function useReportPrint<T>() {
  const [job, setJob] = useState<{ report: T; officials: ReportOfficials; at: Date } | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const busy = useRef(false);

  async function prepare(report: T) {
    if (busy.current) return;
    busy.current = true;
    setLoading(true);
    setError(null);
    try {
      const officials = await getMatReportOfficials();
      setJob({ report, officials, at: new Date() });
    } catch (error) {
      const message = error instanceof Error ? error.message : error;
      setError(message === "secretary.errors.reportOfficialsRequired" ? message : "print.batch.failed");
      busy.current = false;
    } finally {
      setLoading(false);
    }
  }

  function done() {
    busy.current = false;
    setJob(null);
  }

  return { job, loading, error, prepare, done };
}
