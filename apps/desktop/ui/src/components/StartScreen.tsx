import { useState } from "react";
import { useTranslation } from "react-i18next";
import { isCommandError, logUiError, startTrainingTournament, type StartupNotice } from "../api";

/**
 * No tournament is open. Stage 3 has the training tournament here: it goes on from its file, or
 * starts again; stage 4 adds creating and opening tournaments. `notice` says why the last
 * tournament was not opened.
 */
export default function StartScreen({
  notice,
  trainingExists,
  onStarted,
}: {
  notice: StartupNotice | null;
  trainingExists: boolean;
  onStarted: () => void;
}) {
  const { t, i18n } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  async function start(fresh: boolean) {
    setBusy(true);
    setFailed(null);
    try {
      await startTrainingTournament(fresh);
      onStarted();
    } catch (e) {
      const kind = isCommandError(e) ? e.kind : "other";
      logUiError(`Failed to start the training tournament: ${JSON.stringify(e)}`);
      setFailed(i18n.exists(`start.error.${kind}`) ? `start.error.${kind}` : "start.error.other");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="start-screen">
      {notice && <p role="status">{t(`start.notice.${notice.kind}`, { path: notice.path })}</p>}
      <button type="button" disabled={busy} onClick={() => void start(false)}>
        {t("start.training")}
      </button>
      {trainingExists && (
        <button type="button" disabled={busy} onClick={() => void start(true)}>
          {t("start.again")}
        </button>
      )}
      {failed !== null && <p role="alert">{t(failed)}</p>}
    </section>
  );
}
