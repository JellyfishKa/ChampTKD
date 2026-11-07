import { useTranslation } from "react-i18next";
import type { BoardView, TulStageView } from "../lib/view";
import { FitText, HeaderLine } from "./BoardParts";
import { JudgesTable, ScoreFrame, SideName } from "./ScoreParts";

export type TulView = Extract<BoardView, { screen: "tul" }>;

/**
 * The stage in words. A tie-break tul counts alone: the box may run two stages inside it on a
 * two-tul setup, but the board never calls it the second tul or the sum of two. Between
 * performances the view's attempt is the one already run, not the next, so «ready» names no tul.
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

/** Personal and team tul: the same screen, names are the team's in a team tul. */
export function TulBoard({ view, animations = true }: { view: TulView; animations?: boolean }) {
  const { t } = useTranslation();
  const { key, n } = stageKey(view.stage);
  const stage = t(key, { n });
  const votes = view.votes;
  return (
    <ScoreFrame screen="tul">
      <HeaderLine header={view.header} />
      <div className="sb-names">
        <SideName side={view.blue} />
        <div className="sb-names-centre">
          <div className="sb-stage" data-stage>
            <FitText text={stage} max={30} min={28} />
          </div>
          {view.tulName && <FitText className="sb-tul-name" text={view.tulName} max={64} min={30} />}
        </div>
        <SideName side={view.red} />
      </div>
      <JudgesTable
        red={view.red}
        blue={view.blue}
        winner={view.winner}
        animations={animations}
        centre={
          votes && (
            <div className="sb-votes" data-votes>
              <div className="sb-votes-caption">{t("board.votesCaption")}</div>
              <div className="sb-votes-line">
                <span className="sb-vote-blue" data-vote="blue">
                  {votes.blue}
                </span>
                <span className="sb-vote-draw" data-vote="draw">
                  {votes.draw}
                </span>
                <span className="sb-vote-red" data-vote="red">
                  {votes.red}
                </span>
              </div>
            </div>
          )
        }
      />
    </ScoreFrame>
  );
}
