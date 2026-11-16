import type { SecretaryStatistics, StatisticsCategory, StatisticsRow } from "../api";

export interface StatisticsFilters {
  day: string; mat: string; discipline: string; belt: string; qualification: string;
  sportRank: string; federation: string; region: string; club: string; state: string;
}
export const emptyStatisticsFilters: StatisticsFilters = {
  day: "", mat: "", discipline: "", belt: "", qualification: "", sportRank: "", federation: "", region: "", club: "", state: "",
};
export type StatisticsGrouping = "club" | "region" | "federation" | "team" | "athlete";
export interface MedalCounts { gold: number; silver: number; bronze: number; festival: number }
export interface StatisticsLeader extends MedalCounts { id: string; name: string }

export function normalizedAffiliation(value: string): string {
  return value.trim().replace(/\s+/g, " ").toLowerCase();
}

function matchesRow(row: StatisticsRow, filters: StatisticsFilters): boolean {
  if (filters.federation && normalizedAffiliation(row.federation) !== normalizedAffiliation(filters.federation)) return false;
  if (filters.region && normalizedAffiliation(row.region) !== normalizedAffiliation(filters.region)) return false;
  if (filters.club && normalizedAffiliation(row.club) !== normalizedAffiliation(filters.club)) return false;
  if (filters.sportRank && !row.sportRanks.includes(filters.sportRank)) return false;
  if ((filters.belt || filters.qualification) && !row.qualifications.some((qualification) =>
    (!filters.qualification || qualification === Number(filters.qualification)) &&
    (!filters.belt || (filters.belt === "dan" ? qualification >= 10 : qualification < 10)))) return false;
  return true;
}

export function filterStatistics(report: SecretaryStatistics, filters: StatisticsFilters): StatisticsCategory[] {
  const filteringRows = Boolean(filters.belt || filters.qualification || filters.sportRank || filters.federation || filters.region || filters.club);
  return report.categories.filter((category) =>
    (!filters.day || (category.code?.[0] ?? "1") === filters.day) &&
    (!filters.mat || (category.mat !== null && String(category.mat) === filters.mat)) &&
    (!filters.discipline || category.discipline === filters.discipline) &&
    (!filters.state || category.state === filters.state))
    .map((category) => ({ ...category, rows: category.rows.filter((row) => matchesRow(row, filters)) }))
    .filter((category) => !filteringRows || category.rows.length > 0);
}

function addMedals(counts: MedalCounts, row: StatisticsRow) {
  if (row.medal === "Gold") counts.gold += 1;
  if (row.medal === "Silver") counts.silver += 1;
  if (row.medal === "Bronze") counts.bronze += 1;
  counts.festival += row.festivalMedals;
}

export function summarizeStatistics(categories: StatisticsCategory[]) {
  const athletes = new Set<string>();
  const medals: MedalCounts = { gold: 0, silver: 0, bronze: 0, festival: 0 };
  let participations = 0;
  let teams = 0;
  for (const category of categories) for (const row of category.rows) {
    participations += 1;
    if (row.team) teams += 1;
    row.athleteIds.forEach((id) => athletes.add(id));
    addMedals(medals, row);
  }
  return { categories: categories.length, finished: categories.filter((item) => item.state === "Finished").length,
    athletes: athletes.size, participations, teams, medals, provisional: categories.some((item) => item.state !== "Finished") };
}

/** Team medals remain team medals; never expand one medal over team members. */
export function statisticsLeaders(categories: StatisticsCategory[], grouping: StatisticsGrouping): StatisticsLeader[] {
  const rows = new Map<string, StatisticsLeader>();
  for (const category of categories) for (const row of category.rows) {
    if ((grouping === "team" && !row.team) || (grouping === "athlete" && row.team)) continue;
    const individual = grouping === "team" || grouping === "athlete";
    const id = individual ? row.id : normalizedAffiliation(row[grouping]);
    const name = individual ? row.name : row[grouping];
    const leader = rows.get(id) ?? { id, name, gold: 0, silver: 0, bronze: 0, festival: 0 };
    addMedals(leader, row);
    rows.set(id, leader);
  }
  return [...rows.values()].filter((row) => row.gold + row.silver + row.bronze + row.festival > 0)
    .sort((a, b) => b.gold - a.gold || b.silver - a.silver || b.bronze - a.bronze || a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
}
