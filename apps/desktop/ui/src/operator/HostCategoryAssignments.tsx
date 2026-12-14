import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  assignHostCategory, cancelHostCategoryAssignment, getHostCategoryOverview, getCategoryPreview,
  type CategoryPreview, type HostCategory, type HostCategoryOverview,
} from "../api";
import type { DivisionRow } from "../lib/view";
import { ContextActions, type ContextTarget } from "./ContextActions";
import { Dialog } from "./Dialog";
import { DivisionList } from "./DivisionList";
import { HostCategoryFormat } from "./HostCategoryFormat";
import { BracketTree } from "./Bracket";

type Selection = { id: number; label: string; undoRevision?: string; source?: number };
type Menu = { id: number; label: string; target: ContextTarget };
type Waiting = { id: number; from: number; to: number | null; revision: string | null };

function wasDismissed(key: string) {
  try { return localStorage.getItem(key) === "1"; } catch { return false; }
}

function Preview({ category, take, close }: {
  category: HostCategory; take?: () => void; close: () => void;
}) {
  const { t } = useTranslation();
  const [view, setView] = useState<CategoryPreview | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    getCategoryPreview(category.id).then((value) => {
      if (!active) return;
      if (value.mat !== category.mat) setError("operator.assignment.stale");
      else setView(value);
    }).catch(() => { if (active) setError("operator.assignment.unavailable"); });
    return () => { active = false; };
  }, [category.id, category.mat]);
  return <Dialog wide title={category.label} onClose={close} actions={[
    { label: t("operator.events.close"), onClick: close },
    ...(take ? [{ label: t("operator.assignment.take"), onClick: take, disabled: !view || category.onBoard }] : []),
  ]}>
    <p>{t("operator.assignment.readOnly", { mat: category.mat })}</p>
    {category.onBoard && <p role="status">{t("operator.assignment.onBoard")}</p>}
    {error ? <p role="alert">{t(error)}</p> : !view ? <p role="status">{t("operator.assignment.loading")}</p>
      : view.bracket ? <div className="op-category-preview">
        <BracketTree bracket={view.bracket} readOnly onSelect={() => {}} onOpen={() => {}} />
      </div> : <>
        <p>{t("operator.assignment.noDraw")}</p>
        <ol>{view.entries.map((entry, index) => <li key={index}>{entry.name} · {entry.club}</li>)}</ol>
      </>}
  </Dialog>;
}

