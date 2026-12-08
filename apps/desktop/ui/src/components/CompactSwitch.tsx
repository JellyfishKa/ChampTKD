import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getCompact, setCompact, subscribeCompact } from "../lib/compact";
import "./theme-switch.css";

export default function CompactSwitch() {
  const { t } = useTranslation();
  const [compact, setCurrent] = useState<boolean>(() => getCompact());

  useEffect(() => subscribeCompact(setCurrent), []);

  return (
    <button
      type="button"
      className="theme-switch"
      aria-pressed={compact}
      aria-label={t(compact ? "compact.switchToNormal" : "compact.switchToCompact")}
      title={t(compact ? "compact.switchToNormal" : "compact.switchToCompact")}
      onClick={() => setCompact(!compact)}
    >
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
        <rect x="3" y="4" width="18" height="16" rx="2" />
        <path d="M8 9h8M8 13h5" />
      </svg>
      <span>{t(compact ? "compact.compact" : "compact.normal")}</span>
    </button>
  );
}
