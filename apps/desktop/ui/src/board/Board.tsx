import type { ComponentType } from "react";
import { useTranslation } from "react-i18next";
import { useBoardView } from "../lib/useView";
import type { BoardScreen, BoardView } from "../lib/view";
import SparringBoard from "./SparringBoard";
import TeamBoard from "./TeamBoard";
import WaitingBoard from "./WaitingBoard";
import "./board.css";

export interface ScreenProps<V extends BoardView = BoardView> {
  view: V;
  /** Off: no motion at all, for a weak laptop or by choice. */
  animations: boolean;
}

type Screens = {
  [S in BoardScreen]: ComponentType<ScreenProps<Extract<BoardView, { screen: S }>>> | null;
};

/** A screen for each kind of board; `null` is a black board until the screen is written. */
const SCREENS: Screens = {
  waiting: WaitingBoard,
  sparring: SparringBoard,
  teamSparring: TeamBoard,
  tul: null,
  traditional: null,
  leaders: null,
};

/** The hall's board for a view. */
export default function Board({ view, animations = true }: { view: BoardView; animations?: boolean }) {
  const Screen = SCREENS[view.screen] as ComponentType<ScreenProps> | null;
  if (!Screen) return <div className="board" data-screen={view.screen} />;
  return <Screen view={view} animations={animations} />;
}

/**
 * The board window: the mat's current view, kept up to date. `animations` is the setting the
 * shell reads; the board does not read settings itself.
 */
export function BoardWindow({ animations = true }: { animations?: boolean }) {
  const { t } = useTranslation();
  const { view, error } = useBoardView();
  return (
    <main data-route="board">
      {view ? (
        <Board view={view} animations={animations} />
      ) : (
        <div className="board board-no-view">{error ? t("board.noView") : ""}</div>
      )}
    </main>
  );
}
