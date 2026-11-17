import { useState } from "react";
import { useTranslation } from "react-i18next";
import { getSecretaryResults, type ResultPlace, type SecretaryResults } from "../api";
import { Printout } from "../print/Printout";
import { useLoaded } from "../print/useLoaded";
import "./results.css";

type ReportMode = "participants" | "standings";

function Place({ place }: { place: ResultPlace | null }) {
  const { t } = useTranslation();
  if (place === null) return <span className="results-undecided">{t("results.place.pending")}</span>;
  if (typeof place === "string") return <>{t(`results.place.${place}`)}</>;
  if ("Exact" in place) return <>{place.Exact}</>;
  return <>{t("results.place.range", place.Range)}</>;
}

export function ResultsPaper({ report, mode, division, capturedAt }: {
  report: SecretaryResults; mode: ReportMode; division: string; capturedAt: string;
}) {
  const { t } = useTranslation();
  const categories = division ? report.divisions.filter((item) => item.id === division) : report.divisions;
  const provisional = mode === "standings" ? report.provisional : categories.some((item) => item.state !== "Finished");
  const settings = report.standingsSettings;
  return <article className="pr-paper pr-portrait results-paper">
    <header className="pr-head">
      <div><h2 className="pr-title">{report.tournament}</h2><p>{t(`results.${mode}`)}</p></div>
      <div className="pr-printed">{t("results.capturedAt", { time: capturedAt })}</div>
    </header>
    {(mode === "standings" ? report.divisions.length > 0 : categories.length > 0) && <p className={provisional ? "results-provisional" : "results-final"}>
      {t(provisional ? "results.provisional" : "results.finished")}
    </p>}
    {mode === "participants" ? categories.map((category) => <section className="results-category" key={category.id}>
      <div className="results-category-heading"><h3>{category.code && <span className="results-category-code">{category.code} </span>}{category.label}</h3><span>{t(`results.state.${category.state}`)}</span></div>
      <table className="results-table">
        <thead><tr><th scope="col">{t("results.placeLabel")}</th><th scope="col">{t("results.participant")}</th>
          <th scope="col">{t("results.club")}</th><th scope="col">{t("results.region")}</th><th scope="col">{t("results.festival")}</th></tr></thead>
        <tbody>{category.rows.map((row) => <tr key={row.id}>
          <td><Place place={row.place} /></td><th scope="row">{row.name}{row.team && <> <span className="results-team">{t("results.team")}</span></>}</th>
          <td>{row.club || t("results.unspecified")}</td><td>{row.region || t("results.unspecified")}</td><td>{row.festivalMedals || "—"}</td>
        </tr>)}</tbody>
      </table>
      {category.rows.length === 0 && <p>{t("results.noParticipants")}</p>}
    </section>) : <>
      <div className="results-rules">
        <p>{t("results.standingsRule", { level: t(`results.level.${settings.level}`), order: t(`results.order.${settings.order}`), minimum: settings.medalMinEntrants })}</p>
        <p>{t(settings.countFestivalMedals ? "results.festivalIncluded" : "results.festivalExcluded")}</p>
        {settings.order === "Points" && <p>{t("results.pointsRule", { rules: settings.points.map((entry) => t("results.pointsEntry", entry)).join("; ") || t("results.noPoints") })}</p>}
      </div>
      <table className="results-table">
        <thead><tr><th scope="col">{t(`results.level.${settings.level}`)}</th><th scope="col">{t("results.gold")}</th>
          <th scope="col">{t("results.silver")}</th><th scope="col">{t("results.bronze")}</th><th scope="col">{t("results.festival")}</th><th scope="col">{t("results.points")}</th></tr></thead>
        <tbody>{report.standings.map((row) => <tr key={row.label}><th scope="row">{row.label || t("results.unspecified")}</th>
          <td>{row.medals.gold}</td><td>{row.medals.silver}</td><td>{row.medals.bronze}</td><td>{row.medals.festival}</td><td>{row.points}</td></tr>)}</tbody>
      </table>
      {report.standings.length === 0 && <p>{t("results.noStandings")}</p>}
    </>}
    {mode === "participants" && categories.length === 0 && <p>{t("results.empty")}</p>}
  </article>;
}

export function Results() {
  const { t, i18n } = useTranslation();
  const [revision, setRevision] = useState(0);
  const [mode, setMode] = useState<ReportMode>("participants");
  const [division, setDivision] = useState("");
  const [printing, setPrinting] = useState(false);
  const { data, failed } = useLoaded(async () => ({ report: await getSecretaryResults(), at: new Date() }), String(revision));
  const loading = !data && !failed;
  const selectedDivision = data?.report.divisions.some((item) => item.id === division) ? division : "";
  const capturedAt = data?.at.toLocaleString(i18n.language === "en" ? "en-GB" : "ru-RU") ?? "";
  const paper = data && <ResultsPaper report={data.report} mode={mode} division={selectedDivision} capturedAt={capturedAt} />;
  return <section className="secretary-panel results" aria-labelledby="results-title" aria-busy={loading}>
    <div className="secretary-panel-header"><h2 id="results-title">{t("results.title")}</h2>
      <button type="button" className="secretary-button" disabled={loading || printing} onClick={() => setRevision((value) => value + 1)}>{t("results.refresh")}</button>
      <button type="button" className="secretary-button secretary-primary" disabled={!data || printing} onClick={() => setPrinting(true)}>{t("results.print")}</button>
    </div>
    <p className="secretary-muted">{t("results.snapshotNote")}</p>
    <div className="results-controls">
      <label>{t("results.report")}<select disabled={loading || printing} value={mode} onChange={(event) => setMode(event.target.value as ReportMode)}>
        <option value="participants">{t("results.participants")}</option><option value="standings">{t("results.standings")}</option>
      </select></label>
      {mode === "participants" && <label>{t("results.category")}<select disabled={!data || printing} value={selectedDivision} onChange={(event) => setDivision(event.target.value)}>
        <option value="">{t("results.allCategories")}</option>
        {data?.report.divisions.map((item) => <option key={item.id} value={item.id}>{item.code ? `${item.code} ${item.label}` : item.label}</option>)}
      </select></label>}
    </div>
    {loading && <p role="status">{t("results.loading")}</p>}
    {failed && <p className="secretary-error" role="alert">{t("results.failed")}</p>}
    {paper && <div className="results-preview" tabIndex={0} role="region" aria-label={t("results.title")}>{paper}</div>}
    {printing && paper && <Printout onDone={() => setPrinting(false)}>{paper}</Printout>}
  </section>;
}
