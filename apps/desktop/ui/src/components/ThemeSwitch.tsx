import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getTheme, setTheme, subscribeTheme, type Theme } from "../lib/theme";
import "./theme-switch.css";

export default function ThemeSwitch() {
  const { t } = useTranslation();
  const [theme, setCurrent] = useState<Theme>(() => getTheme());

  useEffect(() => subscribeTheme(setCurrent), []);

  const next: Theme = theme === "dark" ? "light" : "dark";
  return (
    <button
      type="button"
      className="theme-switch"
      aria-pressed={theme === "dark"}
      aria-label={t(theme === "dark" ? "theme.switchToLight" : "theme.switchToDark")}
      title={t(theme === "dark" ? "theme.switchToLight" : "theme.switchToDark")}
      onClick={() => setTheme(next)}
    >
      {theme === "dark" ? (
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
          <circle cx="12" cy="12" r="4" />
          <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41" />
        </svg>
      ) : (
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
          <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />
        </svg>
      )}
      <span>{t(theme === "dark" ? "theme.light" : "theme.dark")}</span>
    </button>
  );
}
