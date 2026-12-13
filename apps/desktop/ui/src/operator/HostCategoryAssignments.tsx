import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  assignHostCategory, cancelHostCategoryAssignment, getHostCategoryOverview,
  type HostCategory, type HostCategoryOverview,
} from "../api";
import type { DivisionRow } from "../lib/view";
import { ContextActions, type ContextTarget } from "./ContextActions";
import { Dialog } from "./Dialog";
import { DivisionList } from "./DivisionList";
import { HostCategoryFormat } from "./HostCategoryFormat";

type Selection = { id: number; label: string; undoRevision?: string };
type Menu = { id: number; label: string; target: ContextTarget };

export function HostCategoryAssignments({ rows, onPick }: {
  rows: DivisionRow[];
  onPick: (row: DivisionRow) => void;
}) {
  const { t } = useTranslation();
  const [overview, setOverview] = useState<HostCategoryOverview | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [selection, setSelection] = useState<Selection | null>(null);
  const [formatSelection, setFormatSelection] = useState<HostCategory | null>(null);
  const [target, setTarget] = useState("");
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [pendingSource, setPendingSource] = useState<number | null>(null);
  const pending = pendingSource !== null;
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
    const value = await getHostCategoryOverview();
    if (request === overviewRequest.current) {
      setOverview(value ?? null);
      setLastMove((move) => {
        const row = value?.divisions.find((entry) => entry.id === move?.id);
        return move && (row?.mat !== move.toMat || row.assignmentRevision !== move.revision)
          ? { ...move, invalidated: true } : move;
      });
    }
  }, []);

  useEffect(() => {
    void refreshOverview().catch(() => {});
    return () => { overviewRequest.current += 1; };
  }, [refreshOverview]);

  function acceptOverview(value: HostCategoryOverview) {
    // A read that started before a successful write should not overwrite its result.
    overviewRequest.current += 1;
    setOverview(value);
  }

  function rememberMove(value: HostCategoryOverview, id: number, label: string, fromMat: number | null, toMat: number | null) {
    acceptOverview(value);
    const revision = value.divisions.find((row) => row.id === id)?.assignmentRevision;
    setLastMove(revision ? { id, label, fromMat, toMat, revision } : null);
  }

  function openAssignment(id: number, label: string, destination: number | null, undoRevision?: string) {
    setSelection({ id, label, undoRevision });
    setTarget(String(destination ?? 0));
    setConfirmed(false);
    setError("");
    void refreshOverview().catch(() => setError(t("operator.assignment.failed")));
  }

  async function closeAssignment() {
    if (busy || !selection) return;
    setBusy(true);
    try {
      if (pending) await cancelHostCategoryAssignment(selection.id);
      setPendingSource(null);
      setSelection(null);
      setError("");
    } catch {
      setError(t("operator.assignment.cancelFailed"));
    } finally {
      setBusy(false);
    }
  }

  const category = overview?.divisions.find((row) => row.id === selection?.id);
  const onBoardHere = rows.some((row) => row.id === category?.id && row.onBoard);
  const onBoard = category?.onBoard || onBoardHere;
  useEffect(() => {
    if (!selection || (!pending && !onBoard)) return;
    const timer = setInterval(() => {
      void refreshOverview().catch(() => {});
    }, 2000);
    return () => clearInterval(timer);
  }, [selection, pending, onBoard, refreshOverview]);
  const canApply = !!category && !onBoard && (!category.started || confirmed)
    && (pending || Number(target) !== (category.mat ?? 0));
  async function apply() {
    if (!canApply || !selection || busy) return;
    setBusy(true);
    setError("");
    const fromMat = pendingSource ?? category.mat;
    const toMat = Number(target) || null;
    try {
      const value = await assignHostCategory(selection.id, toMat, confirmed, fromMat, selection.undoRevision);
      rememberMove(value, selection.id, selection.label, fromMat, toMat);
      setPendingSource(null);
      setSelection(null);
    } catch (reason) {
      if (reason === "operator.assignment.stale") setConfirmed(false);
      showMoveError(reason, fromMat);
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
      showMoveError(reason, cat.mat);
    } finally {
      setBusy(false);
    }
  }

  function showMoveError(reason: unknown, fromMat: number | null) {
    const message = typeof reason === "string" ? reason : "operator.assignment.failed";
    if (message === "operator.assignment.waiting") setPendingSource(fromMat);
    if (message === "operator.assignment.stale" || message === "operator.assignment.missing") setPendingSource(null);
    setError(message.startsWith("operator.assignment.") || message.startsWith("secretary.errors.") ? t(message) : message);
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
        showMoveError(reason, lastMove.toMat);
      }
    } finally {
      setBusy(false);
    }
  }

  const menuCategory = overview?.divisions.find((row) => row.id === menu?.id);
  const localRow = menuCategory ? rows.find((row) => row.id === menuCategory.id) : undefined;
  const quickMoveActions = menu && menuCategory && overview && overview.mats.length <= 3
    ? overview.mats
      .filter((m) => m.mat !== menuCategory.mat)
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
    ...(menuCategory.boutFormat ? [{
      label: t("operator.assignment.format"),
      run: () => setFormatSelection({
        ...menuCategory,
        label: menu.label,
        started: menuCategory.started || !!localRow?.played || localRow?.state === "Finished" || localRow?.state === "Running",
        onBoard: menuCategory.onBoard || !!localRow?.onBoard,
      }),
    }] : []),
    ...quickMoveActions,
    {
      label: t(menuCategory.mat === null ? "operator.assignment.assign" : "operator.assignment.move"),
      run: () => openAssignment(menu.id, menu.label, menuCategory.mat),
    },
    ...(menuCategory.mat === null ? [] : [{
      label: t("operator.assignment.remove"),
      run: () => openAssignment(menu.id, menu.label, null),
    }]),
  ] : [];

  const undoBanner = lastMove ? (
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
      onManage={overview ? (entry, contextTarget) => {
        setMenu({ id: entry.id, label: entry.label, target: contextTarget });
        void refreshOverview().catch(() => {});
      } : undefined}
      onOpenMat={overview ? () => { void refreshOverview().catch(() => {}); } : undefined}
      onOverview={overview ? () => {
        const first = overview.divisions[0];
        openAssignment(first?.id ?? 0, first?.label ?? "", first?.mat ?? null);
      } : undefined} />
    {menu && menuCategory && <ContextActions target={menu.target} label={menu.label}
      actions={menuActions} onClose={() => setMenu(null)} />}
    {formatSelection && <HostCategoryFormat category={formatSelection}
      onClose={() => setFormatSelection(null)} onSaved={(value) => {
        acceptOverview(value);
        setFormatSelection(null);
      }} />}
    {selection && <Dialog title={t("operator.assignment.title")} onClose={() => { void closeAssignment(); }} actions={[
      { label: t("operator.assignment.cancel"), disabled: busy, onClick: () => { void closeAssignment(); } },
      { label: t("operator.assignment.apply"), disabled: busy || !canApply, onClick: () => { void apply(); } },
    ]}>
      <div className="op-assignment-content">
        {category && <div>
          <strong>{selection.label}</strong>
          <p>{category.mat === null ? t("operator.assignment.unassigned") : t("operator.assignment.matNumber", { mat: category.mat })}</p>
        </div>}
        {error && <p role="alert">{error}</p>}
        {onBoard && <p role="alert">{t("operator.assignment.onBoard")}</p>}
        {!overview && <p role="alert">{t("operator.assignment.hostOnly")}</p>}
        {category && <>
          <label>{t("operator.assignment.destination")}
            <select value={target} disabled={busy || pending} onChange={(event) => setTarget(event.target.value)}>
              <option value="0">{t("operator.assignment.unassigned")}</option>
              {overview?.mats.map((mat) => <option key={mat.mat} value={mat.mat}>
                {t("operator.assignment.matNumber", { mat: mat.mat })}
                {overview.mats.length > 3 && ` · ${t("operator.assignment.categories")} ${mat.categories} · ${t("operator.assignment.participants")} ${mat.participants}`}
              </option>)}
            </select>
          </label>
          {target === "0" && <p>{t("operator.assignment.zeroHint")}</p>}
          {category.started && <label>
            <input type="checkbox" checked={confirmed} disabled={busy} onChange={(event) => setConfirmed(event.target.checked)} />
            {t("operator.assignment.confirmStarted")}
          </label>}
        </>}
        <table>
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
        </table>
        {!!overview?.divisions.length && <details>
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
