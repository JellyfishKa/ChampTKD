import { useState } from "react";
import { useTranslation } from "react-i18next";
import { getSecretaryStatistics } from "../api";
import { useLoaded } from "../print/useLoaded";
import { emptyStatisticsFilters, filterStatistics, normalizedAffiliation, statisticsLeaders, summarizeStatistics, type StatisticsFilters, type StatisticsGrouping } from "./statistics-data";
import "./statistics.css";

export function Statistics() {
  const { t, i18n } = useTranslation();
  const [revision, setRevision] = useState(0);
  const [filters, setFilters] = useState<StatisticsFilters>(emptyStatisticsFilters);
  const [grouping, setGrouping] = useState<StatisticsGrouping>("club");
  const { data, failed } = useLoaded(async () => ({ report: await getSecretaryStatistics(), at: new Date() }), String(revision));
  const loading = !data && !failed;
  const categories = data ? filterStatistics(data.report, filters) : [];
  const includesFestival = categories.some((category) => category.isFestival === true);
  const totals = summarizeStatistics(categories);
  const leaders = statisticsLeaders(categories, grouping);
  const allCategories = data?.report.categories ?? [];
  const allRows = allCategories.flatMap((category) => category.rows);
  const distinct = (values: string[]) => [...new Set(values.filter(Boolean))].sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  const qualificationText = (value: number) => t(value < 10 ? "statistics.gup" : "statistics.dan", { number: value < 10 ? 10 - value : value - 9 });
  const select = (key: keyof StatisticsFilters, values: { value: string; label: string }[]) => <label key={key}>{t(`statistics.filters.${key}`)}
    <select value={filters[key]} disabled={!data} onChange={(event) => setFilters((current) => ({ ...current, [key]: event.target.value }))}>
      <option value="">{t("statistics.all")}</option>
      {filters[key] && !values.some((option) => option.value === filters[key]) && <option value={filters[key]}>{key === "qualification" ? qualificationText(Number(filters[key])) : key === "discipline" ? t(`statistics.discipline.${filters[key]}`) : filters[key]}</option>}
      {values.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
    </select></label>;
  const options = (values: string[]) => distinct(values).map((value) => ({ value, label: value }));
  const affiliationOptions = (values: string[]) => {
    const labels = new Map<string, string>();
    for (const value of values) {
      const key = normalizedAffiliation(value);
      if (key && !labels.has(key)) labels.set(key, value);
    }
    return [...labels.values()].sort((a, b) => a.localeCompare(b)).map((value) => ({ value, label: value.trim().replace(/\s+/g, " ") }));
  };
  return <section className="secretary-panel statistics" aria-labelledby="statistics-title" aria-busy={loading}>
    <header className="secretary-panel-header"><div><h2 id="statistics-title">{t("statistics.title")}</h2>{data && <p className="secretary-muted">{data.report.tournament}</p>}</div>
      <button type="button" className="secretary-button" disabled={loading} onClick={() => setRevision((value) => value + 1)}>{t("statistics.refresh")}</button>
    </header>
    <p className="secretary-muted">{t("statistics.description")}</p>
    <div className="statistics-filters">
      {select("day", options(allCategories.map((category) => category.code?.[0] ?? "1")))}
      {select("mat", options(allCategories.flatMap((category) => category.mat === null ? [] : [String(category.mat)])))}
      {select("discipline", distinct(allCategories.map((category) => category.discipline)).map((value) => ({ value, label: t(`statistics.discipline.${value}`) })))}
      {select("state", ["Draft", "Drawn", "Running", "Finished"].map((value) => ({ value, label: t(`results.state.${value}`) })))}
      {select("belt", ["gup", "dan"].map((value) => ({ value, label: t(`statistics.belt.${value}`) })))}
      {select("qualification", [...new Set(allRows.flatMap((row) => row.qualifications))].sort((a, b) => a - b).map((value) => ({ value: String(value), label: qualificationText(value) })))}
      {select("sportRank", options(allRows.flatMap((row) => row.sportRanks)))}
      {select("federation", affiliationOptions(allRows.map((row) => row.federation)))}
      {select("region", affiliationOptions(allRows.map((row) => row.region)))}
      {select("club", affiliationOptions(allRows.map((row) => row.club)))}
    </div>
    <div className="secretary-actions"><button className="secretary-button" type="button" disabled={!Object.values(filters).some(Boolean)} onClick={() => setFilters({ ...emptyStatisticsFilters })}>{t("statistics.clear")}</button>
      <p className="secretary-muted">{t("statistics.teamFilter")}</p></div>
    {loading && <p role="status">{t("statistics.loading")}</p>}
    {failed && <p role="alert" className="secretary-error">{t("statistics.failed")}</p>}
    {data && <>
      <p className="secretary-muted">{t("statistics.capturedAt", { time: data.at.toLocaleString(i18n.language === "en" ? "en-GB" : "ru-RU") })}</p>
      {totals.provisional && <p className="statistics-provisional" role="status">{t("statistics.provisional")}</p>}
      {!categories.length ? <p role="status">{t("statistics.empty")}</p> : <>
        <dl className="statistics-totals">
          <div><dt>{t("statistics.categories")}</dt><dd>{totals.categories}</dd><p>{t("statistics.finished", { count: totals.finished })}</p></div>
          <div><dt>{t("statistics.athletes")}</dt><dd>{totals.athletes}</dd><p>{t("statistics.unique")}</p></div>
          <div><dt>{t("statistics.participations")}</dt><dd>{totals.participations}</dd><p>{t("statistics.teamParticipations", { count: totals.teams })}</p></div>
          <div><dt>{t("statistics.medals")}</dt><dd>{totals.medals.gold + totals.medals.silver + totals.medals.bronze}</dd>{includesFestival && <p>{t("statistics.festivalCount", { count: totals.medals.festival })}</p>}</div>
        </dl>
        <dl className="statistics-medals">{(["gold", "silver", "bronze"] as const).map((medal) => <div key={medal}><dt>{t(`results.${medal}`)}</dt><dd>{totals.medals[medal]}</dd></div>)}</dl>
        <section className="statistics-leaders" aria-labelledby="statistics-leaders-title">
          <div className="secretary-panel-header"><h3 id="statistics-leaders-title">{t("statistics.leaders")}</h3><label>{t("statistics.groupBy")}
            <select value={grouping} onChange={(event) => setGrouping(event.target.value as StatisticsGrouping)}>
              {(["club", "region", "federation", "team", "athlete"] as const).map((value) => <option key={value} value={value}>{t(`statistics.group.${value}`)}</option>)}
            </select></label></div>
          <p className="secretary-muted">{t("statistics.leaderRule")}</p>
          {grouping === "athlete" && <p className="secretary-muted">{t("statistics.individualOnly")}</p>}
          {leaders.length ? <div className="secretary-table-wrap" tabIndex={0} role="region" aria-labelledby="statistics-leaders-title"><table className="secretary-table"><thead><tr><th scope="col">{t(`statistics.group.${grouping}`)}</th>
            <th scope="col">{t("results.gold")}</th><th scope="col">{t("results.silver")}</th><th scope="col">{t("results.bronze")}</th>{includesFestival && <th scope="col">{t("results.festival")}</th>}
          </tr></thead><tbody>{leaders.map((row) => <tr key={row.id}><th scope="row">{row.name || t("results.unspecified")}</th>
            <td>{row.gold}</td><td>{row.silver}</td><td>{row.bronze}</td>{includesFestival && <td>{row.festival}</td>}</tr>)}</tbody></table></div> : <p>{t("statistics.noMedals")}</p>}
        </section>
        <section aria-labelledby="statistics-categories-title"><h3 id="statistics-categories-title">{t("statistics.categoryList")}</h3>
          <div className="secretary-table-wrap" tabIndex={0} role="region" aria-labelledby="statistics-categories-title"><table className="secretary-table"><thead><tr><th scope="col">{t("categoryCodes.code")}</th><th scope="col">{t("results.category")}</th>
            <th scope="col">{t("statistics.filters.state")}</th><th scope="col">{t("statistics.participations")}</th><th scope="col">{t("statistics.medals")}</th></tr></thead>
            <tbody>{categories.map((category) => <tr key={category.id}><td>{category.code || "—"}</td><th scope="row">{category.label}</th><td>{t(`results.state.${category.state}`)}</td>
              <td>{category.rows.length}</td><td>{category.rows.filter((row) => row.medal !== null).length}</td></tr>)}</tbody></table></div>
        </section>
      </>}
    </>}
  </section>;
}
