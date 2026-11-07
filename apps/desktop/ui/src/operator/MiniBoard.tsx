import { useTranslation } from "react-i18next";
import Board from "../board/Board";
import type { BoardView } from "../lib/view";

/**
 * The hall's board in small, as the operator sees the mat: red on the left. The same screens as
 * the hall's, scaled to this box.
 */
export function MiniBoard({ board }: { board: BoardView | null }) {
  const { t } = useTranslation();
  return (
    <div className="op-mini-board" data-testid="mini-board">
      {board ? (
        <Board view={board} perspective="operator" />
      ) : (
        <div className="op-mini-board-empty">{t("operator.board.none")}</div>
      )}
    </div>
  );
}
