import { useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { lanRebindAvailable, rebindLanMat } from "../api";

const rebindErrors = new Set([
  "lan.rebindInvalidAddress", "lan.rebindUnavailable", "lan.rebindIdentity",
  "lan.rebindNotReady", "lan.rebindBusy", "lan.rebindSaveFailed", "lan.pairingExpired",
]);

export function LanRebind({ disabled = false, onBusyChange }: {
  disabled?: boolean; onBusyChange?: (busy: boolean) => void;
}) {
  const { t } = useTranslation();
  const [available, setAvailable] = useState(false);
  const [address, setAddress] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void Promise.resolve(lanRebindAvailable()).then((value) => {
      if (active) setAvailable(value === true);
    }).catch(() => {});
    return () => { active = false; };
  }, []);

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (disabled || busy || !address.trim()) return;
    setNotice(null);
    setBusy(true);
    onBusyChange?.(true);
    try {
      await rebindLanMat(address.trim());
      setNotice("lan.rebindSaved");
    } catch (error) {
      setNotice(typeof error === "string" && rebindErrors.has(error) ? error : "lan.rebindFailed");
    } finally {
      setBusy(false);
      onBusyChange?.(false);
    }
  }

  if (!available) return null;
  return (
    <section className="home-equipment" aria-labelledby="lan-rebind-heading">
      <div>
        <h3 id="lan-rebind-heading">{t("lan.rebindTitle")}</h3>
        <p id="lan-rebind-hint">{t("lan.rebindHint")}</p>
      </div>
      <form className="lan-join" aria-labelledby="lan-rebind-heading" onSubmit={(event) => void save(event)} aria-busy={busy}>
        <label htmlFor="lan-rebind-address">{t("lan.rebindNewAddress")}
          <input id="lan-rebind-address" type="text" required value={address} autoComplete="off" spellCheck={false}
            aria-describedby="lan-rebind-hint" onChange={(event) => { setAddress(event.target.value); setNotice(null); }} />
        </label>
        <button type="submit" className="home-button" disabled={disabled || busy}>{t(busy ? "lan.rebindChecking" : "lan.rebindApply")}</button>
        {notice === "lan.rebindSaved" && <a className="home-button home-button-subtle" href="#/">{t("secretary.back")}</a>}
        {notice && <p role={notice === "lan.rebindSaved" ? "status" : "alert"}>{t(notice)}</p>}
      </form>
    </section>
  );
}
