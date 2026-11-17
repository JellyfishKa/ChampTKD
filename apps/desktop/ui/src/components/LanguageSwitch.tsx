import { useState } from "react";
import { useTranslation } from "react-i18next";
import { logUiError, setLanguage, type Language } from "../api";

import "./language-switch.css";

const LANGUAGES: Language[] = ["ru", "en"];

export default function LanguageSwitch() {
  const { t, i18n } = useTranslation();

  const [saving, setSaving] = useState(false);

  // Persist first; the UI changes language only once saving succeeded.
  async function choose(language: Language) {
    setSaving(true);
    try {
      await setLanguage(language);
      await i18n.changeLanguage(language);
    } catch (e) {
      console.error("Failed to save language", e);
      logUiError(`Failed to save language: ${String(e)}`);
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="language-switch" role="group" aria-label={t("language.label")}>
      <span>{t("language.label")}</span>
      {LANGUAGES.map((language) => (
        <button
          key={language}
          type="button"
          disabled={saving}
          aria-pressed={i18n.language === language}
          onClick={() => void choose(language)}
        >
          {t(`language.${language}`)}
        </button>
      ))}
    </div>
  );
}
