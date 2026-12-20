import { useContext, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { BoardSide, Side, Votes } from "../lib/view";
import { FitText, WinnerDisplayContext, floorOf, motion, sidesInOrder, useChangeCount, type Perspective } from "./BoardParts";
import "./board.css";
import "./scoreBoards.css";

// Parts shared by the tul, traditional and leaders screens. Spectators see blue on the left and
// red on the right, the operator the other way round; the views keep red and blue as named
// fields.

/** Tenths as the judges give them: 100 reads 10.0. */
export function tenths(value: number | null): string {
  return value === null ? "" : (value / 10).toFixed(1);
}

/** A length in the design's pixels, scaled to the window. */
export function u(px: number): string {
  return `calc(${px} * var(--sb-u))`;
}

export function ScoreFrame({
  children,
  screen,
  perspective = "hall",
}: {
  children: ReactNode;
  screen: string;
  perspective?: Perspective;
}) {
  return (
    <div className={`sb-root${perspective === "operator" ? " board-compact" : ""}`} data-screen={screen}>
      <div className="sb-frame">{children}</div>
    </div>
  );
}

/** A side's name, and its club for the hall; the operator's small board leaves the club out. */
export function SideName({ side, perspective = "hall" }: { side: BoardSide; perspective?: Perspective }) {
  return (
    <div className="sb-person">
      <FitText className="sb-person-name" text={side.name} max={44} min={28} floor={floorOf(perspective)} />
      {perspective === "hall" && <FitText className="sb-person-club" text={side.club} max={32} min={28} />}
    </div>
  );
}

const MARKS = ["I", "II", "III", "IV", "V"];

/**
 * The five judges' rows in tenths and the total below, the sides as `perspective` sees them.
 * `centre` fills the middle of the totals row.
 */
export function JudgesTable({
  red,
  blue,
  winner,
  centre,
  votes,
  animations,
  perspective = "hall",
}: {
  red: BoardSide;
  blue: BoardSide;
  winner: Side | null;
  centre: ReactNode;
  votes?: Votes;
  animations: boolean;
  perspective?: Perspective;
}) {
  const { t } = useTranslation();
  const winnerDisplay = useContext(WinnerDisplayContext);
  const wins = useChangeCount(winner ?? "");
  const compact = perspective === "operator";
  const champion = winner === "Red" ? red : winner === "Blue" ? blue : null;
  const score =
    votes && winner
      ? winner === "Red"
        ? { winner: votes.red, loser: votes.blue }
        : { winner: votes.blue, loser: votes.red }
      : null;
  const column = (own: Side) => {
    const side: BoardSide = own === "Red" ? red : blue;
    const colour = own === "Red" ? "red" : "blue";
    return (
      <div
        className={`sb-column sb-${colour}`}
        data-side={colour}
        data-winner={winner === own ? "true" : undefined}
      >
        <div className="sb-cells">
          {side.cells.map((cell, i) => (
            <div key={i} className={`sb-cell${compact && cell === null ? " board-cell-empty" : ""}`} data-cell>
              {cell === null ? (compact ? "—" : "") : tenths(cell)}
            </div>
          ))}
        </div>
        <div className="sb-total-box">
          <div className="sb-total" data-total data-vote={votes ? colour : undefined}>
            {votes?.[colour] ?? tenths(side.total)}
          </div>
        </div>
      </div>
    );
  };
  const [left, right] = sidesInOrder(perspective);
  return (
    <div className="sb-table">
      {column(left)}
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
      {column(right)}
      {winner && champion && (
        <div
          className={`board-win board-${winner} ${motion("win", animations, wins)}`}
          data-testid="winner"
          data-side={winner}
        >
          <div className="board-win-text board-win-label">{t("board.won")}</div>
          <FitText
            className="board-win-text board-win-name"
            text={champion.name}
            max={104}
            min={48}
            floor={floorOf(perspective)}
          />
          {winnerDisplay?.showScore !== false && score && score.winner >= score.loser && (
            <div className="board-win-text board-win-score">
              {t("board.votes", { winner: score.winner, loser: score.loser })}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
