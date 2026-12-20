import { useTranslation } from "react-i18next";
import Board from "../board/Board";
import { BoardTicker, type UpcomingCategory } from "../board/BoardParts";
import type { BoardView } from "../lib/view";

export interface BoardHealth {
  tone: "ok" | "warn" | "alert";
  text: string;
}

/**
 * The hall's board in small, as the operator sees the mat: red on the left. The same screens as
 * the hall's, scaled to this box.
 */
export function MiniBoard({
  board,
  health = null,
  upcoming = null,
}: {
  board: BoardView | null;
  health?: BoardHealth | null;
  upcoming?: UpcomingCategory | null;
}) {
  const { t } = useTranslation();
  const category = board && "header" in board ? board.header.category : null;
  return (
    <div className="op-mini-board" data-testid="mini-board">
      <div className="op-mini-board-caption" title={t("operator.board.previewHint")}>
        <span>{t("operator.board.preview")}</span>
        {health && (
          <span className={`op-mini-board-health-${health.tone}`} role={health.tone === "alert" ? "alert" : "status"}>
            {health.text}
          </span>
        )}
      </div>
      <div className="op-mini-board-stage">
        {board ? (
          <Board view={board} perspective="operator" upcoming={upcoming} />
        ) : (
          <div className="op-mini-board-empty">{t("operator.board.none")}</div>
        )}
      </div>
      {board && board.screen !== "waiting" && (upcoming || category) && (
        <BoardTicker category={category} upcoming={upcoming} animations={Boolean(upcoming)} />
      )}
    </div>
  );
}
