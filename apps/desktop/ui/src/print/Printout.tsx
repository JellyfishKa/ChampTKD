import { useEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import "./print.css";

/**
 * Puts `children` on a sheet of its own and prints it: `window.print()` with `@media print`, which
 * shows this sheet and hides the rest of the window. Printing happens once, when the sheet is
 * mounted; `onDone` is called when the print dialog is closed (`afterprint`), and the caller
 * removes the sheet.
 */
export function Printout({ children, onDone }: { children: ReactNode; onDone: () => void }) {
  const done = useRef(onDone);
  useEffect(() => {
    done.current = onDone;
  }, [onDone]);

  useEffect(() => {
    const finished = () => done.current();
    window.addEventListener("afterprint", finished, { once: true });
    window.print();
    return () => window.removeEventListener("afterprint", finished);
  }, []);

  return createPortal(
    <div className="pr-sheet" data-testid="print-sheet">
      {children}
    </div>,
    document.body,
  );
}

/** The time of day in the window's language, "12:20" for the sheet's printed-at line. */
export function useTimeOfDay(): (at: Date, seconds?: boolean) => string {
  const { i18n } = useTranslation();
  const locale = i18n.language === "en" ? "en-GB" : "ru-RU";
  return (at, seconds = false) =>
    at.toLocaleTimeString(locale, {
      hour: "2-digit",
      minute: "2-digit",
      second: seconds ? "2-digit" : undefined,
      hour12: false,
    });
}
