import type { TFunction } from "i18next";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { getBoutProtocol } from "../api";
import type {
  BoutKey,
  BoutMode,
  DivisionId,
  ProtocolChange,
  ProtocolLine,
  ProtocolPeriod,
  ProtocolView,
  TeamTally,
} from "../lib/view";
import { Printout, useTimeOfDay } from "../print/Printout";
import { useLoaded } from "../print/useLoaded";
import { hasReportOfficials, PrintSignatures } from "../print/PrintSignatures";
import { useModalFocus } from "./useModalFocus";
import "../print/print.css";

type Load = (division: DivisionId, key: BoutKey) => Promise<ProtocolView>;

/** The tul-like modes count points in tenths: 98 is 9.8. */
function isTenths(mode: BoutMode | null): boolean {
  return mode === "Tul" || mode === "TeamTul" || mode === "TraditionalSparring";
}

function points(value: number, tenths: boolean): string {
  return tenths ? (value / 10).toFixed(1) : String(value);
}

function delta(from: number, to: number, tenths: boolean): string {
  const d = to - from;
  const sign = d > 0 ? "+" : d < 0 ? "−" : "";
  return `${sign}${points(Math.abs(d), tenths)}`;
}

function tally(value: TeamTally | null, t: TFunction): string {
  return value ? t("print.protocol.tally", { red: value.red, blue: value.blue }) : t("print.protocol.noTally");
}

/**
 * The period of a change. A tul-like bout counts attempts by their place in the meeting (1 the
 * meeting's own tuls, 2 the first tie-break), the same whether the box stopped early or not.
 */
function periodText(period: ProtocolPeriod, mode: BoutMode | null, t: TFunction): string {
  if (period.kind === "attempt") {
    if (period.attempt > 1) return t("print.protocol.periodTieBreak", { n: period.attempt - 1 });
    return period.stage === null
      ? t("print.protocol.periodMeeting")
      : `${t("print.protocol.periodMeeting")}, ${t("print.protocol.periodMeetingStage", { stage: period.stage })}`;
  }
  if (period.roundKind === "Extra") return t("print.protocol.periodExtra");
  if (period.roundKind === "FirstTechnical") return t("print.protocol.periodFirstTechnical");
  return t(mode === "TeamSparring" ? "print.protocol.periodFight" : "print.protocol.periodRound", {
    round: period.round,
  });
}

function whoText(change: ProtocolChange, t: TFunction): string {
  switch (change.kind) {
    case "points":
      return `${t(`print.protocol.side.${change.side}`)}, ${t("print.protocol.judge", { judge: change.judge })}`;
    case "remarks":
    case "warnings":
      return t(`print.protocol.side.${change.side}`);
    default:
      return "";
  }
}

function whatText(change: ProtocolChange, tenths: boolean, t: TFunction): string {
  switch (change.kind) {
    case "points":
      return t("print.protocol.points", {
        from: points(change.from, tenths),
        to: points(change.to, tenths),
        delta: delta(change.from, change.to, tenths),
      });
    case "remarks":
      return t("print.protocol.remarks", { from: change.from, to: change.to });
    case "warnings":
      return t("print.protocol.warnings", { from: change.from, to: change.to });
    case "roundKind":
      return t("print.protocol.roundKindChange", {
        from: t(`print.protocol.roundKind.${change.from}`),
        to: t(`print.protocol.roundKind.${change.to}`),
      });
    case "team":
      return t("print.protocol.team", { from: tally(change.from, t), to: tally(change.to, t) });
  }
}

