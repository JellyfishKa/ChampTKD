import type { TFunction } from "i18next";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { BoardHeader, BoardSide, BoutPositionView, Side } from "../lib/view";
import "./scoreBoards.css";

// Parts shared by the tul, traditional and leaders screens. Spectators see blue on the left and
// red on the right; the views keep red and blue as named fields.

/** Tenths as the judges give them: 100 reads 10.0. */
export function tenths(value: number | null): string {
  return value === null ? "" : (value / 10).toFixed(1);
}

/**
 * A font size in design pixels (the 1280 by 720 frame) that keeps `text` on one line in a box
 * `boxPx` wide: a long name shrinks, never below `minPx` (then a name may take a second line).
 * A character is taken as 0.65 of the size. Local stand-in for Task 23's `fitFont`.
 */
export function fitByLength(text: string, boxPx: number, maxPx: number, minPx: number): number {
  const fits = boxPx / (Math.max(text.length, 1) * 0.65);
  return Math.max(minPx, Math.min(maxPx, Math.floor(fits)));
}

/** A length in the design's pixels, scaled to the window. */
export function u(px: number): string {
  return `calc(${px} * var(--sb-u))`;
}

export function ScoreFrame({ children, screen }: { children: ReactNode; screen: string }) {
  return (
    <div className="sb-root" data-screen={screen}>
      <div className="sb-frame">{children}</div>
    </div>
  );
}

function positionWords(t: TFunction, p: BoutPositionView): string {
  return p.stage.kind === "fraction"
    ? t("board.stage.fraction", { denominator: p.stage.denominator })
    : t(`board.stage.${p.stage.kind}`);
}

/** Mat, category and the position in the bracket; no discipline word and no bout number. */
export function HeaderBar({ header }: { header: BoardHeader }) {
  const { t } = useTranslation();
  const p = header.position;
  return (
    <div className="sb-header">
      <div className="sb-header-mat">{header.mat !== null && t("board.mat", { mat: header.mat })}</div>
      <div className="sb-header-category" style={{ fontSize: u(fitByLength(header.category, 400, 30, 18)) }}>
        {header.category}
      </div>
      <div className="sb-header-position">
        {p && <div>{positionWords(t, p)}</div>}
        {p && p.count > 1 && (
          <div className="sb-header-sub">{t("board.boutOf", { index: p.index, count: p.count })}</div>
        )}
      </div>
    </div>
  );
}

export function SideName({ side }: { side: BoardSide }) {
  return (
    <div className="sb-person">
      <div className="sb-person-name" style={{ fontSize: u(fitByLength(side.name, 400, 44, 22)) }}>
        {side.name}
      </div>
      <div className="sb-person-club" style={{ fontSize: u(fitByLength(side.club, 400, 30, 18)) }}>
        {side.club}
      </div>
    </div>
  );
}

const MARKS = ["I", "II", "III", "IV", "V"];

/**
 * The five judges' rows in tenths and the total below, blue left and red right. `centre` fills
 * the middle of the totals row.
 */
export function JudgesTable({
  red,
  blue,
  winner,
  centre,
}: {
  red: BoardSide;
  blue: BoardSide;
  winner: Side | null;
  centre: ReactNode;
}) {
  const { t } = useTranslation();
  const column = (side: BoardSide, colour: "blue" | "red", own: Side) => (
    <div
      className={`sb-column sb-${colour}`}
      data-side={colour}
      data-winner={winner === own ? "true" : undefined}
    >
      <div className="sb-cells">
        {side.cells.map((cell, i) => (
          <div key={i} className="sb-cell" data-cell>
            {tenths(cell)}
          </div>
        ))}
      </div>
      <div className="sb-total-box">
        {winner === own && <div className="sb-win">{t("board.win")}</div>}
        <div className="sb-total" data-total>
          {tenths(side.total)}
        </div>
      </div>
    </div>
  );
  return (
    <div className="sb-table">
      {column(blue, "blue", "Blue")}
      <div className="sb-column sb-centre">
        <div className="sb-cells">
          {MARKS.map((m) => (
            <div key={m} className="sb-cell sb-mark">
              {m}
            </div>
          ))}
        </div>
        <div className="sb-centre-total">{centre}</div>
      </div>
      {column(red, "red", "Red")}
    </div>
  );
}
