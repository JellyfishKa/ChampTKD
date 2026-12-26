import type { SecretaryDivision, SecretarySummary } from "../api";
import presets from "./roster-presets.json";

const RE_AGE_TOKEN = new RegExp(
  `${presets.categoryPatterns.ageRange}|${presets.categoryPatterns.agePlus}|${presets.categoryPatterns.ageSingle}`,
  "i",
);
const RE_RANK_TOKEN = new RegExp(
  `${presets.categoryPatterns.gup}|${presets.categoryPatterns.dan}`,
  "i",
);
const RE_WEIGHT_TOKEN = new RegExp(
  `${presets.categoryPatterns.weightRange}|${presets.categoryPatterns.weightSingle}`,
  "i",
);
const RE_PARSED_RANK = /^(\d+)\s*(\u0433\u0443\u043f|gup|\u0434\u0430\u043d|dan)$/i;

export interface AutoNameLabels {
  ageRange: (min: number, max: number) => string;
  ageSingle: (age: number) => string;
  gup: (n: number) => string;
  dan: (n: number) => string;
  weightRange: (min: string, max: string) => string;
  weightUpTo: (max: string) => string;
}

function rankOrder(qualification: string | null | undefined): number | null {
  const m = qualification?.trim().match(RE_PARSED_RANK);
  if (!m) return null;
  const n = Number(m[1]);
  const isDan = /^(?:\u0434\u0430\u043d|dan)$/i.test(m[2]);
  // 10 gup => 1 ... 1 gup => 10, 1 dan => 11 ... 6 dan => 16
  return isDan ? 10 + n : 11 - n;
}

function formatRank(order: number, labels: AutoNameLabels): string {
  return order > 10 ? labels.dan(order - 10) : labels.gup(11 - order);
}

function formatKg(grams: number): string {
  const kg = Math.round(grams / 100) / 10;
  return Number.isInteger(kg) ? String(kg) : String(kg).replace(".", ",");
}

/**
 * Builds a concise category name reflecting the actual ages, ranks, and weights
 * of the athletes currently in `division`, keeping its discipline/group prefix.
 * Returns `null` if no athletes with metadata exist or the name would not change.
 */
export function suggestCategoryName(
  division: SecretaryDivision,
  athletes: SecretarySummary["athletes"] | undefined,
  labels: AutoNameLabels,
): string | null {
  if (!division.entrants?.length || !athletes?.length) return null;
  const byId = new Map(athletes.map((a) => [a.id, a]));
  const members = division.entrants
    .map((e) => ("Athlete" in e.participant ? byId.get(e.participant.Athlete) : undefined))
    .filter((a): a is NonNullable<typeof a> => Boolean(a));
  if (!members.length) return null;

  const segments = division.name.split(",").map((s) => s.trim()).filter(Boolean);
  const prefix: string[] = [];
  for (const seg of segments) {
    if (RE_AGE_TOKEN.test(seg) || RE_RANK_TOKEN.test(seg) || RE_WEIGHT_TOKEN.test(seg)) {
      break;
    }
    prefix.push(seg);
  }
  if (!prefix.length && segments.length) {
    prefix.push(segments[0]);
  }

  const ages = members.map((m) => m.age).filter((a): a is number => a != null && a > 0);
  const ranks = members.map((m) => rankOrder(m.qualification)).filter((r): r is number => r !== null);
  const weights = members.map((m) => m.weightGrams).filter((w): w is number => w != null && w > 0);

  const parts = [...prefix];
  if (ages.length) {
    const minAge = Math.min(...ages);
    const maxAge = Math.max(...ages);
    parts.push(minAge === maxAge ? labels.ageSingle(minAge) : labels.ageRange(minAge, maxAge));
  }
  if (ranks.length) {
    const minRank = Math.min(...ranks);
    const maxRank = Math.max(...ranks);
    parts.push(
      minRank === maxRank
        ? formatRank(minRank, labels)
        : `${formatRank(minRank, labels)} - ${formatRank(maxRank, labels)}`,
    );
  }
  if (division.discipline === "sparring" && weights.length) {
    const minW = Math.min(...weights);
    const maxW = Math.max(...weights);
    parts.push(
      minW === maxW
        ? labels.weightUpTo(formatKg(maxW))
        : labels.weightRange(formatKg(minW), formatKg(maxW)),
    );
  }

  const suggested = parts.join(", ");
  return suggested && suggested !== division.name ? suggested : null;
}
