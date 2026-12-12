import { useTranslation } from "react-i18next";
import type { BoardView, TulStageView, Votes } from "../lib/view";
import { FitText, HeaderLine, floorOf, sidesInOrder, type Perspective } from "./BoardParts";
import { JudgesTable, ScoreFrame, SideName } from "./ScoreParts";

export type TulView = Extract<BoardView, { screen: "tul" }>;

/**
 * Each extra tul has its own number. Between performances, «ready» names no tul.
 */
function stageKey(s: TulStageView): { key: string; n?: number } {
  if (s.stage === "ready") return { key: "board.tul.ready" };
  if (s.tieBreak) {
    if (s.stage === "result") return { key: "board.tul.tieBreakResult" };
    return s.attempt > 2 ? { key: "board.tul.tieBreakN", n: s.attempt - 1 } : { key: "board.tul.tieBreak" };
  }
  switch (s.stage) {
    case "firstTul":
      return { key: s.tuls > 1 ? "board.tul.first" : "board.tul.only" };
    case "secondTul":
      return { key: "board.tul.second" };
    case "result":
      return { key: s.tuls > 1 ? "board.tul.sumOfTwo" : "board.tul.result" };
  }
}

function displayedVotes(view: TulView): Votes {
  if (view.stage.stage === "ready") {
    return { red: 0, draw: view.red.cells.length, blue: 0 };
  }
  if (view.votes) return view.votes;
  const votes = { red: 0, draw: 0, blue: 0 };
  view.red.cells.forEach((red, i) => {
    const blue = view.blue.cells[i];
    if (red == null || blue == null || red === blue) votes.draw++;
    else if (red > blue) votes.red++;
    else votes.blue++;
  });
  return votes;
}

/** Personal and team tul: the same screen, names are the team's in a team tul. */
export function TulBoard({
  view,
  animations = true,
  perspective = "hall",
}: {
  view: TulView;
  animations?: boolean;
  perspective?: Perspective;
}) {
  const { t } = useTranslation();
  const { key, n } = stageKey(view.stage);
  const stage = t(key, { n });
  const votes = displayedVotes(view);
  const order = sidesInOrder(perspective);
  const [left, right] = order.map((s) => (s === "Red" ? view.red : view.blue));
  const [leftSide, rightSide] = order;
  const passScores = view.passScores ?? [];
  const votesOf = (item: NonNullable<TulView["passScores"]>[number], side: "Red" | "Blue") =>
    side === "Red" ? item.redVotes : item.blueVotes;
  return (
    <ScoreFrame screen="tul" perspective={perspective}>
      {perspective === "hall" && <HeaderLine header={view.header} />}
      <div className="sb-names">
        <SideName side={left} perspective={perspective} />
        <div className="sb-names-centre">
          <div className="sb-stage" data-stage>
            <FitText text={stage} max={30} min={28} floor={floorOf(perspective)} />
          </div>
          {view.tulName && (
            <FitText className="sb-tul-name" text={view.tulName} max={64} min={30} floor={floorOf(perspective)} />
          )}
        </div>
        <SideName side={right} perspective={perspective} />
      </div>
      <JudgesTable
        red={view.red}
        blue={view.blue}
        winner={view.winner}
        votes={votes}
        animations={animations}
        perspective={perspective}
        centre={
          <>
            <div className="sb-votes-caption">{t("board.votesCaption")}</div>
            <div className="sb-total sb-vote-draw" data-vote="draw">{votes.draw}</div>
          </>
        }
      />
      {passScores.length > 0 && (
        <div className="sb-history-bar" data-testid="tul-pass-scores">
          {passScores.map((item) => {
            const passWinner =
              item.redVotes > item.blueVotes
                ? "Red"
                : item.blueVotes > item.redVotes
                  ? "Blue"
                  : "Draw";
            return (
              <span
                key={item.pass}
                className="sb-history-item"
                data-winner={passWinner}
                title={item.tulName ?? undefined}
              >
                {t("board.tul.passScore", {
                  n: item.pass,
                  red: votesOf(item, leftSide),
                  blue: votesOf(item, rightSide),
                })}
              </span>
            );
          })}
        </div>
      )}
    </ScoreFrame>
  );
}
