import { useEffect, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import type { BoardView, LeaderRow } from "../lib/view";
import { HeaderLine, textMeasure } from "./BoardParts";
import { fitLines, type Fit } from "./fitFont";
import { ScoreFrame, u } from "./ScoreParts";

export type LeadersView = Extract<BoardView, { screen: "leaders" }>;

/** Rows on one page: each stays readable at 20 to 30 metres. */
export const ROWS_PER_PAGE = 8;
/** How long a page stays before the next one. */
export const PAGE_MS = 8000;
// A row in design pixels: the frame's 1256 inside its padding, the row's own padding and the
// gaps, the fixed columns; the name column takes the rest. The grid is built from these, so
// the width the names are fitted to is the width they get.
const FRAME_PX = 1256;
const ROW_PADDING_PX = 24;
const GAP_PX = 12;
const RANK_PX = 120;
const STATE_PX = 220;
const STRIKES_PX = 170;
const TOTAL_PX = 160;
export const WHO_PX =
  FRAME_PX - 2 * ROW_PADDING_PX - 4 * GAP_PX - (RANK_PX + STATE_PX + STRIKES_PX + TOTAL_PX);

const columns: CSSProperties = {
  gridTemplateColumns: [RANK_PX, WHO_PX, STATE_PX, STRIKES_PX, TOTAL_PX].map(u).join(" "),
  columnGap: u(GAP_PX),
  padding: `0 ${u(ROW_PADDING_PX)}`,
};

const NAME_MAX_PX = 38;
const NAME_MIN_PX = 28;
const CLUB_PX = 28;
const CLUB_GAP_PX = 18;

export type Measure = (text: string, px: number) => number;

export interface WhoLayout {
  name: Fit;
  club: boolean;
}

/**
 * The name, fitted to its column: one line shrunk to 28 px, then two lines at 28 px, which
 * still fit the row. The club stays beside a one-line name only if both fit; the name is
 * never cut for it.
 */
export function layoutWho(name: string, club: string, bold: Measure, regular: Measure): WhoLayout {
  const fit = fitLines(name, WHO_PX, NAME_MAX_PX, NAME_MIN_PX, bold);
  const px = fit.lines === 2 ? NAME_MIN_PX : fit.px;
  const withClub = fit.lines === 1 && bold(name, px) + CLUB_GAP_PX + regular(club, CLUB_PX) <= WHO_PX;
  return { name: { px, lines: fit.lines }, club: withClub };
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
export function LeadersBoard({
  view,
  animations = true,
  perspective = "hall",
  measure,
}: {
  view: LeadersView;
  animations?: boolean;
  perspective?: "hall" | "operator";
  /** Text widths in design pixels at a size; the board's font on a canvas by default. */
  measure?: { bold: Measure; regular: Measure };
}) {
  const { t } = useTranslation();
  const [defaults] = useState(() => ({ bold: textMeasure(700), regular: textMeasure(500) }));
  const { bold, regular } = measure ?? defaults;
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
    <ScoreFrame screen="leaders" perspective={perspective}>
      {perspective === "hall" && <HeaderLine header={view.header} />}
      <div className="sb-leaders">
        <div className="sb-leaders-row sb-leaders-captions" style={columns}>
          <div>{t("board.leaders.place")}</div>
          <div>{t("board.leaders.entrant")}</div>
          <div />
          <div>{t("board.leaders.strikes")}</div>
          <div>{t("board.leaders.total")}</div>
        </div>
        <div key={page} className={`sb-leaders-page${animations ? " sb-page-fade" : ""}`} data-page={page}>
          {rows.map((row, i) => {
            const state = stateKey(row);
            const who = layoutWho(row.name, row.club, bold, regular);
            return (
              <div
                key={`${row.name}-${page * ROWS_PER_PAGE + i}`}
                className={`sb-leaders-row${state ? " sb-leaders-out" : ""}`}
                style={columns}
                data-row
              >
                <div className="sb-leaders-rank" data-field="rank">
                  {row.rank ?? ""}
                </div>
                <div className="sb-leaders-who">
                  <span
                    className={who.name.lines === 2 ? "sb-leaders-name-wrap" : undefined}
                    data-field="name"
                    style={{ fontSize: u(who.name.px) }}
                  >
                    {row.name}
                  </span>
                  {who.club && (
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
