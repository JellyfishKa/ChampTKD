import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { logUiError, onLanBracketSync, onMatPanic, onMatUnavailable, syncLanResults, type LanBracketNotice } from "../api";

export interface MatNoticeState {
  /** The mat stopped on a fault and was opened again: told until the operator has read it. */
  panicked: boolean;
  /** Why the mat cannot be opened, by kind; `null` once the mat is back. */
  unavailable: string | null;
  lanBracket: LanBracketNotice | null;
}

/**
 * The shell's word about the mat itself, kept by the window and not by the screen that shows it,
 * so a notice is not lost when the start screen gives way to the operator's. `matBack` is called
 * for every view of the mat: the mat is open again.
 */
export function useMatNotices(enabled: boolean) {
  const [state, setState] = useState<MatNoticeState>({ panicked: false, unavailable: null, lanBracket: null });

  useEffect(() => {
    if (!enabled) return;
    let active = true;
    const stops: (() => void)[] = [];
    const keep = (p: Promise<() => void>) =>
      p.then(
        (stop) => (active ? stops.push(stop) : stop()),
        (e) => logUiError(`Failed to listen to the mat: ${String(e)}`),
      );
    keep(onLanBracketSync((lanBracket) => active && setState((s) => s.lanBracket === lanBracket ? s : { ...s, lanBracket })));
    keep(onMatPanic(() => active && setState((s) => ({ ...s, panicked: true }))));
    keep(onMatUnavailable((u) => active && setState((s) => ({ ...s, unavailable: u.kind }))));
    return () => {
      active = false;
      stops.forEach((stop) => stop());
    };
  }, [enabled]);

  const matBack = useCallback(() => setState((s) => (s.unavailable === null ? s : { ...s, unavailable: null })), []);
  const dismiss = useCallback(() => setState((s) => ({ ...s, panicked: false })), []);
  const clear = useCallback(() => setState({ panicked: false, unavailable: null, lanBracket: null }), []);
  return { state, matBack, dismiss, clear };
}

function SyncRetryNotice() {
  const { t } = useTranslation();
  const [syncing, setSyncing] = useState(false);
  const [syncFeedback, setSyncFeedback] = useState<"lan.syncDone" | "lan.syncFailed" | LanBracketNotice | null>(null);
  async function retrySync() {
    if (syncing) return;
    setSyncFeedback(null);
    setSyncing(true);
    try {
      await syncLanResults();
      setSyncFeedback("lan.syncDone");
    } catch (error) {
      setSyncFeedback(error === "lan.bracketWaiting" || error === "lan.bracketConflict" ||
        error === "lan.backupRecoveryConflict" || error === "lan.pairingExpired" ? error : "lan.syncFailed");
    } finally {
      setSyncing(false);
    }
  }
  return <>
    <p className="mat-notice mat-sync-retry">
      <span>{t("lan.syncRetrying")} <a href="#/lan">{t("lan.connection")}</a></span>
      <button type="button" disabled={syncing} onClick={() => void retrySync()}>
        {t(syncing ? "lan.syncRunning" : "lan.syncNow")}
      </button>
    </p>
    {syncFeedback && <p className="mat-sync-feedback">{t(syncFeedback)}</p>}
  </>;
}

/** The notices in words by their kind; the reasons' own text is in the log only. */
export default function MatNotices({ panicked, unavailable, lanBracket, onDismiss }: MatNoticeState & { onDismiss: () => void }) {
  const { t, i18n } = useTranslation();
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
      <div aria-live="polite" aria-atomic="true" className="mat-sync-status">
        {lanBracket === "lan.syncRetrying" && <SyncRetryNotice />}
      </div>
      {lanBracket && lanBracket !== "lan.syncRetrying" && <p role="alert" className="mat-notice">
        <span>{t(lanBracket)}{lanBracket === "lan.pairingExpired" && <> <a href="#/lan">{t("lan.connection")}</a></>}</span>
      </p>}
      {panicked && (
        <p role="alert" className="mat-notice">
          {t("mat.panic")}{" "}
          <button type="button" onClick={onDismiss}>
            {t("mat.dismiss")}
          </button>
        </p>
      )}
    </>
  );
}
