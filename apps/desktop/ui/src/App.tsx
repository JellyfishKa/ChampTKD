import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  appVersion,
  getBoardSettings,
  getSettings,
  logUiError,
  onBoardSettings,
  onOperatorView,
  onTournamentStatus,
  tournamentOpen,
  type BoardSettings,
  type TournamentStatus,
} from "./api";
import i18n, { initI18n } from "./i18n";
import ServiceSettings from "./components/ServiceSettings";
import LanguageSwitch from "./components/LanguageSwitch";
import CompactSwitch from "./components/CompactSwitch";
import ThemeSwitch from "./components/ThemeSwitch";
import ExportLogsButton from "./components/ExportLogsButton";
import MatNotices, { useMatNotices } from "./components/MatNotices";
import StartScreen, { LanJoin } from "./components/StartScreen";
import { LanRebind } from "./components/LanRebind";
import { followMatBanner } from "./lib/tournamentBanner";
import MatSessionActions from "./components/MatSessionActions";
import "./shell.css";
import { routeOf } from "./lib/route";
import ru from "./locales/ru.json";
import en from "./locales/en.json";

const OperatorScreen = lazy(() => import("./operator/OperatorScreen"));
const BoardWindow = lazy(() => import("./board/Board").then((module) => ({ default: module.BoardWindow })));
const EquipmentScreen = lazy(() => import("./equipment/EquipmentScreen"));
const SecretaryScreen = lazy(() => import("./secretary/SecretaryScreen"));

function MatConnection({ status, onStarted, onFinished }: {
  status: TournamentStatus | null; onStarted: () => void; onFinished: (path: string | null) => void;
}) {
  const [joining, setJoining] = useState(false);
  const [rebinding, setRebinding] = useState(false);
  return <>
    {(status?.open || status?.notice) && <div className="mat-session-buttons">
      <MatSessionActions onFinished={onFinished} unavailable={!status.open} disabled={joining || rebinding} />
    </div>}
    <LanRebind disabled={joining} onBusyChange={setRebinding} />
    <LanJoin onStarted={onStarted} disabled={rebinding} onJoiningChange={setJoining} />
  </>;
}

function LoadingScreen() {
  // This screen can render before i18n has initialised.
  const copy = (i18n.language === "en" ? en : ru).home;
  return <div className="shell-loading" role="progressbar" aria-label="ChampTKD" aria-valuetext={copy.loading}>
    <img src="/champtkd-mark.svg" width="56" height="56" alt="" />
    <strong>ChampTKD</strong>
    <span>{copy.preparing}</span>
  </div>;
}

