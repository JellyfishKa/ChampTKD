import { useEffect, useState, type ComponentType } from "react";
import { useTranslation } from "react-i18next";
import type { WinnerDisplay } from "../api";
import EquipmentPicture from "../equipment/EquipmentPicture";
import { useBoardView } from "../lib/useView";
import type { BoardScreen, BoardView } from "../lib/view";
import { BoardTicker, WinnerDisplayContext, type Perspective, type UpcomingCategory } from "./BoardParts";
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
  upcoming?: UpcomingCategory | null;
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
  upcoming = null,
}: {
  view: BoardView;
  animations?: boolean;
  perspective?: Perspective;
  upcoming?: UpcomingCategory | null;
}) {
  const Screen = SCREENS[view.screen] as ComponentType<ScreenProps>;
  return <Screen view={view} animations={animations} perspective={perspective} upcoming={upcoming} />;
}

const UPCOMING_STORAGE_KEY = "champtkd.upcoming";

function readUpcoming(): UpcomingCategory | null {
  try {
    const raw = window.localStorage.getItem(UPCOMING_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<UpcomingCategory> | null;
    if (!parsed || typeof parsed.category !== "string" || typeof parsed.remaining !== "number") return null;
    return { category: parsed.category, remaining: parsed.remaining };
  } catch {
    return null;
  }
}

/**
 * The board window: the mat's current view, kept up to date. `animations` is the setting the
 * shell reads; the board does not read settings itself.
 */
export function BoardWindow({ animations = true, winnerDisplay }: { animations?: boolean; winnerDisplay?: WinnerDisplay }) {
  const { t } = useTranslation();
  const { view, error } = useBoardView();
  const [upcoming, setUpcoming] = useState<UpcomingCategory | null>(() => readUpcoming());
  const [bannerTick, setBannerTick] = useState(0);
  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (event.key === UPCOMING_STORAGE_KEY) setUpcoming(readUpcoming());
      if (event.key === "champtkd.tournamentBanner" || event.key === "champtkd.tournamentDate") {
        setBannerTick((n) => n + 1);
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);
  const activeCategory = view && "header" in view ? view.header.category : null;
  return (
    <main data-route="board" data-banner-tick={bannerTick}>
      {view?.screen === "equipment" ? (
        <EquipmentPicture {...view} />
      ) : view ? (
        <WinnerDisplayContext.Provider value={winnerDisplay}>
          <Board view={view} animations={animations} upcoming={upcoming} />
          {view.screen !== "waiting" && upcoming && (
            <div style={{ position: "fixed", left: "12px", right: "12px", bottom: "8px", zIndex: 10 }}>
              <BoardTicker category={activeCategory} upcoming={upcoming} animations={animations} />
            </div>
          )}
        </WinnerDisplayContext.Provider>
      ) : (
        <div className="board board-no-view">{error ? t("board.noView") : t("board.noView")}</div>
      )}
    </main>
  );
}
