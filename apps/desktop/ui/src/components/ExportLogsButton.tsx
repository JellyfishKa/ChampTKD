import { useState } from "react";
import { useTranslation } from "react-i18next";
import { exportDiagnosticsLogs } from "../api";

export default function ExportLogsButton({ className = "shell-nav-button" }: { className?: string }) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);

  const handleExport = async () => {
    setBusy(true);
    setStatus(null);
    try {
      const saved = await exportDiagnosticsLogs();
      if (saved) {
        setStatus(t("diagnostics.saved"));
        setTimeout(() => setStatus(null), 3500);
      }
    } catch {
      setStatus(t("diagnostics.failed"));
    } finally {
      setBusy(false);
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
