import { useTranslation } from "react-i18next";
import type { ScoredView } from "../lib/view";
import { Printout, useTimeOfDay } from "./Printout";
import { PrintSignatures, useReportPrint } from "./PrintSignatures";

export function PowerPrintButton({ label, scored }: { label: string; scored: ScoredView }) {
  const { t } = useTranslation();
  const time = useTimeOfDay();
  const { job, loading, error, prepare, done } = useReportPrint<{ label: string; scores: ScoredView }>();
  const ranked = job?.report.scores.rows.filter((row) => row.rank !== null && !row.withdrawn) ?? [];

  return <>
    <button type="button" className="op-button" disabled={loading || !!job}
      onClick={() => void prepare({ label, scores: scored })}>
      {t(scored.powerMeter ? "print.power.button" : "print.power.scoredButton")}
    </button>
    {error && <p role="alert">{t(error)}</p>}
    {job && <Printout onDone={done}>
      <article className="pr-paper pr-portrait">
        <header className="pr-head">
          <div>
            <h2 className="pr-title">{t(job.report.scores.powerMeter ? "print.power.title" : "print.power.scoredTitle")}</h2>
            <p>{job.report.label}</p>
          </div>
          <p className="pr-printed">{t("print.printedAt", { time: time(job.at) })}</p>
        </header>
        <p className="pr-note">{t(job.report.scores.closed ? "operator.scored.closed" : "results.provisional")}</p>
        {job.report.scores.rounds.map((round) => (
          <table key={round.roundNo} className="pr-power-table">
            <caption>{round.contestedPlace === null
              ? t("operator.scored.main")
              : t("operator.scored.round", { round: round.roundNo, place: round.contestedPlace })}</caption>
            <thead><tr>
              <th scope="col">№</th>
              <th scope="col">{t("operator.scored.entrant")}</th>
              {round.strikeLabels.map((strike) => (
                <th scope="col" key={strike.number}>{strike.name || t("operator.scored.strike", { number: strike.number })}</th>
              ))}
            </tr></thead>
            <tbody>{round.entries.map((entry, index) => (
              <tr key={entry.entrant}>
                <td>{index + 1}</td>
                <th scope="row">{entry.name}</th>
                {entry.strikes.map((result, i) => (
                  <td key={i}>{result === null ? "" : typeof result === "object" ? result.Points : t(`operator.scored.${result}`)}</td>
                ))}
              </tr>
            ))}</tbody>
          </table>
        ))}
        {ranked.length > 0 && <table className="pr-power-table">
          <caption>{t("results.participants")}</caption>
          <thead><tr>
            <th scope="col">{t("operator.scored.place")}</th>
            <th scope="col">{t("operator.scored.entrant")}</th>
            <th scope="col">{t("operator.scored.points")}</th>
          </tr></thead>
          <tbody>{ranked.map((row, index) => (
            <tr key={index}>
              <td>{row.rank}</td>
              <th scope="row">{row.name}{row.inReround && ` · ${t("operator.scored.reroundPending")}`}</th>
              <td>{row.total}</td>
            </tr>
          ))}</tbody>
        </table>}
        <PrintSignatures officials={job.officials} />
      </article>
    </Printout>}
  </>;
}
