import { useTranslation } from "react-i18next";
import type { BoardView, LeaderRow } from "../lib/view";
import { fitByLength, HeaderBar, ScoreFrame, u } from "./ScoreParts";

export type LeadersView = Extract<BoardView, { screen: "leaders" }>;

/** The table's height in design pixels under the header and the column captions. */
const TABLE_PX = 560;
const MAX_ROW_PX = 72;

function stateKey(row: LeaderRow): string | null {
  if (row.withdrawn) return "board.leaders.withdrawn";
  if (row.inReround) return "board.leaders.reround";
  if (row.eliminated) return "board.leaders.eliminated";
  return null;
}

/**
 * Power and special technique: the rows come best first from the view and are shown in that
 * order, updated as each strike is entered.
 */
export function LeadersBoard({ view }: { view: LeadersView }) {
  const { t } = useTranslation();
  const rowPx = Math.min(MAX_ROW_PX, Math.floor(TABLE_PX / Math.max(view.rows.length, 1)));
  const fontPx = Math.round(rowPx * 0.55);
  return (
    <ScoreFrame screen="leaders">
      <HeaderBar header={view.header} />
      <div className="sb-leaders">
        <div className="sb-leaders-row sb-leaders-captions">
          <div>{t("board.leaders.place")}</div>
          <div>{t("board.leaders.entrant")}</div>
          <div>{t("board.leaders.strikes")}</div>
          <div>{t("board.leaders.total")}</div>
        </div>
        {view.rows.map((row, i) => {
          const state = stateKey(row);
          return (
            <div
              key={`${row.name}-${i}`}
              className={`sb-leaders-row${state ? " sb-leaders-out" : ""}`}
              data-row
              style={{ height: u(rowPx), fontSize: u(fontPx) }}
            >
              <div className="sb-leaders-rank" data-field="rank">
                {row.rank ?? ""}
              </div>
              <div className="sb-leaders-who">
                <span data-field="name" style={{ fontSize: u(fitByLength(row.name, 420, fontPx, 16)) }}>
                  {row.name}
                </span>
                <span className="sb-leaders-club">{row.club}</span>
                {state && <span className="sb-leaders-state">{t(state)}</span>}
              </div>
              <div className="sb-leaders-strikes" data-field="strikes">
                {t("board.leaders.strikesOf", { done: row.strikesDone, total: row.strikesTotal })}
              </div>
              <div className="sb-leaders-total" data-field="total">
                {row.total}
              </div>
            </div>
          );
        })}
      </div>
    </ScoreFrame>
  );
}
