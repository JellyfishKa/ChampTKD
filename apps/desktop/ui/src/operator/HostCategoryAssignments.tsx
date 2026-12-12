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

type Selection = { id: number; label: string; anchor: HTMLElement };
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
  const [pending, setPending] = useState(false);
  const [lastMove, setLastMove] = useState<{
    id: number;
    label: string;
    fromMat: number | null;
    toMat: number | null;
  } | null>(null);
  const overviewRequest = useRef(0);

  const refreshOverview = useCallback(async () => {
    const request = ++overviewRequest.current;
    const value = await getHostCategoryOverview();
    if (request === overviewRequest.current) setOverview(value ?? null);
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

  function openAssignment(id: number, label: string, anchor: HTMLElement, destination: number | null) {
    setSelection({ id, label, anchor });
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
      setPending(false);
      selection.anchor.focus({ preventScroll: true });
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
  const canApply = !!category && !onBoard && (!category.started || confirmed)
    && (pending || Number(target) !== (category.mat ?? 0));
  async function apply() {
    if (!canApply || !selection || busy) return;
    setBusy(true);
    setError("");
    setPending(true);
    const fromMat = category.mat;
    const toMat = Number(target) || null;
    try {
      acceptOverview(await assignHostCategory(selection.id, toMat, confirmed));
      setLastMove({ id: selection.id, label: selection.label, fromMat, toMat });
      setPending(false);
      setSelection(null);
    } catch (reason) {
      const message = typeof reason === "string" ? reason : "operator.assignment.failed";
      setError(message.startsWith("operator.assignment.") || message.startsWith("secretary.errors.") ? t(message) : message);
      void refreshOverview().catch(() => {});
    } finally {
      setBusy(false);
    }
  }

  async function quickMove(cat: HostCategory, destinationMat: number, anchor: HTMLElement) {
    if (busy) return;
    const catOnBoard = cat.onBoard || rows.some((row) => row.id === cat.id && row.onBoard);
    if (catOnBoard || cat.started) {
      openAssignment(cat.id, cat.label, anchor, destinationMat);
      return;
    }
    setBusy(true);
    setError("");
    try {
      acceptOverview(await assignHostCategory(cat.id, destinationMat, false));
      setLastMove({ id: cat.id, label: cat.label, fromMat: cat.mat, toMat: destinationMat });
    } catch {
      openAssignment(cat.id, cat.label, anchor, destinationMat);
    } finally {
      setBusy(false);
    }
  }

  async function undoLastMove() {
    if (!lastMove || busy) return;
    setBusy(true);
    setError("");
    try {
      acceptOverview(await assignHostCategory(lastMove.id, lastMove.fromMat, true));
      setLastMove(null);
    } catch (reason) {
      const message = typeof reason === "string" ? reason : "operator.assignment.cancelFailed";
      setError(message.startsWith("operator.assignment.") || message.startsWith("secretary.errors.") ? t(message) : message);
      void refreshOverview().catch(() => {});
    } finally {
      setBusy(false);
    }
  }

  const menuCategory = overview?.divisions.find((row) => row.id === menu?.id);
  const localRow = menuCategory ? rows.find((row) => row.id === menuCategory.id) : undefined;
  const quickMoveActions = menu && menuCategory
    ? (overview?.mats ?? [])
      .filter((m) => m.mat !== menuCategory.mat)
      .map((m) => ({
        label: t("operator.assignment.quickMove", { mat: m.mat }),
        run: () => { void quickMove(menuCategory, m.mat, menu.target.anchor); },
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
      run: () => openAssignment(menu.id, menu.label, menu.target.anchor, menuCategory.mat),
    },
    ...(menuCategory.mat === null ? [] : [{
      label: t("operator.assignment.remove"),
      run: () => openAssignment(menu.id, menu.label, menu.target.anchor, null),
    }]),
  ] : [];

  const undoBanner = lastMove ? (
    <div className="op-undo-move" role="status">
      <span>
        {t("operator.assignment.movedNotice", {
          category: lastMove.label,
          mat: lastMove.toMat ?? t("operator.assignment.unassigned"),
        })}
      </span>
      <div className="op-undo-move-actions">
        <button type="button" className="op-button" disabled={busy} onClick={() => { void undoLastMove(); }}>
          {t("operator.assignment.undoMoveBtn")}
        </button>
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
      onOverview={overview ? (anchor) => {
        const first = overview.divisions[0];
        openAssignment(first?.id ?? 0, first?.label ?? "", anchor, first?.mat ?? null);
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
        {category && <>
          <label>{t("operator.assignment.destination")}
            <select value={target} disabled={busy || pending} onChange={(event) => setTarget(event.target.value)}>
              <option value="0">{t("operator.assignment.unassigned")}</option>
              {overview?.mats.map((mat) => <option key={mat.mat} value={mat.mat}>{t("operator.assignment.matNumber", { mat: mat.mat })}</option>)}
            </select>
          </label>
          {target === "0" && <p>{t("operator.assignment.zeroHint")}</p>}
          {category.started && <label>
            <input type="checkbox" checked={confirmed} disabled={busy} onChange={(event) => setConfirmed(event.target.checked)} />
            {t("operator.assignment.confirmStarted")}
          </label>}
        </>}
        {!!overview?.divisions.length && <details>
          <summary>{t("operator.assignment.allCategories")}</summary>
          <ul>{overview.divisions.map((row) => <li key={row.id}>
            <button type="button" disabled={busy || pending} aria-pressed={row.id === selection.id}
              onClick={() => {
                setSelection({ ...selection, id: row.id, label: row.label });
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
