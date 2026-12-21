import { Fragment } from "react";
import { useTranslation } from "react-i18next";
import type { BoardView, PersonLine, Side } from "../lib/view";
import {
  BoardTicker,
  FitText,
  HeaderLine,
  boutKey,
  floorOf,
  motion,
  sidesInOrder,
  useChangeCount,
  type Perspective,
  type UpcomingCategory,
} from "./BoardParts";

type Waiting = Extract<BoardView, { screen: "waiting" }>;

function safeBannerUrl(): string | null {
  try {
    const raw = window.localStorage.getItem("champtkd.tournamentBanner")?.trim();
    if (!raw) return null;
    if (raw.startsWith("data:image/") || (raw.startsWith("/") && !raw.startsWith("//"))) return raw;
    return null;
  } catch {
    return null;
  }
}

function storedTournamentDate(): string | null {
  try {
    const raw = window.localStorage.getItem("champtkd.tournamentDate")?.trim();
    return raw || null;
  } catch {
    return null;
  }
}

/** Between bouts: the tournament (or banner + date), the next pair when chosen, and upcoming category. */
export default function WaitingBoard({
  view,
  animations,
  perspective = "hall",
  upcoming = null,
}: {
  view: Waiting;
  animations: boolean;
  perspective?: Perspective;
  upcoming?: UpcomingCategory | null;
}) {
  const { t } = useTranslation();
  const { next } = view;
  const changes = useChangeCount(next ? boutKey(next.header, next.red, next.blue) : "");
  const bannerUrl = perspective === "hall" && !next ? safeBannerUrl() : null;
  const tournamentDate = !next ? storedTournamentDate() : null;

  const person = (side: Side, p: PersonLine) => (
    <div className={`board-waiting-side board-${side}`}>
      <FitText className="board-waiting-name" text={p.name} max={64} min={28} floor={floorOf(perspective)} />
      {perspective === "hall" && <FitText className="board-waiting-club" text={p.club} max={36} min={28} />}
    </div>
  );

  return (
    <div
      className={`board board-waiting${next ? "" : " board-waiting-empty"}${perspective === "operator" ? " board-compact" : ""}`}
    >
      {upcoming && <BoardTicker upcoming={upcoming} animations={animations} />}
      {bannerUrl ? (
        <img className="board-waiting-banner" src={bannerUrl} alt={view.tournament} />
      ) : (
        <>
          <FitText
            className="board-tournament"
            text={view.tournament}
            max={next ? 48 : 72}
            min={28}
            floor={floorOf(perspective)}
          />
          {tournamentDate && <div className="board-waiting-date">{tournamentDate}</div>}
        </>
      )}
      {next && (
        <div key={changes} className={`board-waiting-next ${motion("next", animations, changes)}`}>
          <div className="board-status">{t("board.next")}</div>
          {perspective === "hall" && <HeaderLine header={next.header} />}
          <div className="board-waiting-pair">
            {sidesInOrder(perspective).map((side) => (
              <Fragment key={side}>{person(side, side === "Red" ? next.red : next.blue)}</Fragment>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
