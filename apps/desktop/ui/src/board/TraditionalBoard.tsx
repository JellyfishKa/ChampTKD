import { useTranslation } from "react-i18next";
import type { BoardView } from "../lib/view";
import { HeaderLine, sidesInOrder, type Perspective } from "./BoardParts";
import { JudgesTable, ScoreFrame, SideName } from "./ScoreParts";

export type TraditionalView = Extract<BoardView, { screen: "traditional" }>;

/**
 * Traditional sparring: the time counts up to 0:75 as the device shows it, seconds past 59
 * included. A pair out of time scores 0 and the view says so in its cells; an ended run with no
 * winner is a tie, and the pairs perform again.
 */
export function TraditionalBoard({
  view,
  animations = true,
  perspective = "hall",
}: {
  view: TraditionalView;
  animations?: boolean;
  perspective?: Perspective;
}) {
  const { t } = useTranslation();
  const [left, right] = sidesInOrder(perspective).map((s) => (s === "Red" ? view.red : view.blue));
  const tie = view.stage === "ended" && view.winner === null && !view.winnerHidden;
  return (
    <ScoreFrame screen="traditional" perspective={perspective}>
      {perspective === "hall" && <HeaderLine header={view.header} />}
      <div className="sb-names">
        <SideName side={left} perspective={perspective} />
        <div className="sb-names-centre">
          {view.stage !== "running" && (
            <div className="sb-stage sb-stage-pause" data-stage>
              {t(`board.traditional.${view.stage}`)}
            </div>
          )}
          <div className="sb-time" data-time>
            {view.time}
          </div>
        </div>
        <SideName side={right} perspective={perspective} />
      </div>
      <JudgesTable
        red={view.red}
        blue={view.blue}
        winner={view.winner}
        animations={animations}
        perspective={perspective}
        centre={
          tie && (
            <div className="sb-tie">
              <div className="sb-tie-word">{t("board.traditional.tie")}</div>
              <div className="sb-tie-again">{t("board.traditional.again")}</div>
            </div>
          )
        }
      />
    </ScoreFrame>
  );
}
