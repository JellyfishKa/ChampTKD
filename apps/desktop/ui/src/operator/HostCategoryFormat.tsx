import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { saveHostCategoryFormat, type HostCategory, type HostCategoryOverview } from "../api";
import { Dialog } from "./Dialog";

export function HostCategoryFormat({ category, onSaved, onClose }: {
  category: HostCategory;
  onSaved: (overview: HostCategoryOverview) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const format = category.boutFormat;
  const [tuls, setTuls] = useState<1 | 2>(format?.kind === "tul" ? format.tuls : 1);
  const [rounds, setRounds] = useState(format?.kind === "sparring" ? String(format.rounds) : "");
  const [seconds, setSeconds] = useState(format?.kind === "sparring" ? String(format.roundSeconds) : "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const form = useRef<HTMLFormElement>(null);
  const blocked = category.onBoard ? "operator.assignment.onBoard"
    : category.started ? "secretary.errors.alreadyStarted"
      : category.formatLocked ? "operator.assignment.formatShared" : "";
  const close = () => { if (!busy) onClose(); };
  async function save() {
    if (!format || busy || blocked) return;
    setBusy(true);
    setError("");
    try {
      onSaved(await saveHostCategoryFormat(category.id, format.kind === "tul" ? { kind: "tul", tuls } : {
        kind: "sparring",
        rounds: format.fixedRounds ? format.rounds : Number(rounds),
        roundSeconds: Number(seconds),
      }));
    } catch (reason) {
      const message = typeof reason === "string" ? reason : "operator.assignment.formatFailed";
      setError(message.startsWith("operator.assignment.") || message.startsWith("secretary.errors.") ? t(message) : message);
    } finally {
      setBusy(false);
    }
  }
  const hardwarePreset = ([60, 90, 120].includes(Number(seconds)) && [1, 2].includes(Number(rounds)))
    || (Number(seconds) === 180 && Number(rounds) === 1);
  return (
    <Dialog title={t("operator.assignment.formatTitle")} onClose={close} actions={[
      { label: t(blocked ? "operator.details.close" : "operator.assignment.cancel"), disabled: busy, onClick: close },
      ...(!blocked && format ? [{
        label: t("secretary.boutFormats.save"),
        disabled: busy,
        onClick: () => form.current?.requestSubmit(),
      }] : []),
    ]}>
      <div className="op-assignment-content">
        <strong>{category.label}</strong>
        {blocked ? <p role="alert">{t(blocked)}</p> : <form className="op-category-format" ref={form}
          onSubmit={(event) => { event.preventDefault(); void save(); }}>
          {format?.kind === "tul" && <label>
            {t("secretary.boutFormats.tuls")}
            <select value={tuls} disabled={busy} onChange={(event) => setTuls(event.target.value === "2" ? 2 : 1)}>
              <option value="1">1</option><option value="2">2</option>
            </select>
          </label>}
          {format?.kind === "sparring" && <>
            <label>
              {t("secretary.boutFormats.rounds")}
              <input type="number" value={rounds} min={1} max={9} step={1} required disabled={busy || format.fixedRounds}
                onChange={(event) => setRounds(event.target.value)} />
            </label>
            <label>
              {t("secretary.boutFormats.seconds")}
              <input type="number" value={seconds} min={1} max={5999} step={1} required disabled={busy}
                onChange={(event) => setSeconds(event.target.value)} />
            </label>
            <p>{t(format.fixedRounds || hardwarePreset ? "secretary.boutFormats.rachok" : "secretary.boutFormats.customTiming")}</p>
          </>}
          {error && <p role="alert">{error}</p>}
        </form>}
      </div>
    </Dialog>
  );
}
