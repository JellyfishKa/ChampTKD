import { useTranslation } from "react-i18next";
import type { BoardView } from "../lib/view";
import { HeaderBar, JudgesTable, ScoreFrame, SideName } from "./ScoreParts";

export type TraditionalView = Extract<BoardView, { screen: "traditional" }>;

/**
 * Traditional sparring: the time counts up to 0:75 as the device shows it, seconds past 59
 * included. A pair out of time scores 0 and the view says so in its cells; an ended run with no
 * winner is a tie, and the pairs perform again.
 */
export function TraditionalBoard({ view }: { view: TraditionalView }) {
  const { t } = useTranslation();
  const tie = view.stage === "ended" && view.winner === null;
  return (
    <ScoreFrame screen="traditional">
      <HeaderBar header={view.header} />
      <div className="sb-names">
        <SideName side={view.blue} />
        <div className="sb-names-centre">
          {view.stage !== "running" && (
            <div className="sb-stage" data-stage>
              {t(`board.traditional.${view.stage}`)}
            </div>
          )}
          <div className="sb-time" data-time>
            {view.time}
          </div>
        </div>
        <SideName side={view.red} />
      </div>
      <JudgesTable
        red={view.red}
        blue={view.blue}
        winner={view.winner}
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