export default function App() {
  const { t } = useTranslation();
  useEffect(() => {
    const updateLanguage = () => { document.documentElement.lang = i18n.language || "ru"; };
    updateLanguage();
    i18n.on("languageChanged", updateLanguage);
    return () => { i18n.off("languageChanged", updateLanguage); };
  }, []);
  const [ready, setReady] = useState(false);
  const [version, setVersion] = useState("");
  const [hash, setHash] = useState(window.location.hash);
  const [animations, setAnimations] = useState(true);
  const [winnerDisplay, setWinnerDisplay] = useState<BoardSettings["winnerDisplay"]>();
  /** `null` until the shell has said whether a tournament is open. */
  const [status, setStatus] = useState<TournamentStatus | null>(null);
  const [finished, setFinished] = useState<string | null>();
  const statusRequest = useRef(0);
  // An open mat stays the same state: every view of the mat says it is open, and a new object
  // each time would render the whole window again.
  const opened = useCallback(() => {
    statusRequest.current++;
    setFinished(undefined);
    setStatus((s) =>
      s?.open && s.notice === null ? s : { notice: null, trainingExists: s?.trainingExists ?? false, open: true },
    );
  }, []);

  useEffect(() => {
    const onHashChange = () => setHash(window.location.hash);
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  // The hall's window never listens to the operator's feed nor to the mat's notices.
  const hall = routeOf(window.location.hash) === "board";
  useEffect(() => {
    if (!hall && status?.open) return followMatBanner();
  }, [hall, status?.open]);
  const notices = useMatNotices(!hall);
  const { matBack } = notices;

  function onFinished(backupPath: string | null) {
    // The status event and command response may arrive in either order. The
    // response carries the backup path even if the operator has already unmounted.
    statusRequest.current++;
    notices.clear();
    setStatus((s) => ({ open: false, notice: null, trainingExists: s?.trainingExists ?? false }));
    setFinished(backupPath);
    window.location.hash = "#/home";
  }

  // The mat's first view means a tournament is open, even when the shell said otherwise because
  // it was still opening the last one; and the mat is back when it could not be opened.
  useEffect(() => {
    if (hall) return;
    let active = true;
    let stop: (() => void) | undefined;
    onOperatorView(() => {
      if (!active) return;
      opened();
      matBack();
    }).then(
      (s) => (active ? (stop = s) : s()),
      (e) => logUiError(`Failed to listen to the mat: ${String(e)}`),
    );
    return () => {
      active = false;
      stop?.();
    };
  }, [hall, matBack, opened]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      // Settings failure falls back to the defaults: Russian, animations on.
      // The hall's board reads only its language and animations.
      let settings: BoardSettings = { language: "ru", animations: true };
      try {
        settings = hall ? await getBoardSettings() : await getSettings();
      } catch (e) {
        console.error("Failed to load settings", e);
        logUiError(`Failed to load settings: ${String(e)}`);
      }
      if (!cancelled) setAnimations(settings.animations !== false);
      if (!cancelled) setWinnerDisplay(settings.winnerDisplay);
      try {
        await initI18n(settings.language);
      } catch (e) {
        console.error("Failed to initialise i18n", e);
        logUiError(`Failed to initialise i18n: ${String(e)}`);
      }
      // Always render: the user must never see an empty window.
      if (!cancelled) setReady(true);
    })();
    // The board's window may read only its view and its own settings.
    let stopListening: (() => void) | undefined;
    const keep = (listening: Promise<() => void>, what: string) =>
      listening.then(
        (stop) => (cancelled ? stop() : (stopListening = stop)),
        (e) => logUiError(`Failed to listen to ${what}: ${String(e)}`),
      );
    if (hall) {
      // The operator changed the language: the hall's board takes it at once, and the animations.
      void keep(
        onBoardSettings((next) => {
          if (cancelled) return;
          setAnimations(next.animations !== false);
          setWinnerDisplay(next.winnerDisplay);
          i18n.changeLanguage(next.language).catch((e) => logUiError(`Failed to change the language: ${String(e)}`));
        }),
        "the settings",
      );
    } else {
      appVersion()
        .then((v) => !cancelled && setVersion(v))
        .catch(() => !cancelled && setVersion(""));
      const ask = () => {
        const request = ++statusRequest.current;
        return tournamentOpen()
          .then((s) => {
            if (!cancelled && request === statusRequest.current) setStatus(s);
          })
          .catch((e) => {
            logUiError(`Failed to ask whether a tournament is open: ${String(e)}`);
            if (!cancelled && request === statusRequest.current)
              setStatus((now) => now ?? { open: false, notice: null, trainingExists: false });
          });
      };
      void keep(
        onTournamentStatus(() => void ask()),
        "the startup",
      );
      void ask();
    }
    return () => {
      cancelled = true;
      stopListening?.();
    };
  }, [hall]);

  if (!ready) return <LoadingScreen />;
  const route = routeOf(hash);
  if (route === "board") return <Suspense fallback={<LoadingScreen />}><BoardWindow animations={animations}
    {...(winnerDisplay ? { winnerDisplay } : {})} /></Suspense>;
  if (route === "equipment") return <Suspense fallback={<LoadingScreen />}><EquipmentScreen /></Suspense>;
  if (route === "lan") return (
    <main className="app-home" data-route="lan">
      <div className="home-workspace">
        <header className="home-header">
          <div className="home-brand">
            <h1>{t("lan.matRole")}</h1>
          </div>
          <div className="home-training-buttons">
            <CompactSwitch />
            <ThemeSwitch />
            <LanguageSwitch />
            <a className="shell-nav-button" href="#/home">{t("route.home")}</a>
          </div>
        </header>
        <MatConnection status={status} onFinished={onFinished}
          onStarted={() => { opened(); window.location.hash = "#/"; }} />
      </div>
    </main>
  );
  if (route === "secretary") {
    return <Suspense fallback={<LoadingScreen />}><SecretaryScreen matOpen={status?.open === true} onOpened={() => {
      opened();
      window.location.hash = "#/";
    }} /></Suspense>;
  }
  const matNotices = <MatNotices {...notices.state} onDismiss={notices.dismiss} />;
  const versionLine = version && <p className="app-version">{t("app.version", { version })}</p>;
  if (route !== "home" && status?.open === true) {
    // The operator's screen fills the window: the mat's notices go over its banner, and the
    // language and the version on its bottom line.
    return (
      <main data-route="operator">
        <Suspense fallback={<LoadingScreen />}><OperatorScreen
          notices={matNotices}
          footer={
            <>
              <ServiceSettings>
                <a className="shell-nav-button" href="#/lan">{t("lan.join")}</a>
                <MatSessionActions onFinished={onFinished} />
              </ServiceSettings>
              <a className="shell-nav-button" href="#/home">{t("route.home")}</a>
              <a className="shell-nav-button" href="#/secretary">{t("route.secretary")}</a>
              {versionLine}
            </>
          }
        /></Suspense>
      </main>
    );
  }
  return (
    <main className="app-home" data-route="home">
      <div className="home-workspace">
        <header className="home-header">
          <div className="home-brand">
            <img src="/champtkd-mark.svg" width="56" height="56" alt="" />
            <div><h1>{t("app.title")}</h1><p>{t("home.subtitle")}</p></div>
          </div>
          <div className="home-header-controls">
            <CompactSwitch />
            <ThemeSwitch />
            <LanguageSwitch />
          </div>
        </header>
        {matNotices}
        {finished !== undefined && <div className="mat-session-result">
          <div role="status">
            {finished === null ? t("matSession.finished") : <>
              {t("matSession.backedUp")} <code>{finished}</code>
            </>}
          </div>
          <button type="button" className="home-button" onClick={() => setFinished(undefined)}>{t("mat.dismiss")}</button>
        </div>}
        {status ? (
          <StartScreen notice={status.notice} trainingExists={status.trainingExists} matOpen={status.open} onFinished={onFinished}
            onStarted={() => { opened(); window.location.hash = "#/"; }} />
        ) : <LoadingScreen />}
        <footer className="home-footer">
          <span>{t("home.offline")}</span>
          <span className="home-credits">{t("home.developedBy")}</span>
          <ExportLogsButton />
          {versionLine}
        </footer>
      </div>
    </main>
  );
}
