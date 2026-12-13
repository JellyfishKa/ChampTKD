import { useId, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { finishMatSession } from "../api";

type Finished = (backupPath: string | null) => void;

function failureMessage(error: unknown) {
  switch (error) {
    case "A bout is still on the board": return "matSession.activeBout";
    case "lan.pendingBeforeJoin":
    case "lan.rebindBusy":
    case "matSession.backupFailed":
    case "matSession.saveFailed":
    case "matSession.notOpen": return error;
    default: return "matSession.failed";
  }
}

function ConfirmSessionEnd({ backup, unavailable, onFinished, onClose }: {
  backup: boolean; unavailable: boolean; onFinished: Finished; onClose: () => void;
}) {
  const { t } = useTranslation();
  const dialog = useRef<HTMLDialogElement>(null);
  const title = useId();
  const detail = useId();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useLayoutEffect(() => {
    if (!dialog.current?.open) dialog.current?.showModal();
  }, []);

  async function finish() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const path = await finishMatSession(backup);
      onFinished(path);
    } catch (reason) {
      setError(failureMessage(reason));
      setBusy(false);
    }
  }

  return (
    <dialog className="mat-session-dialog" ref={dialog} aria-labelledby={title} aria-describedby={detail}
      onClose={onClose} onCancel={(event) => { if (busy) event.preventDefault(); }}
      // The service menu beneath this dialog has its own window-level keyboard shortcuts.
      onKeyDown={(event) => event.stopPropagation()}>
      <h1 id={title}>{t(backup ? "matSession.resetTitle" : "matSession.finishTitle")}</h1>
      <div id={detail}>
        <p>{t(!backup && unavailable ? "matSession.forget" : "matSession.localOnly")}</p>
        {!backup && !unavailable && <p>{t("matSession.waitForLogs")}</p>}
        {!backup && unavailable && <p className="mat-session-warning">{t("matSession.unavailable")}</p>}
        {backup && <p className="mat-session-warning">{t("matSession.backupWarning")}</p>}
      </div>
      {error && <p role="alert">{t(error)}</p>}
      <div className="mat-session-buttons">
        <button type="button" className="home-button" disabled={busy} autoFocus onClick={() => dialog.current?.close()}>
          {t("matSession.cancel")}
        </button>
        <button type="button" className="home-button home-button-primary" disabled={busy} onClick={() => void finish()}>
          {t(busy ? "matSession.finishing" : backup ? "matSession.confirmReset" : "matSession.confirmFinish")}
        </button>
      </div>
    </dialog>
  );
}

export default function MatSessionActions({ onFinished, disabled = false, unavailable = false }: {
  onFinished: Finished; disabled?: boolean; unavailable?: boolean;
}) {
  const { t } = useTranslation();
  const [action, setAction] = useState<"finish" | "reset" | null>(null);
  return <>
    <button className="home-button" type="button" aria-haspopup="dialog" disabled={disabled}
      onClick={() => setAction("finish")}>{t("matSession.finish")}</button>
    <button className="home-button home-button-subtle" type="button" aria-haspopup="dialog" disabled={disabled}
      onClick={() => setAction("reset")}>{t("matSession.reset")}</button>
    {action && <ConfirmSessionEnd backup={action === "reset"} unavailable={unavailable}
      onFinished={onFinished} onClose={() => setAction(null)} />}
  </>;
}
