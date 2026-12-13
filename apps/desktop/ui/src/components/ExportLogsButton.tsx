import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { exportDiagnosticsLogs } from "../api";

export default function ExportLogsButton({ className = "shell-nav-button" }: { className?: string }) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const mountedRef = useRef(false);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (timerRef.current !== null) clearTimeout(timerRef.current);
    };
  }, []);

  const handleExport = async () => {
    setBusy(true);
    setStatus(null);
    if (timerRef.current !== null) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    try {
      const saved = await exportDiagnosticsLogs();
      if (saved && mountedRef.current) {
        setStatus(t("diagnostics.saved"));
        timerRef.current = setTimeout(() => {
          timerRef.current = null;
          if (mountedRef.current) setStatus(null);
        }, 3500);
      }
    } catch {
      if (mountedRef.current) setStatus(t("diagnostics.failed"));
    } finally {
      if (mountedRef.current) setBusy(false);
    }
  };

  return (
    <button
      type="button"
      className={className}
      disabled={busy}
      title={t("diagnostics.hint")}
      onClick={() => void handleExport()}
    >
      {status ?? t("diagnostics.exportLogs")}
    </button>
  );
}
