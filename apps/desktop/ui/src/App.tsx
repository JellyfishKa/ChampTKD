import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { appVersion, getSettings, type Language } from "./api";
import { initI18n } from "./i18n";
import LanguageSwitch from "./components/LanguageSwitch";

export default function App() {
  const { t } = useTranslation();
  const [ready, setReady] = useState(false);
  const [version, setVersion] = useState("");

  useEffect(() => {
    let cancelled = false;
    (async () => {
      // Settings failure falls back to the default language, Russian.
      let language: Language = "ru";
      try {
        language = (await getSettings()).language;
      } catch (e) {
        console.error("Failed to load settings", e);
      }
      try {
        await initI18n(language);
      } catch (e) {
        console.error("Failed to initialise i18n", e);
      }
      // Always render: the user must never see an empty window.
      if (!cancelled) setReady(true);
    })();
    appVersion()
      .then((v) => !cancelled && setVersion(v))
      .catch(() => !cancelled && setVersion(""));
    return () => {
      cancelled = true;
    };
  }, []);

  if (!ready) return null;
  return (
    <main>
      <h1>{t("app.title")}</h1>
      {version && <p>{t("app.version", { version })}</p>}
      <LanguageSwitch />
    </main>
  );
}
