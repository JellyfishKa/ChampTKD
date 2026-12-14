import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  assignHostCategory, cancelHostCategoryAssignment, getHostCategoryOverview,
  type HostCategoryOverview, type SecretaryDivision,
} from "../api";
import { Dialog } from "../operator/Dialog";

type Props = { division: SecretaryDivision; onClose: () => void; onSaved: () => void };
const failure = (reason: unknown) => typeof reason === "string" && reason.startsWith("operator.assignment.")
  ? reason : "operator.assignment.failed";

/** Reuse the host's two-phase move without opening or changing the local mat. */
export default function TransferCategory({ division, onClose, onSaved }: Props) {
  const { t } = useTranslation();
  const [overview, setOverview] = useState<HostCategoryOverview>();
  const [version, setVersion] = useState<string>();
  const [destination, setDestination] = useState(division.mat);
  const [confirmed, setConfirmed] = useState(false);
  const [waiting, setWaiting] = useState<{ to: number; revision: string | null } | null>(null);
  const pending = waiting !== null;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [loadError, setLoadError] = useState("");
  const [reload, setReload] = useState(0);
  const category = overview?.divisions.find(row => row.secretary?.key === division.id);
  const label = division.code ? `${division.code} · ${division.name}` : division.name;
  const stale = Boolean(overview && (!category || !version || category.secretary?.version !== version ||
    (category.mat ?? 0) !== division.mat || category.label !== label)) ||
    error === "operator.assignment.stale" || error === "operator.assignment.missing";
  const watch = !stale && (pending || Boolean(category?.onBoard));
  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    async function read() {
      try {
        const value = await getHostCategoryOverview(true);
        if (!active) return;
        if (!value || value.client) {
          setLoadError("operator.assignment.hostOnly");
          return;
        }
        const row = value.divisions.find(d => d.secretary?.key === division.id);
        if (waiting && row && row.label === label) {
          const event = row.transfer;
          if (event && !event.requestedBy && event.fromMat === division.mat && event.toMat === waiting.to &&
              (row.mat ?? 0) === waiting.to && event.previousRevision === waiting.revision) {
            active = false;
            onSaved();
            return;
          }
          if (row.pendingTo === null || (row.pendingTo != null && row.pendingTo !== waiting.to)) {
            setWaiting(null);
            setError("operator.assignment.expired");
          }
        }
        // A poll may update readiness but must never silently adopt a new assignment.
        setVersion(previous => previous ?? row?.secretary?.version);
        setOverview(value);
        setLoadError("");
      } catch (reason) {
        if (active) setLoadError(failure(reason));
      } finally {
        if (active && watch) timer = setTimeout(() => void read(), 2000);
      }
    }
    void read();
    return () => { active = false; clearTimeout(timer); };
  }, [division.id, division.mat, label, onSaved, reload, waiting, watch]);

  async function close() {
    if (busy) return;
    if (pending && category && version && !stale) {
      setBusy(true);
      try {
        await cancelHostCategoryAssignment(category.id, version);
      } catch (reason) {
        setBusy(false);
        if (reason !== "operator.assignment.stale" && reason !== "operator.assignment.missing") {
          setError("operator.assignment.cancelFailed");
          return;
        }
      }
    }
    onClose();
  }

  const allowed = category && version && !loadError && !stale && !busy && !pending && !category.onBoard
    && destination !== division.mat && (!category.started || confirmed);
  async function apply() {
    if (!allowed) return;
    setBusy(true);
    setError("");
    try {
      await assignHostCategory(category.id, destination || null, confirmed, category.mat,
        category.assignmentRevision ?? undefined, version);
      onSaved();
    } catch (reason) {
      if (reason === "operator.assignment.waiting") setWaiting({ to: destination, revision: category.assignmentRevision ?? null });
      else setError(failure(reason));
      setReload(n => n + 1);
    } finally {
      setBusy(false);
    }
  }

  const message = stale ? "operator.assignment.stale" : loadError || error;
  const mats = new Map(overview?.mats.map(row => [row.mat, row]));
  return <Dialog title={t("operator.assignment.title")} onClose={() => void close()} actions={[
    { label: t("operator.assignment.cancel"), disabled: busy, onClick: () => void close() },
    ...pending ? [] : [{ label: t("operator.assignment.apply"),
      disabled: !allowed, onClick: () => void apply(), tone: "main" as const }],
  ]}>
    <strong>{label}</strong>
    <p>{division.mat ? t("operator.assignment.matNumber", { mat: division.mat }) : t("operator.assignment.unassigned")}</p>
    {message && <p role="alert">{t(message)}</p>}
    {loadError && !stale && <button type="button" className="op-button" disabled={busy}
      onClick={() => setReload(n => n + 1)}>{t("operator.assignment.reload")}</button>}
    {!overview && !message && <p role="status">{t("operator.assignment.loadingMats")}</p>}
    {category && !stale && <>
      <label>{t("operator.assignment.destination")}
        <select value={destination} disabled={busy || pending} onChange={event => {
          setDestination(Number(event.target.value));
          setConfirmed(false);
          setError("");
        }}>
          <option value="0">{t("operator.assignment.unassigned")}</option>
          {Array.from({ length: 50 }, (_, index) => {
            const mat = index + 1;
            const row = mats.get(mat);
            return <option key={mat} value={mat}>{t("operator.assignment.matNumber", { mat })}
              {row && ` · ${t("operator.assignment.categories")} ${row.categories} · ${t("operator.assignment.participants")} ${row.participants}`}
            </option>;
          })}
        </select>
      </label>
      {!destination && <p>{t("operator.assignment.zeroHint")}</p>}
      {category.started && !pending && <label>
        <input type="checkbox" checked={confirmed} disabled={busy} onChange={event => setConfirmed(event.target.checked)} />
        {t("operator.assignment.confirmStarted")}
      </label>}
      {category.onBoard && !message && <p role="alert">{t("operator.assignment.onBoard")}</p>}
      {pending && !message && !category.onBoard &&
        <p role="status">{t(category.released ? "operator.assignment.released" : "operator.assignment.waiting")}</p>}
    </>}
  </Dialog>;
}
