import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import type { Language } from "./api";
import ru from "./locales/ru.json";
import en from "./locales/en.json";

// Test and dev builds fail loudly on a missing key; production falls back to
// the Russian text (fallbackLng) and then to the key itself, never throwing.
const strict = import.meta.env.DEV || import.meta.env.MODE === "test";

export async function initI18n(language: Language): Promise<void> {
  if (i18n.isInitialized) {
    await i18n.changeLanguage(language);
    return;
  }
  await i18n.use(initReactI18next).init({
    resources: { ru: { translation: ru }, en: { translation: en } },
    lng: language,
    fallbackLng: "ru",
    interpolation: { escapeValue: false },
    returnNull: false,
    ...(strict && {
      parseMissingKeyHandler: (key: string): string => {
        throw new Error(`Missing translation key: ${key}`);
      },
    }),
  });
}

export default i18n;
