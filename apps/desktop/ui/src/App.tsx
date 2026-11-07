import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  appVersion,
  getSettings,
  logUiError,
  onOperatorView,
  tournamentOpen,
  type Settings,
} from "./api";
import { initI18n } from "./i18n";
import LanguageSwitch from "./components/LanguageSwitch";
import MatNotices from "./components/MatNotices";
import StartScreen from "./components/StartScreen";
import { BoardWindow } from "./board/Board";
import { routeOf } from "./lib/route";

export default function App() {
  const { t } = useTranslation();
  const [ready, setReady] = useState(false);
  const [version, setVersion] = useState("");
  const [hash, setHash] = useState(window.location.hash);
  const [animations, setAnimations] = useState(true);
  /** `null` until the shell has said whether a tournament is open. */
  const [open, setOpen] = useState<boolean | null>(null);

  useEffect(() => {
    const onHashChange = () => setHash(window.location.hash);
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  // The mat's first view means a tournament is open, even when the shell said otherwise because
  // it was still opening the last one.
  useEffect(() => {
    let active = true;
    let stop: (() => void) | undefined;
    onOperatorView(() => active && setOpen(true)).then(
      (s) => (active ? (stop = s) : s()),
      (e) => logUiError(`Failed to listen to the mat: ${String(e)}`),
    );
    return () => {
      active = false;
      stop?.();
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      // Settings failure falls back to the defaults: Russian, animations on.
      let settings: Pick<Settings, "language" | "animations"> = { language: "ru", animations: true };
      try {
        settings = await getSettings();
      } catch (e) {
        console.error("Failed to load settings", e);
        logUiError(`Failed to load settings: ${String(e)}`);
      }
      if (!cancelled) setAnimations(settings.animations !== false);
      try {
        await initI18n(settings.language);
      } catch (e) {
        console.error("Failed to initialise i18n", e);
        logUiError(`Failed to initialise i18n: ${String(e)}`);
      }
      // Always render: the user must never see an empty window.
      if (!cancelled) setReady(true);
    })();
    appVersion()
      .then((v) => !cancelled && setVersion(v))
      .catch(() => !cancelled && setVersion(""));
    tournamentOpen()
      .then((o) => !cancelled && setOpen(o === true))
      .catch((e) => {
        logUiError(`Failed to ask whether a tournament is open: ${String(e)}`);
        if (!cancelled) setOpen(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  if (!ready) return null;
  const route = routeOf(hash);
  if (route === "board") return <BoardWindow animations={animations} />;
  if (route !== "operator") {
    // The equipment check's screen comes with its own task.
    return (
      <main data-route={route}>
        <h1>{t(`route.${route}`)}</h1>
      </main>
    );
  }
  return (
    <main data-route="operator">
      <h1>{t("app.title")}</h1>
      {version && <p>{t("app.version", { version })}</p>}
      <LanguageSwitch />
      <MatNotices />
      {open === false && <StartScreen onStarted={() => setOpen(true)} />}
    </main>
  );
}
