import { stageDraft } from "../secretary/draftFile";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { isCommandError, joinLanMat, logUiError, openSecretaryTournament, startTrainingTournament, type StartupNotice } from "../api";
import MatSessionActions from "./MatSessionActions";

const GUIDE_SEEN = "champtkd.quickStartSeen";
const LAST_LAN_ADDRESS = "champtkd.lastLanAddress";

/**
 * No tournament is open. Stage 3 has the training tournament here: it goes on from its file, or
 * starts again; stage 4 adds creating and opening tournaments. `notice` says why the last
 * tournament was not opened.
 */
export default function StartScreen({
  notice,
  trainingExists,
  matOpen = false,
  onStarted,
  onFinished,
}: {
  notice: StartupNotice | null;
  trainingExists: boolean;
  matOpen?: boolean;
  onStarted: () => void;
  onFinished?: (backupPath: string | null) => void;
}) {
  const { t, i18n } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [openingTournament, setOpeningTournament] = useState(false);
  const [openError, setOpenError] = useState(false);
  const [joining, setJoining] = useState(false);
  const [showGuide, setShowGuide] = useState(() => {
    try {
      return localStorage.getItem(GUIDE_SEEN) !== "1";
    } catch {
      return true;
    }
  });

  function closeGuide() {
    try { localStorage.setItem(GUIDE_SEEN, "1"); } catch { /* The guide can still be closed. */ }
    setShowGuide(false);
  }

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
      {(matOpen || notice) && <div className="mat-session-buttons">
        {matOpen && <a className="home-button" href="#/">{t("secretary.back")}</a>}
        {onFinished && <MatSessionActions disabled={busy || openingTournament || joining}
          unavailable={!matOpen && notice !== null} onFinished={onFinished} />}
      </div>}
      {showGuide ? (
        <section className="home-equipment home-quick-start" aria-labelledby="quick-start-heading">
          <div>
            <h3 id="quick-start-heading">{t("home.quickStart.title")}</h3>
            <ol>
              <li><strong>{t("route.secretary")}. </strong>{t("home.quickStart.secretary")}</li>
              <li><strong>{t("lan.matRole")}. </strong>{t("home.quickStart.mat")}</li>
              <li><strong>{t("home.trainingTitle")}. </strong>{t("home.quickStart.training")}</li>
            </ol>
          </div>
          <button className="home-button" type="button" onClick={closeGuide}>{t("home.quickStart.close")}</button>
        </section>
      ) : (
        <button className="home-button home-button-subtle" type="button" onClick={() => setShowGuide(true)}>
          {t("home.quickStart.open")}
        </button>
      )}
      <div className="home-actions">
        <section className="home-secretary" aria-labelledby="secretary-heading" aria-busy={openingTournament}>
          <svg className="home-section-icon" viewBox="0 0 48 48" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true"><rect x="10" y="6" width="28" height="36" rx="3"/><path d="M17 16h14M17 24h14M17 32h8"/></svg>
          <h3 id="secretary-heading">{t("route.secretary")}</h3>
          <p>{t("home.secretaryDescription")}</p>
          <div className="home-training-buttons">
            <a className="home-button home-button-primary" href="#/secretary">{t("home.openSecretary")}</a>
            <button
              type="button"
              className="home-button"
              disabled={busy || openingTournament || joining}
              onClick={() => {
                setOpeningTournament(true);
                setOpenError(false);
                void openSecretaryTournament()
                  .then((workspace) => {
                    if (workspace) {
                      stageDraft("draftPayload" in workspace ? workspace : null);
                      try { window.localStorage.removeItem("champtkd.secretaryDraft"); } catch { /* ignore */ }
                      window.location.hash = "#/secretary";
                    }
                  })
                  .catch((e) => {
                    logUiError(`Failed to open tournament from home: ${String(e)}`);
                    setOpenError(true);
                  })
                  .finally(() => setOpeningTournament(false));
              }}
            >
              {t("home.openTournament")}
            </button>
          </div>
          {openingTournament ? (
            <p className="home-action-note" role="status">{t("home.openingTournament")}</p>
          ) : (
            <span className="home-action-note">{t("home.secretaryNote")}</span>
          )}
          {openError && <p className="home-error" role="alert">{t("home.openTournamentError")}</p>}
        </section>
        <section className="home-training" aria-labelledby="training-heading" aria-busy={busy}>
          <svg className="home-section-icon" viewBox="0 0 48 48" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true"><rect x="5" y="8" width="38" height="26" rx="3"/><path d="M16 41h16M24 34v7M21 16l9 5-9 5z"/></svg>
          <h3 id="training-heading">{t("home.trainingTitle")}</h3>
          <p>{t("home.trainingDescription")}</p>
          <div className="home-training-buttons">
            <button className="home-button" type="button" disabled={busy || openingTournament || joining} onClick={() => void start(false)}>
              {t(trainingExists ? "home.continueTraining" : "start.training")}
            </button>
            {trainingExists && <button className="home-button home-button-subtle" type="button" disabled={busy || openingTournament || joining} onClick={() => void start(true)}>{t("start.again")}</button>}
          </div>
          {busy && <p className="home-action-note" role="status">{t("home.starting")}</p>}
          {failed !== null && <p className="home-error" role="alert">{t(failed)}</p>}
        </section>
      </div>
      <LanJoin key={matOpen || notice ? "current" : "new"} onStarted={onStarted} disabled={busy || openingTournament} onJoiningChange={setJoining} />
      <section className="home-equipment" aria-labelledby="equipment-heading">
        <div><h3 id="equipment-heading">{t("route.equipment")}</h3><p>{t("home.equipmentDescription")}</p></div>
        <a className="home-button" href="#/equipment">{t("home.checkEquipment")}</a>
      </section>
    </section>
  );
}

