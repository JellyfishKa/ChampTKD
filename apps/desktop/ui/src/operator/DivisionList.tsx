import { useTranslation } from "react-i18next";
import type { DivisionRow } from "../lib/view";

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
  onManage,
  onOverview,
}: {
  rows: DivisionRow[];
  onPick: (row: DivisionRow) => void;
  onManage?: (row: DivisionRow, anchor: HTMLElement) => void;
  onOverview?: (anchor: HTMLElement) => void;
}) {
  const { t } = useTranslation();
  return (
    <nav className="op-panel op-divisions" aria-label={t("operator.divisions.title")}>
      <div className="op-panel-title">{t("operator.divisions.title")}</div>
      {onOverview && <button type="button" className="op-button" onClick={(event) => onOverview(event.currentTarget)}>{t("operator.assignment.overview")}</button>}
      <div className="op-division-list">
        {rows.length === 0 && <div className="op-empty">{t("operator.divisions.none")}</div>}
        {rows.map((row) => {
          const state = stateOf(row);
          return (
            <button
              key={row.id}
              type="button"
              className={`op-division${row.selected ? " op-division-selected" : ""}`}
              aria-current={row.selected ? "true" : undefined}
              data-testid="division"
              onClick={() => onPick(row)}
              aria-haspopup={onManage ? "menu" : undefined}
              onContextMenu={onManage ? (event) => { event.preventDefault(); onManage(row, event.currentTarget); } : undefined}
              onKeyDown={onManage ? (event) => { if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) { event.preventDefault(); onManage(row, event.currentTarget); } } : undefined}
            >
              <span className="op-division-label">{row.label}</span>
              <span className={`op-division-state op-tone-${state.tone}`} data-testid="division-state">
                {t(`operator.divisions.${state.key}`, { played: row.played, bouts: row.bouts })}
              </span>
            </button>
          );
        })}
      </div>
    </nav>
  );
}