/** The protocol of one bout as a sheet of paper: who, when, how much. */
export function ProtocolPaper({ protocol }: { protocol: ProtocolView }) {
  const { t } = useTranslation();
  const timeOfDay = useTimeOfDay();
  const tenths = isTenths(protocol.mode);
  const status = protocol.status;
  // Neither a missing journal nor one that cannot be read has a table to show.
  const noJournal = status.state === "missing" || status.state === "unreadable";
  const outcome = protocol.outcome;
  const rules = protocol.rulesWinner;
  const row = (line: ProtocolLine, i: number) => (
    <tr key={`${line.seq}-${i}`} data-testid="protocol-line">
      <td className="pr-num">{timeOfDay(new Date(line.at), true)}</td>
      <td className="pr-num">{line.time ?? ""}</td>
      <td>{periodText(line.period, protocol.mode, t)}</td>
      <td>{whoText(line.change, t)}</td>
      <td>{whatText(line.change, tenths, t)}</td>
      <td className="pr-num">
        {points(line.redTotal, tenths)} : {points(line.blueTotal, tenths)}
      </td>
    </tr>
  );
  return (
    <div className="pr-paper pr-portrait" data-testid="protocol-paper">
      <div className="pr-head">
        <div className="pr-title">
          {t("print.protocol.heading", { red: protocol.red?.name ?? "", blue: protocol.blue?.name ?? "" })}
        </div>
      </div>
      <div className="pr-note">
        {t("print.protocol.title", { number: protocol.number })}, {protocol.category}
      </div>
      {!!protocol.teamFights?.length && (
        <table className="pr-log pr-team-fights">
          <caption>{t("print.protocol.teamFights")}</caption>
          <thead><tr>
            <th>{t("operator.team.fight")}</th>
            <th>{t("operator.team.redFighter")}</th>
            <th>{t("operator.team.blueFighter")}</th>
            <th>{t("print.protocol.teamVotes")}</th>
          </tr></thead>
          <tbody>
            {protocol.teamFights.map((fight) => (
              <tr key={fight.fight}>
                <th scope="row">{fight.firstTechnique ? t("print.protocol.periodFirstTechnical")
                  : fight.fight > 5 ? t("operator.team.extra") : fight.fight}</th>
                <td>{fight.red ?? "—"}</td>
                <td>{fight.blue ?? "—"}</td>
                <td>{fight.votes ? t("operator.team.votesLine", { ...fight.votes }) :
                  fight.winner && <>{t(`print.protocol.side.${fight.winner}`)}
                    {!fight.firstTechnique && <> · {t("print.protocol.teamForfeit")}</>}</>}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {status.state === "damaged" && (
        <div className="pr-status pr-status-bad" role="alert" data-testid="protocol-status">
          {t("print.protocol.damaged", { records: status.records })}
        </div>
      )}
      {status.state === "missing" && (
        <div className="pr-status pr-status-bad" role="alert" data-testid="protocol-status">
          {t(protocol.teamFights?.length ? "print.protocol.teamMissingLog" : "print.protocol.missing")}
        </div>
      )}
      {status.state === "unreadable" && (
        <div className="pr-status pr-status-bad" role="alert" data-testid="protocol-status">
          {t("print.protocol.unreadable")}
        </div>
      )}
      {!noJournal && (
        <>
          <table className="pr-log">
            <thead>
              <tr>
                {(["when", "clock", "period", "who", "what", "score"] as const).map((c) => (
                  <th key={c}>{t(`print.protocol.${c}`)}</th>
                ))}
              </tr>
            </thead>
            <tbody>{protocol.lines.map(row)}</tbody>
          </table>
          {protocol.lines.length === 0 && <div className="pr-status">{t("print.protocol.noLines")}</div>}
        </>
      )}
      <div className="pr-outcome" data-testid="protocol-outcome">
        {outcome
          ? t("print.protocol.outcome", { name: outcome.name, by: t(`print.protocol.by.${outcome.by}`) })
          : t("print.protocol.noOutcome")}
      </div>
      {!noJournal && (
        <div className="pr-status">
          {rules
            ? t("print.protocol.rules", { side: t(`print.protocol.side.${rules}`) })
            : t("print.protocol.rulesNone")}
        </div>
      )}
      <PrintSignatures officials={protocol.officials} />
    </div>
  );
}

/**
 * The one entry point of the bout's journal: a dialog with the protocol of the bout, read from its
 * journal, that can be printed. A damaged or missing journal is said so, in plain words.
 */
export function BoutJournal({
  division,
  boutKey,
  onClose,
  load = getBoutProtocol,
}: {
  division: DivisionId;
  boutKey: BoutKey;
  onClose: () => void;
  load?: Load;
}) {
  const { t } = useTranslation();
  const [printing, setPrinting] = useState(false);
  const { data: protocol, failed } = useLoaded(() => load(division, boutKey), `${division}-${JSON.stringify(boutKey)}`);

  const { box, first } = useModalFocus<HTMLDivElement, HTMLButtonElement>(onClose, !printing);

  return (
    <div className="pr-overlay">
      <div ref={box} className="pr-panel pr-panel-narrow" role="dialog" aria-modal="true" aria-label={t("print.protocol.button")}>
        <div className="pr-bar">
          <div className="pr-bar-title">
            {protocol ? t("print.protocol.title", { number: protocol.number }) : t("print.protocol.button")}
          </div>
          <button
            type="button"
            className="pr-button pr-button-main"
            disabled={!hasReportOfficials(protocol?.officials)}
            onClick={() => setPrinting(true)}
          >
            {t("print.print")}
          </button>
          <button ref={first} type="button" className="pr-button" onClick={onClose}>
            {t("print.close")}
          </button>
        </div>
        <div className="pr-preview">
          {protocol && <ProtocolPaper protocol={protocol} />}
          {protocol && !hasReportOfficials(protocol.officials) && <p role="status">{t("secretary.errors.reportOfficialsRequired")}</p>}
          {!protocol && !failed && <div className="pr-state">{t("print.protocol.loading")}</div>}
          {failed && (
            <div className="pr-state pr-state-failed" role="alert">
              {t("print.protocol.failed")}
            </div>
          )}
        </div>
      </div>
      {printing && protocol && (
        <Printout onDone={() => setPrinting(false)}>
          <ProtocolPaper protocol={protocol} />
        </Printout>
      )}
    </div>
  );
}
