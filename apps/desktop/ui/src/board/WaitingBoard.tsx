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

  const nextCategoryText = upcoming
    ? upcoming.remaining > 0
      ? t("board.upcoming", { category: upcoming.category, count: upcoming.remaining })
      : upcoming.category
    : null;

  return (
    <div
      className={`board board-waiting${next ? "" : " board-waiting-empty"}${bannerUrl ? " board-waiting-has-banner" : ""}${perspective === "operator" ? " board-compact" : ""}`}
    >
      {bannerUrl && (
        <img className="board-waiting-backdrop" src={bannerUrl} alt="" aria-hidden="true" />
      )}
      {upcoming && next && <BoardTicker upcoming={upcoming} animations={animations} />}
      {bannerUrl ? (
        <div className="board-waiting-hero">
          <img className="board-waiting-banner" src={bannerUrl} alt={view.tournament} />
          <div className="board-waiting-info">
            <FitText
              className="board-tournament board-waiting-hero-title"
              text={view.tournament}
              max={64}
              min={28}
              floor={floorOf(perspective)}
            />
            {tournamentDate && <div className="board-waiting-date board-waiting-date-pill">{tournamentDate}</div>}
          </div>
        </div>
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
      {!next && nextCategoryText && (
        <div className="board-waiting-footer" role="status" data-testid="board-ticker">
          <span className="board-waiting-footer-tag">{t("board.nextCategory")}</span>
          <span className="board-waiting-footer-text">{nextCategoryText}</span>
        </div>
      )}
    </div>
  );
}
