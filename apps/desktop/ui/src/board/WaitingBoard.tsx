import { Fragment } from "react";
import { useTranslation } from "react-i18next";
import type { BoardView, PersonLine, Side } from "../lib/view";
import { FitText, HeaderLine, boutKey, motion, sidesInOrder, useChangeCount, type Perspective } from "./BoardParts";

type Waiting = Extract<BoardView, { screen: "waiting" }>;

/** Between bouts: the tournament, and the next pair when one is chosen. */
export default function WaitingBoard({
  view,
  animations,
  perspective = "hall",
}: {
  view: Waiting;
  animations: boolean;
  perspective?: Perspective;
}) {
  const { t } = useTranslation();
  const { next } = view;
  const changes = useChangeCount(next ? boutKey(next.header, next.red, next.blue) : "");

  const person = (side: Side, p: PersonLine) => (
    <div className={`board-waiting-side board-${side}`}>
      <FitText className="board-waiting-name" text={p.name} max={64} min={28} />
      <FitText className="board-waiting-club" text={p.club} max={36} min={28} />
    </div>
  );

  return (
    <div className={`board board-waiting${next ? "" : " board-waiting-empty"}`}>
      <FitText className="board-tournament" text={view.tournament} max={next ? 48 : 72} min={28} />
      {next && (
        <div key={changes} className={`board-waiting-next ${motion("next", animations, changes)}`}>
          <div className="board-status">{t("board.next")}</div>
          <HeaderLine header={next.header} />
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
