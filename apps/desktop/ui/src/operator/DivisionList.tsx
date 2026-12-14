import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { HostCategory, HostCategoryOverview } from "../api";
import type { DivisionRow } from "../lib/view";
import type { ContextTarget } from "./ContextActions";

/** The locale key of a division's state line, and its tone. */
function stateOf(row: DivisionRow): { key: string; tone: "live" | "done" | "plain" } {
  if (row.onBoard) return { key: "onBoard", tone: "live" };
  if (row.state === "Finished") return { key: "finished", tone: "done" };
  if (row.state === "Draft") return { key: "draft", tone: "plain" };
  if (row.scored) return { key: row.state === "Running" ? "scoredRunning" : "scoredWaiting", tone: "plain" };
  return { key: row.played > 0 ? "played" : "waiting", tone: "plain" };
}

/** The mat's categories in their order, each with how far it has gone. */
export function DivisionList({
  rows,
  onPick,
  overview,
  menuId,
  onManage,
  onPreview,
  onOverview,
  onOpenMat,
  undoBanner,
}: {
  rows: DivisionRow[];
  onPick: (row: DivisionRow) => void;
  overview?: HostCategoryOverview;
  menuId?: number;
  onManage?: (category: HostCategory, target: ContextTarget) => void;
  onPreview?: (category: HostCategory) => void;
  onOverview?: (anchor: HTMLElement) => void;
  onOpenMat?: () => void;
  undoBanner?: ReactNode;
}) {
  const { t } = useTranslation();
  const [matFilter, setMatFilter] = useState<number | "all">("all");
  const rowsById = new Map(rows.map((row) => [row.id, row]));
  const categoryById = new Map((overview?.divisions ?? []).map((category) => [category.id, category]));
  const categoriesByMat = new Map<number | null, HostCategory[]>();
  for (const category of overview?.divisions ?? []) {
    const list = categoriesByMat.get(category.mat) ?? [];
    list.push(category);
    categoriesByMat.set(category.mat, list);
  }
  const activeFilter = matFilter !== "all" && overview?.mats.some((m) => m.mat === matFilter) ? matFilter : "all";

  function renderCategory(row: DivisionRow | undefined, category?: HostCategory) {
    const entry = row ?? category;
    if (!entry) return null;
    const { id, label } = entry;
    const state = row ? stateOf(row) : category?.onBoard
      ? { key: "boardElsewhere", tone: "live" }
      : category?.state === "Finished" ? { key: "finished", tone: "done" }
        : { key: category?.started ? "started" : category?.state === "Draft" ? "draft" : "planned", tone: "plain" };
    const finished = state.tone === "done";
    const preview = !row && category?.mat && onPreview ? () => onPreview(category) : undefined;
    const manage = category && onManage
      ? (anchor: HTMLElement, x = 0, y = 0) => onManage(category, { anchor, x, y })
      : undefined;
    const button = (
      <button
        type="button"
        className={`op-division${row?.selected ? " op-division-selected" : ""}${finished ? " op-division-finished" : ""}`}
        aria-current={row?.selected ? "true" : undefined}
        data-testid="division"
        onClick={(event) => row ? onPick(row) : preview ? preview() : manage?.(event.currentTarget)}
        aria-haspopup={preview ? "dialog" : !row && manage ? "menu" : undefined}
        aria-expanded={!row && !preview && manage ? menuId === id : undefined}
        onContextMenu={manage && ((event) => {
          event.preventDefault();
          manage(event.currentTarget, event.clientX, event.clientY);
        })}
        onKeyDown={manage && ((event) => {
          if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
            event.preventDefault();
            manage(event.currentTarget);
          }
        })}
      >
        <span className="op-division-label">{label}</span>
        <span className={`op-division-state op-tone-${state.tone}`} data-testid="division-state">
          {t(`operator.divisions.${state.key}`, { played: row?.played, bouts: row?.bouts })}
        </span>
      </button>
    );
    if (!overview) return <div className="op-division-entry" key={id}>{button}</div>;
    return (
      <div className="op-division-entry" key={id}>
        {button}
        {(row || preview) && manage && <button
          className="op-division-actions"
          type="button"
          aria-label={t("operator.assignment.actionsFor", { category: label })}
          aria-haspopup="menu"
          aria-expanded={menuId === id}
          onClick={(event) => manage(event.currentTarget)}
          onContextMenu={(event) => {
            event.preventDefault();
            manage(event.currentTarget, event.clientX, event.clientY);
          }}
        >⋯</button>}
      </div>
    );
  }

  function grouped(entries: { row?: DivisionRow; category?: HostCategory }[]) {
    const active: ReactNode[] = [];
    const completed: ReactNode[] = [];
    for (const { row, category } of entries) {
      const current = row ?? category;
      const list = current?.state === "Finished" && !current.onBoard ? completed : active;
      list.push(renderCategory(row, category));
    }
    return <>
      {active}
      {completed.length > 0 && <details className="op-division-folder op-division-completed">
        <summary>
          <span>{t("operator.assignment.completed")}</span>
          <span className="op-division-count">{completed.length}</span>
        </summary>
        <div className="op-division-folder-rows">{completed}</div>
      </details>}
    </>;
  }

  // Local rows carry live state and are already in the running order of the mat.
  const renderFolder = (mat: number | null, forceOpen = false) => {
    const categories = categoriesByMat.get(mat) ?? [];
    const local = mat !== null && mat === overview?.currentMat;
    const byId = new Map(categories.map((category) => [category.id, category]));
    const localRows = local
      ? rows.filter((row) => {
        const cat = categoryById.get(row.id);
        return !cat || cat.mat === mat;
      })
      : [];
    const entries = local
      ? [...localRows.map((row) => {
          const category = byId.get(row.id);
          return { row: !overview?.client && category?.formatLocked ? undefined : row, category };
        }),
        ...categories.filter((category) => !rowsById.has(category.id)).map((category) => ({ category }))]
      : categories.map((category) => ({
          row: !overview?.client && !category.formatLocked ? rowsById.get(category.id) : undefined,
          category,
        }));
    const label = mat === null ? t("operator.assignment.unassigned") : t("operator.assignment.matNumber", { mat });
    return (
      <details className="op-division-folder" key={mat ?? "unassigned"} open={local || forceOpen}
        onToggle={local ? undefined : (event) => { if (event.currentTarget.open) onOpenMat?.(); }}>
        <summary>
          <span>{label}{local && <small>{t("operator.assignment.thisMat")}</small>}</span>
          <span className="op-division-count" aria-label={t("operator.assignment.categoryCount", { count: entries.length })}>{entries.length}</span>
        </summary>
        <div className="op-division-folder-rows">
          {entries.length ? grouped(entries) : <div className="op-empty">{t("operator.divisions.none")}</div>}
        </div>
      </details>
    );
  };

  return (
    <nav className={`op-panel op-divisions${overview ? " op-divisions-host" : ""}`}
      aria-label={t(overview ? "operator.assignment.sidebar" : "operator.divisions.title")}>
      <div className="op-panel-title">{t(overview ? "operator.assignment.sidebar" : "operator.divisions.title")}</div>
      {undoBanner}
      {onOverview && <button type="button" className="op-button op-overview-button" onClick={(event) => onOverview(event.currentTarget)}>{t("operator.assignment.overview")}</button>}
      {overview && overview.mats.length > 1 && (
        <div className="op-mat-switcher" role="group" aria-label={t("operator.divisions.switchMat")}>
          <button
            type="button"
            className={`op-mat-chip${activeFilter === "all" ? " op-mat-chip-active" : ""}`}
            aria-pressed={activeFilter === "all"}
            onClick={() => setMatFilter("all")}
          >
            {t("operator.divisions.allMats")}
          </button>
          {overview.mats.map(({ mat }) => (
            <button
              key={mat}
              type="button"
              className={`op-mat-chip${activeFilter === mat ? " op-mat-chip-active" : ""}`}
              aria-pressed={activeFilter === mat}
              aria-label={t("operator.assignment.matNumber", { mat })}
              onClick={() => {
                setMatFilter(mat);
                if (mat !== overview.currentMat) onOpenMat?.();
              }}
            >
              #{mat}
            </button>
          ))}
        </div>
      )}
      <div className={`op-division-list${overview ? " op-division-list-grouped" : ""}`}>
        {overview ? (
          activeFilter === "all" ? <>
            {overview.mats.map(({ mat }) => renderFolder(mat))}
            {!overview.client && renderFolder(null)}
          </> : renderFolder(activeFilter, true)
        ) : rows.length
          ? grouped(rows.map((row) => ({ row })))
          : <div className="op-empty">{t("operator.divisions.none")}</div>}
      </div>
    </nav>
  );
}
