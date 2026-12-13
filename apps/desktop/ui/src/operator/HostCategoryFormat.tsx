import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { saveHostCategoryFormat, type HostCategory, type HostCategoryOverview } from "../api";
import { useBoutFormat } from "../components/BoutFormatEditor";
import { Dialog } from "./Dialog";

export function HostCategoryFormat({ category, onSaved, onClose }: {
  category: HostCategory;
  onSaved: (overview: HostCategoryOverview) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const format = category.boutFormat;
  const editor = useBoutFormat(format ? [format] : []);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const form = useRef<HTMLFormElement>(null);
  const blocked = category.onBoard ? "operator.assignment.onBoard"
    : category.started ? "secretary.errors.alreadyStarted"
      : category.formatLocked ? "operator.assignment.formatShared" : "";
  const close = () => { if (!busy) onClose(); };
  async function save() {
    if (!format || busy || blocked || editor.blocked) return;
    setBusy(true);
    setError("");
    try {
      onSaved(await saveHostCategoryFormat(category.id, editor.valueFor(format)));
    } catch (reason) {
      const message = typeof reason === "string" ? reason : "operator.assignment.formatFailed";
      setError(message.startsWith("operator.assignment.") || message.startsWith("secretary.errors.") ? t(message) : message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <Dialog title={t("operator.assignment.formatTitle")} onClose={close} actions={[
      { label: t(blocked ? "operator.details.close" : "operator.assignment.cancel"), disabled: busy, onClick: close },
      ...(!blocked && format ? [{
        label: t("secretary.boutFormats.save"),
        disabled: busy || editor.blocked,
        onClick: () => form.current?.requestSubmit(),
      }] : []),
    ]}>
      <div className="op-assignment-content bout-host">
        <strong>{category.label}</strong>
        {blocked ? <p role="alert">{t(blocked)}</p> : <form className="op-category-format" ref={form}
          onSubmit={(event) => { event.preventDefault(); void save(); }}>
          <fieldset className="bout-format-wrap" disabled={busy}>{editor.fields}</fieldset>
          {error && <p role="alert">{error}</p>}
        </form>}
      </div>
    </Dialog>
  );
}