export function HostCategoryAssignments({ rows, onPick }: {
  rows: DivisionRow[];
  onPick: (row: DivisionRow) => void;
}) {
  const { t } = useTranslation();
  const [overview, setOverview] = useState<HostCategoryOverview | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [preview, setPreview] = useState<HostCategory | null>(null);
  const [loadError, setLoadError] = useState("");
  const [dismissed, setDismissed] = useState<Set<string>>(() => new Set());
  const [selection, setSelection] = useState<Selection | null>(null);
  const [formatSelection, setFormatSelection] = useState<HostCategory | null>(null);
  const [target, setTarget] = useState("");
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [pendingSource, setPendingSource] = useState<number | null>(null);
  const pending = pendingSource !== null;
  const waiting = useRef<Waiting | null>(null);
  const [lastMove, setLastMove] = useState<{
    id: number;
    label: string;
    fromMat: number | null;
    toMat: number | null;
    revision: string;
    invalidated?: boolean;
  } | null>(null);
  const overviewRequest = useRef(0);

  const refreshOverview = useCallback(async () => {
    const request = ++overviewRequest.current;
    const value = await getHostCategoryOverview().catch((reason) => {
      if (request === overviewRequest.current && typeof reason === "string" && reason.startsWith("operator.assignment.")) {
        setLoadError(reason === "operator.assignment.upgradeHead" ? reason : "operator.assignment.unavailable");
      }
      throw reason;
    });
    if (request === overviewRequest.current) {
      setLoadError("");
      setOverview(value ?? null);
      setLastMove((move) => {
        const row = value?.divisions.find((entry) => entry.id === move?.id);
        return move && (row?.mat !== move.toMat || row.assignmentRevision !== move.revision)
          ? { ...move, invalidated: true } : move;
      });
      const request = waiting.current;
      if (request && value) {
        const row = value.divisions.find(d => d.id === request.id);
        const event = row?.transfer;
        if (row && row.mat === request.to && event?.fromMat === request.from &&
          event.toMat === (request.to ?? 0) && event.previousRevision === request.revision &&
          event.requestedBy === (value.client ? value.currentMat : 0)) {
          if (!value.client) {
            setLastMove({ id: row.id, label: row.label, fromMat: request.from,
              toMat: request.to, revision: event.revision });
          }
          waiting.current = null;
          setPendingSource(null);
          setSelection(null);
          setError("");
        } else if (!row || row.mat !== request.from || (row.assignmentRevision ?? null) !== request.revision ||
          row.pendingTo === null || (row.pendingTo != null && row.pendingTo !== (request.to ?? 0))) {
          waiting.current = null;
          setPendingSource(null);
          setError(t(row?.mat === request.from && !row.pendingTo ? "operator.assignment.expired" : "operator.assignment.stale"));
        }
      }
    }
  }, [t]);

  const membership = rows.map((row) => row.id).join(",");
  useEffect(() => {
    void refreshOverview().catch(() => {});
    return () => { overviewRequest.current += 1; };
  }, [refreshOverview, membership]);

  function acceptOverview(value: HostCategoryOverview) {
    // A read that started before a successful write should not overwrite its result.
    overviewRequest.current += 1;
    setLoadError("");
    setOverview(value);
  }

  function rememberMove(value: HostCategoryOverview, id: number, label: string, fromMat: number | null, toMat: number | null) {
    acceptOverview(value);
    const revision = value.divisions.find((row) => row.id === id)?.assignmentRevision;
    setLastMove(revision ? { id, label, fromMat, toMat, revision } : null);
  }

  function openAssignment(id: number, label: string, destination: number | null, undoRevision?: string, source?: number) {
    setSelection({ id, label, undoRevision, source });
    setTarget(String(destination ?? 0));
    setConfirmed(false);
    setError("");
    void refreshOverview().catch(() => setError(t("operator.assignment.failed")));
  }

  function takeHere(entry: HostCategory) {
    if (!entry.mat || !overview?.currentMat || entry.mat === overview.currentMat) return;
    setPreview(null);
    openAssignment(entry.id, entry.label, overview.currentMat, entry.assignmentRevision ?? undefined, entry.mat);
  }

  async function closeAssignment() {
    if (busy || !selection) return;
    setBusy(true);
    try {
      if (pending && !changedSource && category?.mat === pendingSource) {
        await cancelHostCategoryAssignment(selection.id);
      }
      waiting.current = null;
      setPendingSource(null);
      setSelection(null);
      setError("");
    } catch {
      if (overview?.client) {
        waiting.current = null;
        setPendingSource(null);
        setSelection(null);
        setLoadError("operator.assignment.claimExpires");
      } else setError(t("operator.assignment.cancelFailed"));
    } finally {
      setBusy(false);
    }
  }

  const category = overview?.divisions.find((row) => row.id === selection?.id);
  const onBoardHere = rows.some((row) => row.id === category?.id && row.onBoard);
  const onBoard = category?.onBoard || onBoardHere || (overview?.client && rows.some((row) => row.onBoard));
  const changedSource = !pending && selection?.source !== undefined &&
    (category?.mat !== selection.source || (category.assignmentRevision ?? undefined) !== selection.undoRevision);
  // The old mat can refresh its empty queue before its release ACK reaches the
  // head. Keep observing the pending transfer until the final assignment arrives.
  const observing = pending || !!(selection && onBoard) || !!loadError ||
    !!overview?.divisions.some(d => d.pendingTo != null);
  const watchHost = !!overview && !overview.client && overview.divisions.some(d => d.formatLocked);
  useEffect(() => {
    if (!observing && !watchHost) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      await refreshOverview().catch(() => {});
      if (active) timer = setTimeout(poll, observing ? 1500 : 5000);
    };
    timer = setTimeout(poll, observing ? 1500 : 5000);
    return () => { active = false; clearTimeout(timer); };
  }, [observing, watchHost, refreshOverview]);
  const take = !!overview?.client || selection?.source !== undefined;
  const canApply = !!category && !changedSource && !onBoard && !pending && (take || !category.started || confirmed)
    && Number(target) !== (category.mat ?? 0);
  async function apply() {
    if (!canApply || !selection || busy) return;
    setBusy(true);
    setError("");
    const fromMat = pendingSource ?? selection.source ?? category.mat;
    const toMat = Number(target) || null;
    try {
      const value = await assignHostCategory(selection.id, toMat, take || confirmed, fromMat, selection.undoRevision);
      if (value.client) {
        acceptOverview(value);
      } else rememberMove(value, selection.id, selection.label, fromMat, toMat);
      setPendingSource(null);
      setSelection(null);
    } catch (reason) {
      if (reason === "operator.assignment.stale") setConfirmed(false);
      showMoveError(reason, category, toMat);
      void refreshOverview().catch(() => {});
    } finally {
      setBusy(false);
    }
  }

  async function quickMove(cat: HostCategory, destinationMat: number) {
    if (busy) return;
    const catOnBoard = cat.onBoard || rows.some((row) => row.id === cat.id && row.onBoard);
    if (catOnBoard || cat.started) {
      openAssignment(cat.id, cat.label, destinationMat);
      return;
    }
    setBusy(true);
    setError("");
    try {
      const value = await assignHostCategory(cat.id, destinationMat, false, cat.mat);
      rememberMove(value, cat.id, cat.label, cat.mat, destinationMat);
    } catch (reason) {
      openAssignment(cat.id, cat.label, destinationMat);
      showMoveError(reason, cat, destinationMat);
    } finally {
      setBusy(false);
    }
  }

  function showMoveError(reason: unknown, entry: HostCategory, to: number | null) {
    const message = typeof reason === "string" ? reason : "operator.assignment.failed";
    if (entry.mat && (message === "operator.assignment.waiting" || message === "operator.assignment.unavailable" && overview?.client)) {
      waiting.current = { id: entry.id, from: entry.mat, to, revision: entry.assignmentRevision ?? null };
      setPendingSource(entry.mat);
      if (message === "operator.assignment.unavailable") setLoadError(message);
      return;
    }
    if (message === "operator.assignment.stale" || message === "operator.assignment.missing") setPendingSource(null);
    if (message !== "operator.assignment.waiting") {
      setError(message.startsWith("operator.assignment.") || message.startsWith("secretary.errors.") || message.startsWith("lan.") ? t(message) : t("operator.assignment.failed"));
    }
  }

  const moved = overview?.divisions.find((row) => row.id === lastMove?.id);
  const stale = lastMove && (lastMove.invalidated || moved?.mat !== lastMove.toMat || moved.assignmentRevision !== lastMove.revision);
  async function undoLastMove() {
    if (!lastMove || busy || stale) return;
    setBusy(true);
    setError("");
    try {
      acceptOverview(await assignHostCategory(lastMove.id, lastMove.fromMat, false, lastMove.toMat, lastMove.revision));
      setLastMove(null);
    } catch (reason) {
      if (reason === "operator.assignment.stale" || reason === "operator.assignment.missing") {
        setLastMove({ ...lastMove, invalidated: true });
        void refreshOverview().catch(() => {});
      } else {
        openAssignment(lastMove.id, lastMove.label, lastMove.fromMat, lastMove.revision);
        if (moved) showMoveError(reason, moved, lastMove.fromMat);
      }
    } finally {
      setBusy(false);
    }
  }

  const menuCategory = overview?.divisions.find((row) => row.id === menu?.id);
  const localRow = menuCategory && (overview?.client ? menuCategory.mat === overview.currentMat : !menuCategory.formatLocked)
    ? rows.find((row) => row.id === menuCategory.id) : undefined;
  const quickMoveActions = menu && menuCategory && overview && !overview.client && overview.mats.length <= 3
    ? overview.mats
      .filter((m) => m.mat !== menuCategory.mat && (!menuCategory.mat || m.mat !== overview.currentMat))
      .map((m) => ({
        label: t("operator.assignment.quickMove", { mat: m.mat }),
        run: () => { void quickMove(menuCategory, m.mat); },
      }))
    : [];
  const menuActions = menu && menuCategory ? [
    ...(localRow ? [{
      label: t(localRow.state === "Finished" ? "operator.assignment.openResults" : "operator.assignment.openCategory"),
      run: () => onPick(localRow),
    }] : []),
    ...(!localRow && menuCategory.mat !== null ? [{
      label: t("operator.assignment.preview"),
      run: () => setPreview(menuCategory),
    }] : []),
    ...(menuCategory.mat && overview?.currentMat && menuCategory.mat !== overview.currentMat ? [{
      label: t("operator.assignment.take"),
      run: () => takeHere(menuCategory),
    }] : []),
    ...(!overview?.client && menuCategory.boutFormat ? [{
      label: t("operator.assignment.format"),
      run: () => setFormatSelection({
        ...menuCategory,
        label: menu.label,
        started: menuCategory.started || !!localRow?.played || localRow?.state === "Finished" || localRow?.state === "Running",
        onBoard: menuCategory.onBoard || !!localRow?.onBoard,
      }),
    }] : []),
    ...quickMoveActions,
    ...(!overview?.client ? [{
      label: t(menuCategory.mat === null ? "operator.assignment.assign" : "operator.assignment.move"),
      run: () => openAssignment(menu.id, menu.label, menuCategory.mat),
    }] : []),
    ...(overview?.client || menuCategory.mat === null ? [] : [{
      label: t("operator.assignment.remove"),
      run: () => openAssignment(menu.id, menu.label, null),
    }]),
  ] : [];

  const localMat = overview?.currentMat;
  const transferKey = (entry: HostCategory) => `category-transfer:${localMat}:${entry.transfer?.revision}`;
  const changed = localMat && overview?.divisions.filter(entry => {
    const event = entry.transfer;
    if (!event || (!overview.client && !event.requestedBy)) return false;
    if (event.fromMat !== localMat && event.toMat !== localMat) return false;
    const key = transferKey(entry);
    return !dismissed.has(key) && !wasDismissed(key);
  }).sort((a,b) => b.transfer!.seq - a.transfer!.seq)[0];
  const claimed = changed || null;
  const transfer = claimed?.transfer;
  const took = transfer?.toMat === localMat;
  const received = claimed && took && rows.find((row) => row.id === claimed.id);
  function dismiss() {
    if (!claimed) return;
    const key = transferKey(claimed);
    setDismissed(previous => new Set(previous).add(key));
    try { localStorage.setItem(key, "1"); } catch { /* In-memory dismissal remains available. */ }
  }
  const undoBanner = loadError ? <div className="op-undo-move" role="alert">
    <span>{t(loadError)}</span>
    <button type="button" className="op-button" onClick={() => { void refreshOverview().catch(() => {}); }}>
      {t("operator.assignment.retry")}
    </button>
  </div> : claimed && transfer ? <div className="op-undo-move" role="status">
    <span>{t(!took ? transfer.toMat ? "operator.assignment.taken" : "operator.assignment.removed"
      : !received ? "operator.assignment.syncing"
      : transfer.requestedBy ? "operator.assignment.received" : "operator.assignment.assignedHere",
      { category: claimed.label, mat: took ? transfer.fromMat : transfer.toMat })}</span>
    {received && <button type="button" className="op-button" onClick={() => { dismiss(); onPick(received); }}>
      {t("operator.assignment.openCategory")}
    </button>}
    <button type="button" className="op-button" aria-label={t("operator.events.close")} onClick={dismiss}>×</button>
  </div> : lastMove ? (
    <div className="op-undo-move" role={stale ? "alert" : "status"}>
      <span>
        {stale ? <>
          {lastMove.label} · {moved ? t("operator.assignment.stale") : t("operator.assignment.missing")}
          {moved && moved.mat !== lastMove.toMat && <> {moved.mat === null ? t("operator.assignment.unassigned") : t("operator.assignment.matNumber", { mat: moved.mat })}</>}
        </> : lastMove.toMat === null
          ? t("operator.assignment.movedUnassigned", { category: lastMove.label })
          : t("operator.assignment.movedNotice", { category: lastMove.label, mat: lastMove.toMat })}
      </span>
      <div className="op-undo-move-actions">
        {!stale && <button type="button" className="op-button" disabled={busy} onClick={() => { void undoLastMove(); }}>
          {t("operator.assignment.undoMoveBtn")}
        </button>}
        <button type="button" className="op-button" aria-label={t("operator.events.close")} onClick={() => setLastMove(null)}>
          ×
        </button>
      </div>
    </div>
  ) : null;

  return <>
    <DivisionList rows={rows} onPick={onPick} overview={overview ?? undefined} menuId={menu?.id} undoBanner={undoBanner}
      onPreview={setPreview}
      onManage={overview ? (entry, contextTarget) => {
        setMenu({ id: entry.id, label: entry.label, target: contextTarget });
        void refreshOverview().catch(() => {});
      } : undefined}
      onOpenMat={overview ? () => { void refreshOverview().catch(() => {}); } : undefined}
      onOverview={overview && !overview.client ? () => {
        const first = overview.divisions[0];
        openAssignment(first?.id ?? 0, first?.label ?? "", first?.mat ?? null);
      } : undefined} />
    {menu && menuCategory && <ContextActions target={menu.target} label={menu.label}
      actions={menuActions} onClose={() => setMenu(null)} />}
    {preview && <Preview category={preview} close={() => setPreview(null)}
      take={preview.mat && overview?.currentMat && preview.mat !== overview.currentMat ? () => takeHere(preview) : undefined} />}
    {formatSelection && <HostCategoryFormat category={formatSelection}
      onClose={() => setFormatSelection(null)} onSaved={(value) => {
        acceptOverview(value);
        setFormatSelection(null);
      }} />}
    {selection && <Dialog title={t(take ? "operator.assignment.take" : "operator.assignment.title")} onClose={() => { void closeAssignment(); }} actions={[
      { label: t("operator.assignment.cancel"), disabled: busy, onClick: () => { void closeAssignment(); } },
      ...pending ? [] : [{ label: t(take ? "operator.assignment.take" : "operator.assignment.apply"), disabled: busy || !canApply, onClick: () => { void apply(); } }],
    ]}>
      <div className="op-assignment-content">
        {category && <div>
          <strong>{selection.label}</strong>
          <p>{category.mat === null ? t("operator.assignment.unassigned") : t("operator.assignment.matNumber", { mat: category.mat })}</p>
        </div>}
        {error && <p role="alert">{error}</p>}
        {pending && !error && <p role="status">{t(loadError ? "operator.assignment.checking"
          : category?.released ? "operator.assignment.released" : "operator.assignment.waiting")}</p>}
        {changedSource && !error && <p role="alert">{t("operator.assignment.stale")}</p>}
        {onBoard && <p role="alert">{t("operator.assignment.onBoard")}</p>}
        {!overview && <p role="alert">{t("operator.assignment.hostOnly")}</p>}
        {category && <>
          {take ? !pending && <p>{t("operator.assignment.claimHint", { mat: overview?.currentMat })}</p> : <label>{t("operator.assignment.destination")}
            <select value={target} disabled={busy || pending} onChange={(event) => setTarget(event.target.value)}>
              <option value="0">{t("operator.assignment.unassigned")}</option>
              {overview?.mats.map((mat) => <option key={mat.mat} value={mat.mat}>
                {t("operator.assignment.matNumber", { mat: mat.mat })}
                {overview.mats.length > 3 && ` · ${t("operator.assignment.categories")} ${mat.categories} · ${t("operator.assignment.participants")} ${mat.participants}`}
              </option>)}
            </select>
          </label>}
          {target === "0" && <p>{t("operator.assignment.zeroHint")}</p>}
          {!take && category.started && !pending && <label>
            <input type="checkbox" checked={confirmed} disabled={busy} onChange={(event) => setConfirmed(event.target.checked)} />
            {t("operator.assignment.confirmStarted")}
          </label>}
        </>}
        {!take && <table>
          <caption>{t("operator.assignment.overview")}</caption>
          <thead><tr>
            <th>{t("operator.assignment.mat")}</th>
            <th>{t("operator.assignment.categories")}</th>
            <th>{t("operator.assignment.participants")}</th>
          </tr></thead>
          <tbody>
            {overview?.mats.map((mat) => <tr key={mat.mat}><th>{mat.mat}</th><td>{mat.categories}</td><td>{mat.participants}</td></tr>)}
            <tr>
              <th>{t("operator.assignment.unassigned")}</th>
              <td>{overview?.divisions.filter((row) => row.mat === null).length ?? 0}</td>
              <td>{overview?.divisions.reduce((n, row) => n + (row.mat === null ? row.participants : 0), 0) ?? 0}</td>
            </tr>
          </tbody>
        </table>}
        {!take && !!overview?.divisions.length && <details>
          <summary>{t("operator.assignment.allCategories")}</summary>
          <ul>{overview.divisions.map((row) => <li key={row.id}>
            <button type="button" disabled={busy || pending} aria-pressed={row.id === selection.id}
              onClick={() => {
                setSelection({ id: row.id, label: row.label });
                setTarget(String(row.mat ?? 0));
                setConfirmed(false);
                setError("");
              }}>
              {row.label} · {row.mat === null ? t("operator.assignment.unassigned") : t("operator.assignment.matNumber", { mat: row.mat })} · {row.participants}
            </button>
          </li>)}</ul>
        </details>}
      </div>
    </Dialog>}
  </>;
}
