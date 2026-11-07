import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";
import { logUiError, needsConfirmation, sendCommand } from "../api";
import { useOperatorView } from "../lib/useView";
import type { BoutPhase, BracketCell, DivisionRow, MatCommand, OperatorView } from "../lib/view";
import { Bracket, keyOf, stageOfRound, useStageText } from "./Bracket";
import { Dialog } from "./Dialog";
import { DivisionList } from "./DivisionList";
import { MiniBoard } from "./MiniBoard";
import "./operator.css";

type Send = (cmd: MatCommand) => Promise<void>;

/** Phases of a bout on the board before anything was played: it can be left without a word. */
const NOT_STARTED: BoutPhase[] = ["selected", "staleBoard", "ready"];

/** The operator's screen: the mat's view, kept up to date, and its commands. */
export default function OperatorScreen() {
  const { t } = useTranslation();
  const { view, error } = useOperatorView();
  if (!view) return <div className="op-screen op-no-view">{error ? t("operator.noView") : ""}</div>;
  return <OperatorPanels view={view} send={sendCommand} />;
}

/**
 * Left, the mat's categories; centre, the selected one's bracket; right, the small board and
 * the bout's actions. A command the mat refuses until confirmed is asked about in plain words,
 * then sent again with the confirmation.
 */
export function OperatorPanels({ view, send }: { view: OperatorView; send: Send }) {
  const { t } = useTranslation();
  const stageText = useStageText();
  const [asking, setAsking] = useState<MatCommand | null>(null);
  const [details, setDetails] = useState<BracketCell | null>(null);
  const [failed, setFailed] = useState(false);

  const run = useCallback(
    async (cmd: MatCommand, confirmed?: MatCommand) => {
      setFailed(false);
      try {
        await send(cmd);
      } catch (e) {
        if (confirmed && needsConfirmation(e)) {
          setAsking(confirmed);
          return;
        }
        console.error("The mat refused a command", e);
        logUiError(`The mat refused ${JSON.stringify(cmd)}: ${String(e)}`);
        setFailed(true);
      }
    },
    [send],
  );

  const division = view.selectedDivision;
  const row = view.divisions.find((d) => d.id === division?.id);
  const bout = view.bout;
  const inProgress = !!bout && bout.onBoard && !NOT_STARTED.includes(bout.phase);

  const pickDivision = (r: DivisionRow) => {
    if (r.selected) return;
    void run(
      { SelectDivision: { division: r.id, confirmed: false } },
      { SelectDivision: { division: r.id, confirmed: true } },
    );
  };
  const pickBout = (cell: BracketCell) => {
    if (!division) return;
    void run(
      { SelectBout: { division: division.id, key: cell.key, confirmed: false } },
      { SelectBout: { division: division.id, key: cell.key, confirmed: true } },
    );
  };

  const bracket = division?.bracket ?? null;
  const entrants = bracket
    ? bracket.rounds[0]?.reduce((n, c) => n + (c.red ? 1 : 0) + (c.blue ? 1 : 0), 0) ?? 0
    : 0;
  const stageOf = (cell: BracketCell) => {
    if (!bracket) return "";
    if (bracket.thirdPlace && keyOf(bracket.thirdPlace) === keyOf(cell)) return stageText({ kind: "thirdPlace" });
    const r = bracket.rounds.findIndex((round) => round.some((c) => keyOf(c) === keyOf(cell)));
    return stageText(cell.position?.stage ?? stageOfRound(r, bracket.rounds.length));
  };

  return (
    <div className="op-screen">
      <div className="op-columns">
        <DivisionList rows={view.divisions} onPick={pickDivision} />

        <section className="op-panel op-centre">
          {division ? (
            <>
              <div className="op-centre-head">
                <div className="op-centre-title" data-testid="bracket-title">
                  {division.label}
                </div>
                {row && bracket && (
                  <div className="op-centre-sub" data-testid="bracket-sub">
                    {t("operator.bracket.sub", { entrants, played: row.played, bouts: row.bouts })}
                  </div>
                )}
              </div>
              {failed && (
                <div className="op-failed" role="alert">
                  {t("operator.failed")}
                </div>
              )}
              {bracket ? (
                <>
                  <div className="op-hint">{t("operator.bracket.hint")}</div>
                  <Bracket bracket={bracket} onSelect={pickBout} onOpen={setDetails} />
                </>
              ) : (
                <div className="op-empty">{t("operator.bracket.noBracket")}</div>
              )}
            </>
          ) : (
            <>
              {failed && (
                <div className="op-failed" role="alert">
                  {t("operator.failed")}
                </div>
              )}
              <div className="op-empty">{t("operator.bracket.choose")}</div>
            </>
          )}
        </section>

        <aside className="op-panel op-right">
          <MiniBoard board={bout?.board ?? null} />
          {/* The bout's panel: banners' actions, prompts, rule timers and the main button. */}
          <div className="op-actions" data-testid="bout-actions" />
        </aside>
      </div>

      {asking && (
        <Dialog
          title={t("operator.leave.title", { number: bout?.number ?? "" })}
          onClose={() => setAsking(null)}
          actions={[
            { label: t("operator.leave.stay", { number: bout?.number ?? "" }), onClick: () => setAsking(null), tone: "main" },
            {
              label: t("operator.leave.leave"),
              tone: "danger",
              onClick: () => {
                setAsking(null);
                void run(asking);
              },
            },
          ]}
        >
          {t("operator.leave.text", { number: bout?.number ?? "" })}
        </Dialog>
      )}

      {details && (
        <Dialog
          title={t("operator.details.title", { number: details.number ?? "", stage: stageOf(details) })}
          onClose={() => setDetails(null)}
          actions={[
            { label: t("operator.details.close"), onClick: () => setDetails(null) },
            ...(inProgress
              ? []
              : [
                  {
                    label: t("operator.details.reopen"),
                    tone: "main" as const,
                    onClick: () => {
                      setDetails(null);
                      // The dialog itself is the confirmation: it says what the correction does.
                      void run({ ReopenBout: { key: details.key, confirmed: true } });
                    },
                  },
                ]),
          ]}
        >
          <div className="op-details">
            {(["Red", "Blue"] as const).map((side) => {
              const person = side === "Red" ? details.red : details.blue;
              return (
                person && (
                  <div
                    key={side}
                    className={`op-entrant op-entrant-${side}${details.winner === side ? " op-won" : " op-lost"}`}
                  >
                    <span className="op-entrant-name">{person.name}</span>
                    <span className="op-entrant-club">{person.club}</span>
                  </div>
                )
              );
            })}
            {details.winner && (
              <div className="op-details-won">
                {t("operator.details.won", {
                  name: (details.winner === "Red" ? details.red : details.blue)?.name ?? "",
                })}
              </div>
            )}
            <div className="op-details-note">
              {inProgress
                ? t("operator.details.notNow", { number: bout?.number ?? "" })
                : t("operator.details.reopenText")}
            </div>
          </div>
        </Dialog>
      )}
    </div>
  );
}
