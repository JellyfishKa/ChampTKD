import { useEffect, useEffectEvent, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import {
  assignHostCategory, cancelHostCategoryAssignment, getHostCategoryOverview,
  type HostCategoryOverview, type SecretaryDivision,
} from "../api";
import { Dialog } from "../operator/Dialog";

type Props = { division: SecretaryDivision; matHints?: Record<number, string>; onClose: () => void; onSaved: () => void };
type OverviewRequest = RefObject<Promise<HostCategoryOverview | null> | null>;
const failure = (reason: unknown) => typeof reason === "string" && reason.startsWith("operator.assignment.")
  ? reason : "operator.assignment.failed";

/** Reuse the host's two-phase move without opening or changing the local mat. */
export default function TransferCategory(props: Props) {
  const request = useRef<Promise<HostCategoryOverview | null>>(null);
  return <TransferCategoryDialog key={props.division.id} {...props} request={request} />;
}

function TransferCategoryDialog({ division, matHints, onClose, onSaved, request }: Props & { request: OverviewRequest }) {
  const { t } = useTranslation();
  const [overview, setOverview] = useState<HostCategoryOverview>();
  const [assignment, setAssignment] = useState<{ version: string; revision: string | null }>();
  const [destination, setDestination] = useState(division.mat);
  const [confirmed, setConfirmed] = useState(false);
  const [waiting, setWaiting] = useState<{ to: number; revision: string | null } | null>(null);
  const pending = waiting !== null;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [loadError, setLoadError] = useState("");
  const [reload, setReload] = useState(0);
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  const notifySaved = useEffectEvent(() => onSaved());
  const category = overview?.divisions.find(row => row.secretary?.key === division.id);
  const label = division.code ? `${division.code} · ${division.name}` : division.name;
  const stale = Boolean(overview && (!category || !assignment || category.secretary?.version !== assignment.version ||
    (category.assignmentRevision ?? null) !== assignment.revision ||
    (category.mat ?? 0) !== division.mat || category.label !== label)) ||
    error === "operator.assignment.stale" || error === "operator.assignment.missing";
  useEffect(() => {
    if (busy || stale) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    async function read() {
      // A retry or category change must wait for the previous read, but not use its snapshot.
      while (request.current) {
        try { await request.current; } catch { /* The previous read handles its own error. */ }
        if (!active) return;
      }
      try {
        const operation = getHostCategoryOverview(true);
        request.current = operation;
        let value: HostCategoryOverview | null;
        try {
          value = await operation;
        } finally {
          request.current = null;
        }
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
            notifySaved();
            return;
          }
          if (row.pendingTo === null || (row.pendingTo != null && row.pendingTo !== waiting.to)) {
            setWaiting(null);
            setError("operator.assignment.expired");
          }
        } else if (!waiting && row && row.label === label && row.pendingTo != null) {
          setWaiting({ to: row.pendingTo, revision: row.assignmentRevision ?? null });
          setDestination(row.pendingTo);
        }
        // Readiness can change; the original assignment tokens cannot.
        if (row?.secretary) {
          const initial = { version: row.secretary.version, revision: row.assignmentRevision ?? null };
          setAssignment(previous => previous ?? initial);
        }
        setOverview(value);
        setLoadError("");
      } catch (reason) {
        if (active) setLoadError(failure(reason));
      } finally {
        if (active) timer = setTimeout(() => void read(), 2000);
      }
    }
    void read();
    return () => { active = false; clearTimeout(timer); };
  }, [busy, division.id, division.mat, label, reload, request, stale, waiting]);

  async function close() {
    if (busy) return;
    if (pending && category && assignment && !stale) {
      setBusy(true);
      try {
        await cancelHostCategoryAssignment(category.id, assignment.version);
      } catch (reason) {
        if (!mounted.current) return;
        setBusy(false);
        if (reason !== "operator.assignment.stale" && reason !== "operator.assignment.missing") {
          setError("operator.assignment.cancelFailed");
          return;
        }
      }
    }
    if (mounted.current) onClose();
  }

  const allowed = category && assignment && !loadError && !stale && !busy && !pending && !category.onBoard
    && destination !== division.mat && (!category.started || confirmed);
  async function apply() {
    if (!allowed) return;
    setBusy(true);
    setError("");
    try {
      await assignHostCategory(category.id, destination || null, confirmed, category.mat,
        assignment.revision ?? undefined, assignment.version);
      if (mounted.current) onSaved();
    } catch (reason) {
      if (!mounted.current) return;
      if (reason === "operator.assignment.waiting") setWaiting({ to: destination, revision: assignment.revision });
      else setError(failure(reason));
      setReload(n => n + 1);
    } finally {
      if (mounted.current) setBusy(false);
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
            const hint = matHints?.[mat];
            return <option key={mat} value={mat}>{t("operator.assignment.matNumber", { mat })}
              {row && ` · ${t("operator.assignment.categories")} ${row.categories} · ${t("operator.assignment.participants")} ${row.participants}`}
              {hint && ` · ${hint}`}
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
