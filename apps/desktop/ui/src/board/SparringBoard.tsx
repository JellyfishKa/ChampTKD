import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import type { BoardView, RoundLine } from "../lib/view";
import { DuelBoard, type Perspective } from "./BoardParts";

type Sparring = Extract<BoardView, { screen: "sparring" }>;

function roundText(t: TFunction, round: RoundLine): string {
  switch (round.kind) {
    case "Extra":
      return t("board.extraRound");
    case "FirstTechnical":
      return t("board.firstTechnical");
    default:
      return t("board.round", { index: round.index });
  }
}

/** The personal bout: the judges' points, and the votes as the total. */
export default function SparringBoard({
  view,
  animations,
  perspective = "hall",
}: {
  view: Sparring;
  animations: boolean;
  perspective?: Perspective;
}) {
  const { t } = useTranslation();
  const v = view.votes;
  const status = view.paused ? t("board.pause") : view.inBreak ? t("board.break") : roundText(t, view.round);
  const score =
    v && view.winner ? (view.winner === "Red" ? { winner: v.red, loser: v.blue } : { winner: v.blue, loser: v.red }) : null;
  return (
    <DuelBoard
      header={view.header}
      time={view.time}
      status={status}
      pause={view.paused}
      running={!view.paused && !view.inBreak && view.winner === null && !view.winnerHidden}
      red={view.red}
      blue={view.blue}
      winner={view.winner}
      score={score}
      totals={{ testId: "votes", blue: v?.blue ?? "", middle: v?.draw ?? "", red: v?.red ?? "" }}
      animations={animations}
      perspective={perspective}
    />
  );
}
