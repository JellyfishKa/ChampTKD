import { useState } from "react";
import { useTranslation } from "react-i18next";
import { logUiError, startTrainingTournament } from "../api";

/** No tournament is open. Stage 3 has one action here; stage 4 adds creating and opening. */
export default function StartScreen({ onStarted }: { onStarted: () => void }) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  async function start() {
    setBusy(true);
    setFailed(null);
    try {
      await startTrainingTournament();
      onStarted();
    } catch (e) {
      logUiError(`Failed to start a training tournament: ${String(e)}`);
      setFailed(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="start-screen">
      <button type="button" disabled={busy} onClick={() => void start()}>
        {t("start.training")}
      </button>
      {failed !== null && <p role="alert">{t("start.failed", { reason: failed })}</p>}
    </section>
  );
}
