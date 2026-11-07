import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { logUiError, onMatPanic, onMatUnavailable, onOperatorView } from "../api";

/**
 * The shell's word about the mat itself: a fault it recovered from, which stays until the
 * operator has read it, and a mat that cannot be opened, which goes once the mat is back. Both
 * are in words by their kind; the reasons' own text is in the log only.
 */
export default function MatNotices() {
  const { t, i18n } = useTranslation();
  const [panicked, setPanicked] = useState(false);
  const [unavailable, setUnavailable] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    const stops: (() => void)[] = [];
    const keep = (p: Promise<() => void>) =>
      p.then(
        (stop) => (active ? stops.push(stop) : stop()),
        (e) => logUiError(`Failed to listen to the mat: ${String(e)}`),
      );
    keep(onMatPanic(() => active && setPanicked(true)));
    keep(onMatUnavailable((u) => active && setUnavailable(u.kind)));
    keep(onOperatorView(() => active && setUnavailable(null)));
    return () => {
      active = false;
      stops.forEach((stop) => stop());
    };
  }, []);

  const unavailableKey =
    unavailable !== null && i18n.exists(`mat.unavailable.${unavailable}`)
      ? `mat.unavailable.${unavailable}`
      : "mat.unavailable.other";

  return (
    <>
      {unavailable !== null && (
        <p role="alert" className="mat-notice">
          {t(unavailableKey)}
        </p>
      )}
      {panicked && (
        <p role="alert" className="mat-notice">
          {t("mat.panic")}{" "}
          <button type="button" onClick={() => setPanicked(false)}>
            {t("mat.dismiss")}
          </button>
        </p>
      )}
    </>
  );
}
