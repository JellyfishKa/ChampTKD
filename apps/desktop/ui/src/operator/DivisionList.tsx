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
  onOverview,
  onOpenMat,
}: {
  rows: DivisionRow[];
  onPick: (row: DivisionRow) => void;
  overview?: HostCategoryOverview;
  menuId?: number;
  onManage?: (category: HostCategory, target: ContextTarget) => void;
  onOverview?: (anchor: HTMLElement) => void;
  onOpenMat?: () => void;
}) {
  const { t } = useTranslation();
  const rowsById = new Map(rows.map((row) => [row.id, row]));
  const categoriesByMat = new Map<number | null, HostCategory[]>();
  for (const category of overview?.divisions ?? []) {
    const list = categoriesByMat.get(category.mat) ?? [];
    list.push(category);
    categoriesByMat.set(category.mat, list);
  }

  function renderCategory(row: DivisionRow | undefined, category?: HostCategory) {
    const entry = row ?? category;
    if (!entry) return null;
    const { id, label } = entry;
    const state = row ? stateOf(row) : category?.onBoard
      ? { key: "boardElsewhere", tone: "live" }
      : category?.state === "Finished" ? { key: "finished", tone: "done" }
        : { key: category?.started ? "started" : category?.state === "Draft" ? "draft" : "planned", tone: "plain" };
    const manage = category && onManage
      ? (anchor: HTMLElement, x = 0, y = 0) => onManage(category, { anchor, x, y })
      : undefined;
    const button = (
      <button
        type="button"
        className={`op-division${row?.selected ? " op-division-selected" : ""}`}
        aria-current={row?.selected ? "true" : undefined}
        data-testid="division"
        onClick={(event) => row ? onPick(row) : manage?.(event.currentTarget)}
        aria-haspopup={!row && manage ? "menu" : undefined}
        aria-expanded={!row && manage ? menuId === id : undefined}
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
        {row && manage && <button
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

  // Local rows carry live state and are already in the running order of the mat.
  const renderFolder = (mat: number | null) => {
    const categories = categoriesByMat.get(mat) ?? [];
    const local = mat !== null && mat === overview?.currentMat;
    const byId = new Map(categories.map((category) => [category.id, category]));
    const entries = local
      ? [...rows.map((row) => renderCategory(row, byId.get(row.id))),
        ...categories.filter((category) => !rowsById.has(category.id)).map((category) => renderCategory(undefined, category))]
      : overview?.currentMat === null
        ? categories.map((category) => renderCategory(rowsById.get(category.id), category))
        : categories.filter((category) => !rowsById.has(category.id)).map((category) => renderCategory(undefined, category));
    const label = mat === null ? t("operator.assignment.unassigned") : t("operator.assignment.matNumber", { mat });
    return (
      <details className="op-division-folder" key={mat ?? "unassigned"} open={local}
        onToggle={local ? undefined : (event) => { if (event.currentTarget.open) onOpenMat?.(); }}>
        <summary>
          <span>{label}{local && <small>{t("operator.assignment.thisMat")}</small>}</span>
          <span className="op-division-count" aria-label={t("operator.assignment.categoryCount", { count: entries.length })}>{entries.length}</span>
        </summary>
        <div className="op-division-folder-rows">
          {entries.length ? entries : <div className="op-empty">{t("operator.divisions.none")}</div>}
        </div>
      </details>
    );
  };

  return (
    <nav className={`op-panel op-divisions${overview ? " op-divisions-host" : ""}`}
      aria-label={t(overview ? "operator.assignment.sidebar" : "operator.divisions.title")}>
      <div className="op-panel-title">{t(overview ? "operator.assignment.sidebar" : "operator.divisions.title")}</div>
      {onOverview && <button type="button" className="op-button op-overview-button" onClick={(event) => onOverview(event.currentTarget)}>{t("operator.assignment.overview")}</button>}
      <div className={`op-division-list${overview ? " op-division-list-grouped" : ""}`}>
        {overview ? <>
          {overview.mats.map(({ mat }) => renderFolder(mat))}
          {renderFolder(null)}
        </> : rows.length
          ? rows.map((row) => renderCategory(row))
          : <div className="op-empty">{t("operator.divisions.none")}</div>}
      </div>
    </nav>
  );
}
