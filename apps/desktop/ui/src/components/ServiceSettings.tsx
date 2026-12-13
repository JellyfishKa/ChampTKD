import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Dialog } from "../operator/Dialog";
import CompactSwitch from "./CompactSwitch";
import ThemeSwitch from "./ThemeSwitch";
import LanguageSwitch from "./LanguageSwitch";
import ExportLogsButton from "./ExportLogsButton";
import "./service-settings.css";

export default function ServiceSettings({
  className = "shell-nav-button",
  children,
}: { className?: string; children?: ReactNode }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const close = () => setOpen(false);
  return (
    <>
      <button type="button" className={className} aria-haspopup="dialog" onClick={() => setOpen(true)}>
        {t("serviceSettings")}
      </button>
      {open && (
        <Dialog title={t("serviceSettings")} onClose={close}
          actions={[{ label: t("operator.events.close"), hotkey: "Esc", onClick: close }]}>
          <div className="service-settings">
            <LanguageSwitch />
            <ThemeSwitch />
            <CompactSwitch />
            <ExportLogsButton className={className} />
            {children}
          </div>
        </Dialog>
      )}
    </>
  );
}
