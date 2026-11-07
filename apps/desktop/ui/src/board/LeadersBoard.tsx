import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { BoardView, LeaderRow } from "../lib/view";
import { HeaderLine } from "./BoardParts";
import { fitFont } from "./fitFont";
import { ScoreFrame, u } from "./ScoreParts";

export type LeadersView = Extract<BoardView, { screen: "leaders" }>;

/** Rows on one page: each stays readable at 20 to 30 metres. */
export const ROWS_PER_PAGE = 8;
/** How long a page stays before the next one. */
export const PAGE_MS = 8000;
/** The name column's width and the club's size in design pixels. */
const WHO_PX = 500;
const CLUB_PX = 28;

/**
 * A name's width estimated from its length: the rows are laid out at once, without a layout
 * pass, and the estimate decides whether the club still fits beside the name.
 */
const byLength = (text: string, px: number) => text.length * 0.61 * px;

/** The name is never cut for the club: a club that would not fit beside it is dropped. */
function clubFits(row: LeaderRow, namePx: number): boolean {
  return byLength(row.name, namePx) + 18 + row.club.length * 0.52 * CLUB_PX <= WHO_PX;
}

function stateKey(row: LeaderRow): string | null {
  if (row.withdrawn) return "board.leaders.withdrawn";
  if (row.inReround) return "board.leaders.reround";
  if (row.eliminated) return "board.leaders.eliminated";
  return null;
}

/**
 * Power and special technique: the rows come best first from the view and are shown in that
 * order, updated as each strike is entered. More than a page of rows cycles slowly through
 * pages; the page change fades only when `animations` is on.
 */
export function LeadersBoard({ view, animations = true }: { view: LeadersView; animations?: boolean }) {
  const { t } = useTranslation();
  const pages = Math.max(1, Math.ceil(view.rows.length / ROWS_PER_PAGE));
  const [tick, setTick] = useState(0);

  useEffect(() => {
    if (pages <= 1) return;
    const id = setInterval(() => setTick((n) => n + 1), PAGE_MS);
    return () => clearInterval(id);
  }, [pages]);

  // Fewer rows after an update never leaves an empty page.
  const page = tick % pages;
  const rows = view.rows.slice(page * ROWS_PER_PAGE, (page + 1) * ROWS_PER_PAGE);
  return (
    <ScoreFrame screen="leaders">
      <HeaderLine header={view.header} />
      <div className="sb-leaders">
        <div className="sb-leaders-row sb-leaders-captions">
          <div>{t("board.leaders.place")}</div>
          <div>{t("board.leaders.entrant")}</div>
          <div />
          <div>{t("board.leaders.strikes")}</div>
          <div>{t("board.leaders.total")}</div>
        </div>
        <div key={page} className={`sb-leaders-page${animations ? " sb-page-fade" : ""}`} data-page={page}>
          {rows.map((row, i) => {
            const state = stateKey(row);
            const namePx = fitFont(row.name, WHO_PX, 38, 28, byLength);
            const club = clubFits(row, namePx);
            return (
              <div
                key={`${row.name}-${page * ROWS_PER_PAGE + i}`}
                className={`sb-leaders-row${state ? " sb-leaders-out" : ""}`}
                data-row
              >
                <div className="sb-leaders-rank" data-field="rank">
                  {row.rank ?? ""}
                </div>
                <div className="sb-leaders-who">
                  <span data-field="name" style={{ fontSize: u(namePx) }}>
                    {row.name}
                  </span>
                  {club && (
                    <span className="sb-leaders-club" data-field="club">
                      {row.club}
                    </span>
                  )}
                </div>
                <div className="sb-leaders-state" data-field="state">
                  {state && t(state)}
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
        {pages > 1 && (
          <div className="sb-leaders-pages" data-pages>
            {page + 1}/{pages}
          </div>
        )}
      </div>
    </ScoreFrame>
  );
}
