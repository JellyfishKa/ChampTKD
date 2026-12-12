import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import type { BoardView, Side } from "../lib/view";
import { DuelBoard, sidesInOrder, type Perspective } from "./BoardParts";

type Team = Extract<BoardView, { screen: "teamSparring" }>;

/** The fight a team match goes to after five without a winner (`TEAM_EXTRA_BOUT_ROUND`). */
const EXTRA_FIGHT = 6;

/**
 * A team match: the current fight's points as in sparring, the closed fights' differences in
 * the middle of each judge's row, one column a fight. Below them the fights each side has won,
 * and the sums of votes as the totals.
 */
export default function TeamBoard({
  view,
  animations,
  perspective = "hall",
}: {
  view: Team;
  animations: boolean;
  perspective?: Perspective;
}) {
  const { t } = useTranslation();
  const { fights, tally } = view;
  const dense = fights.length >= 5;
  // The Roman number, then a column a closed fight; the fight numbers line up below them.
  const columns: CSSProperties = {
    gridTemplateColumns: fights.length
      ? `${dense ? "var(--mark-dense)" : "var(--mark)"} repeat(${fights.length}, minmax(0, 1fr))`
      : "1fr",
  };
  const fightsClass = dense ? "board-fights board-fights-dense" : "board-fights";
  const status = view.paused
    ? t("board.pause")
    : view.inBreak
      ? t("board.break")
      : view.fight === EXTRA_FIGHT
        ? t("board.extraFight")
        : t("board.fight", { fight: view.fight });
  const score =
    view.winner === "Red"
      ? { winner: tally.red, loser: tally.blue }
      : view.winner === "Blue"
        ? { winner: tally.blue, loser: tally.red }
        : null;

  const middle = (judge: number, mark: string) => (
    <div className={fightsClass} style={columns}>
      <span>{mark}</span>
      {fights.map((f) => {
        // Red minus blue: shown as how far the leader was ahead.
        const d = f.differences[judge] ?? 0;
        const lead: Side | undefined = d > 0 ? "Red" : d < 0 ? "Blue" : undefined;
        return (
          <span key={f.fight} className={`board-difference board-lead-${lead ?? "none"}`} data-testid="difference" data-lead={lead}>
            {Math.abs(d)}
          </span>
        );
      })}
    </div>
  );

  const fightNumbers = (
    <div className={`${fightsClass} board-fight-numbers`} style={columns}>
      <span className="board-fights-label" />
      {fights.map((f) => (
        <span
          key={f.fight}
          className={`board-fight board-fight-${f.winner ?? "none"}`}
          data-testid="fight"
          data-winner={f.winner ?? undefined}
        >
          {f.fight}
        </span>
      ))}
    </div>
  );

  // The match's own score beside the votes that decide it: the fights each side has won.
  const wonBy = (side: Side) => fights.reduce((n, f) => n + (f.winner === side ? 1 : 0), 0);
  const summaryLabel = t("board.team.summary", {
    red: wonBy("Red"),
    blue: wonBy("Blue"),
    redTally: tally.red,
    blueTally: tally.blue,
  });
  const order = sidesInOrder(perspective);
  const fightScore = (
    <div className="board-match" data-testid="match">
      <span className="board-fights-label">{fights.length ? t("board.fights") : ""}</span>
      <span className={`board-match-score board-match-${order[0]}`} data-side={order[0]}>
        {wonBy(order[0])}
      </span>
      <span className="board-match-sep">:</span>
      <span className={`board-match-score board-match-${order[1]}`} data-side={order[1]}>
        {wonBy(order[1])}
      </span>
    </div>
  );

  return (
    <DuelBoard
      header={view.header}
      position="meeting"
      time={view.time}
      status={status}
      pause={view.paused}
      running={!view.paused && !view.inBreak && view.winner === null && !view.winnerHidden}
      red={view.red}
      blue={view.blue}
      winner={view.winner}
      score={score}
      middle={middle}
      totals={{
        testId: "tally",
        blue: tally.blue,
        middle: (
          <div
            className={`board-fights-total${dense ? " board-fights-dense" : ""}`}
            aria-label={summaryLabel}
            title={summaryLabel}
          >
            {fightScore}
            {fightNumbers}
          </div>
        ),
        red: tally.red,
      }}
      animations={animations}
      perspective={perspective}
    />
  );
}
