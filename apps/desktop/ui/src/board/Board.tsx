import type { ComponentType } from "react";
import { useTranslation } from "react-i18next";
import type { WinnerDisplay } from "../api";
import EquipmentPicture from "../equipment/EquipmentPicture";
import { useBoardView } from "../lib/useView";
import type { BoardScreen, BoardView } from "../lib/view";
import { WinnerDisplayContext, type Perspective } from "./BoardParts";
import { LeadersBoard } from "./LeadersBoard";
import SparringBoard from "./SparringBoard";
import TeamBoard from "./TeamBoard";
import { TraditionalBoard } from "./TraditionalBoard";
import { TulBoard } from "./TulBoard";
import WaitingBoard from "./WaitingBoard";
import "./board.css";

export interface ScreenProps<V extends BoardView = BoardView> {
  view: V;
  /** Off: no motion at all, for a weak laptop or by choice. */
  animations: boolean;
  perspective: Perspective;
}

type Screens = {
  [S in BoardScreen]: ComponentType<ScreenProps<Extract<BoardView, { screen: S }>>>;
};

/** A screen for each kind of board; each gets the animations setting. */
const SCREENS: Screens = {
  waiting: WaitingBoard,
  sparring: SparringBoard,
  teamSparring: TeamBoard,
  tul: TulBoard,
  traditional: TraditionalBoard,
  leaders: LeadersBoard,
};

/**
 * The board for a view: the hall's by default; the operator's small copy of it has red on the
 * left, as the operator sits.
 */
export default function Board({
  view,
  animations = true,
  perspective = "hall",
}: {
  view: BoardView;
  animations?: boolean;
  perspective?: Perspective;
}) {
  const Screen = SCREENS[view.screen] as ComponentType<ScreenProps>;
  return <Screen view={view} animations={animations} perspective={perspective} />;
}

/**
 * The board window: the mat's current view, kept up to date. `animations` is the setting the
 * shell reads; the board does not read settings itself.
 */
export function BoardWindow({ animations = true, winnerDisplay }: { animations?: boolean; winnerDisplay?: WinnerDisplay }) {
  const { t } = useTranslation();
  const { view, error } = useBoardView();
  return (
    <main data-route="board">
      {view?.screen === "equipment" ? (
        <EquipmentPicture {...view} />
      ) : view ? (
        <WinnerDisplayContext.Provider value={winnerDisplay}>
          <Board view={view} animations={animations} />
        </WinnerDisplayContext.Provider>
      ) : (
        <div className="board board-no-view">{error ? t("board.noView") : t("board.noView")}</div>
      )}
    </main>
  );
}
