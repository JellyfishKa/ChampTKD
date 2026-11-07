import { useCallback, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { logUiError, needsConfirmation, sendCommand } from "../api";
import { useOperatorView } from "../lib/useView";
import type { BoutKey, BoutPhase, BracketCell, DivisionRow, MatCommand, OperatorView } from "../lib/view";
import { Bracket, EntrantCard, keyOf, stageOfRound, useStageText } from "./Bracket";
import { BoutJournal } from "./BoutJournal";
import { Dialog } from "./Dialog";
import { DivisionList } from "./DivisionList";
import { MiniBoard } from "./MiniBoard";
import { CallSheetButton } from "../print/CallSheet";
import { PrintBracketButton } from "../print/PrintBracket";
import "./operator.css";

type Send = (cmd: MatCommand) => Promise<void>;

/** Phases of a bout on the board before anything was played: it can be left without a word. */
const NOT_STARTED: BoutPhase[] = ["selected", "staleBoard", "ready"];

/**
 * After a dialog closes, clicks are ignored this long: the second click of a double click on a
 * dialog's button must not land on the bracket underneath.
 */
export const AFTER_DIALOG_MS = 400;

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
 * then sent again with the confirmation. One command at a time: clicks while one is on its way
 * do nothing.
 */
export function OperatorPanels({ view, send }: { view: OperatorView; send: Send }) {
  const { t } = useTranslation();
  const stageText = useStageText();
  const [asking, setAsking] = useState<MatCommand | null>(null);
  /** The played bout whose details are open; looked up in each new view by its key. */
  const [detailsKey, setDetailsKey] = useState<BoutKey | null>(null);
  /** The played bout whose protocol is open over its details. */
  const [journalKey, setJournalKey] = useState<BoutKey | null>(null);
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const dialogClosedAt = useRef(-Infinity);

  /** Clicks right after a dialog closed, or while a command is on its way, are dropped. */
  const ready = () => !inFlight.current && performance.now() - dialogClosedAt.current >= AFTER_DIALOG_MS;
  const closeDialog = useCallback(() => {
    dialogClosedAt.current = performance.now();
    setAsking(null);
    setDetailsKey(null);
    setJournalKey(null);
  }, []);

  const run = useCallback(
    async (cmd: MatCommand, confirmed?: MatCommand) => {
      if (inFlight.current) return;
      inFlight.current = true;
      setBusy(true);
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
      } finally {
        inFlight.current = false;
        setBusy(false);
      }
    },
    [send],
  );

  const division = view.selectedDivision;
  const row = view.divisions.find((d) => d.id === division?.id);
  const bout = view.bout;
  const inProgress = !!bout && bout.onBoard && !NOT_STARTED.includes(bout.phase);
  const bracket = division?.bracket ?? null;

  const pickDivision = (r: DivisionRow) => {
    if (r.selected || !ready()) return;
    void run(
      { SelectDivision: { division: r.id, confirmed: false } },
      { SelectDivision: { division: r.id, confirmed: true } },
    );
  };
  const pickBout = (cell: BracketCell) => {
    if (!division || !ready()) return;
    void run(
      { SelectBout: { division: division.id, key: cell.key, confirmed: false } },
      { SelectBout: { division: division.id, key: cell.key, confirmed: true } },
    );
  };
  const openDetails = (cell: BracketCell) => {
    if (ready()) setDetailsKey(cell.key);
  };

  const cells = bracket ? [...bracket.rounds.flat(), ...(bracket.thirdPlace ? [bracket.thirdPlace] : [])] : [];
  // The details follow the view: a result undone elsewhere closes them.
  const details = detailsKey
    ? (cells.find((c) => keyOf(c) === JSON.stringify(detailsKey) && c.state === "played") ?? null)
    : null;
  const entrants = bracket
    ? (bracket.rounds[0]?.reduce((n, c) => n + (c.red ? 1 : 0) + (c.blue ? 1 : 0), 0) ?? 0)
    : 0;
  const stageOf = (cell: BracketCell) => {
    if (!bracket) return "";
    if (bracket.thirdPlace && keyOf(bracket.thirdPlace) === keyOf(cell)) return stageText({ kind: "thirdPlace" });
    const r = bracket.rounds.findIndex((round) => round.some((c) => keyOf(c) === keyOf(cell)));
    return stageText(cell.position?.stage ?? stageOfRound(r, bracket.rounds.length));
  };
  const failure = failed && (
    <div className="op-failed" role="alert">
      {t("operator.failed")}
    </div>
  );

  return (
    <div className="op-screen">
      <div className="op-columns">
        <DivisionList rows={view.divisions} onPick={pickDivision} />

        <section className="op-panel op-centre">
          {/* Printing: the call sheet of the mat's queue, and the selected category's bracket. */}
          <div className="pr-tools">
            <CallSheetButton />
            {division && bracket && <PrintBracketButton label={division.label} bracket={bracket} />}
          </div>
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
              {failure}
              {bracket ? (
                <>
                  <div className="op-hint">{t("operator.bracket.hint")}</div>
                  <Bracket bracket={bracket} onSelect={pickBout} onOpen={openDetails} busy={busy} />
                </>
              ) : (
                <div className="op-empty">{t("operator.bracket.noBracket")}</div>
              )}
            </>
          ) : (
            <>
              {failure}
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
          onClose={closeDialog}
          actions={[
            { label: t("operator.leave.stay", { number: bout?.number ?? "" }), onClick: closeDialog, tone: "main" },
            {
              label: t("operator.leave.leave"),
              tone: "danger",
              onClick: () => {
                closeDialog();
                void run(asking);
              },
            },
          ]}
        >
          {t("operator.leave.text", { number: bout?.number ?? "" })}
        </Dialog>
      )}

      {details && !journalKey && (
        <Dialog
          title={t("operator.details.title", { number: details.number ?? "", stage: stageOf(details) })}
          onClose={closeDialog}
          actions={[
            { label: t("operator.details.close"), onClick: closeDialog },
            ...(inProgress
              ? []
              : [
                  {
                    label: t("operator.details.reopen"),
                    tone: "main" as const,
                    onClick: () => {
                      closeDialog();
                      // The dialog itself is the confirmation: it says what the correction does.
                      void run({ ReopenBout: { key: details.key, confirmed: true } });
                    },
                  },
                ]),
            { label: t("print.protocol.button"), onClick: () => setJournalKey(details.key) },
          ]}
        >
          <div className="op-details">
            {details.red && <EntrantCard side="Red" person={details.red} winner={details.winner} full />}
            {details.blue && <EntrantCard side="Blue" person={details.blue} winner={details.winner} full />}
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

      {details && journalKey && division && (
        <BoutJournal division={division.id} boutKey={journalKey} onClose={() => setJournalKey(null)} />
      )}
    </div>
  );
}
