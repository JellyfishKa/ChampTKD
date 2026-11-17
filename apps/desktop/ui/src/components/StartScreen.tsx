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
      {notice && <p className="home-notice" role="status">{t(`start.notice.${notice.kind}`, { path: notice.path })}</p>}
      <div className="home-intro"><h2>{t("home.title")}</h2><p>{t("home.intro")}</p></div>
      <div className="home-actions">
        <section className="home-secretary" aria-labelledby="secretary-heading">
          <svg className="home-section-icon" viewBox="0 0 48 48" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true"><rect x="10" y="6" width="28" height="36" rx="3"/><path d="M17 16h14M17 24h14M17 32h8"/></svg>
          <h3 id="secretary-heading">{t("route.secretary")}</h3>
          <p>{t("home.secretaryDescription")}</p>
          <a className="home-button home-button-primary" href="#/secretary">{t("home.openSecretary")}</a>
          <span className="home-action-note">{t("home.secretaryNote")}</span>
        </section>
        <section className="home-training" aria-labelledby="training-heading" aria-busy={busy}>
          <svg className="home-section-icon" viewBox="0 0 48 48" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true"><rect x="5" y="8" width="38" height="26" rx="3"/><path d="M16 41h16M24 34v7M21 16l9 5-9 5z"/></svg>
          <h3 id="training-heading">{t("home.trainingTitle")}</h3>
          <p>{t("home.trainingDescription")}</p>
          <div className="home-training-buttons">
            <button className="home-button" type="button" disabled={busy} onClick={() => void start(false)}>
              {t(trainingExists ? "home.continueTraining" : "start.training")}
            </button>
            {trainingExists && <button className="home-button home-button-subtle" type="button" disabled={busy} onClick={() => void start(true)}>{t("start.again")}</button>}
          </div>
          {busy && <p className="home-action-note" role="status">{t("home.starting")}</p>}
          {failed !== null && <p className="home-error" role="alert">{t(failed)}</p>}
        </section>
      </div>
      <section className="home-equipment" aria-labelledby="equipment-heading">
        <div><h3 id="equipment-heading">{t("route.equipment")}</h3><p>{t("home.equipmentDescription")}</p></div>
        <a className="home-button" href="#/equipment">{t("home.checkEquipment")}</a>
      </section>
    </section>
  );
}