export function LanJoin({ onStarted, disabled = false, onJoiningChange }: {
  onStarted: () => void; disabled?: boolean; onJoiningChange?: (joining: boolean) => void;
}) {
  const { t } = useTranslation();
  const [address, setAddress] = useState(() => {
    try {
      return localStorage.getItem(LAST_LAN_ADDRESS) ?? "";
    } catch {
      return "";
    }
  });
  const [code, setCode] = useState("");
  const joinHint = useId();
  const [mat, setMat] = useState("1");
  const [joining, setJoining] = useState(false);
  const [joinError, setJoinError] = useState<string | null>(null);

  async function join() {
    if (disabled || joining) return;
    setJoining(true);
    onJoiningChange?.(true);
    setJoinError(null);
    try {
      const trimmed = address.trim();
      await joinLanMat(trimmed, code.trim(), Number(mat));
      try { localStorage.setItem(LAST_LAN_ADDRESS, trimmed); } catch { /* ignore */ }
      onStarted();
    } catch (error) {
      switch (error) {
        case "A bout is still on the board": setJoinError("lan.activeBout"); break;
        case "operator.assignment.onBoard": setJoinError("operator.assignment.onBoard"); break;
        case "A category transfer is pending; resume the existing mat copy or cancel the transfer":
          setJoinError("operator.assignment.joinPending"); break;
        case "Invalid pairing code": setJoinError("lan.invalidCode"); break;
        case "Too many invalid pairing attempts; wait 30 seconds": setJoinError("lan.tooManyAttempts"); break;
        case "This mat has no assigned groups": setJoinError("lan.noGroups"); break;
        case "lan.pendingBeforeJoin":
        case "lan.pairingExpired":
        case "lan.rebindBusy": setJoinError(error); break;
        default: setJoinError("lan.joinError");
      }
    } finally {
      setJoining(false);
      onJoiningChange?.(false);
    }
  }

  return (
      <section className="home-equipment home-lan" aria-labelledby="lan-mat-heading">
        <div><h3 id="lan-mat-heading">{t("lan.matRole")}</h3><p id={joinHint}>{t("lan.joinHint")}</p></div>
        <form className="lan-join" onChange={() => setJoinError(null)}
          onSubmit={(event) => { event.preventDefault(); void join(); }} aria-busy={joining}>
          <label>{t("lan.address")}<input value={address} placeholder={t("lan.addressPlaceholder")} onChange={(event) => setAddress(event.target.value)} required autoComplete="off" spellCheck={false} /></label>
          <label>{t("lan.code")}<input value={code} placeholder={t("lan.codePlaceholder")} onChange={(event) => setCode(event.target.value)} required autoComplete="off" spellCheck={false} /></label>
          <label>{t("lan.matNumber")}<input type="number" min={1} max={50} value={mat} onChange={(event) => setMat(event.target.value)} required /></label>
          <button className="home-button" type="submit" disabled={disabled || joining} aria-describedby={joinHint}>
            {t("lan.join")}
          </button>
          {joining && <p role="status">{t("lan.joining")}</p>}
          {joinError && <p className="home-error" role="alert">{t(joinError)}</p>}
        </form>
      </section>
  );
}
