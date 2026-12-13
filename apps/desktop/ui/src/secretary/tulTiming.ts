import type { SecretaryDayPlan, SecretaryDivision } from "../api";
import tulTimings from "./tulTimings.json";

/** Approximate execution times supplied by the tournament organizers, in seconds. */
export { tulTimings };

const nameKey = (name: string) => name.toLowerCase().replace(/\u0451/g, "\u0435").replace(/[\s\p{Dash_Punctuation}]/gu, "");
const secondsByName = new Map(tulTimings.flatMap(({ name, seconds, aliases }) =>
  [name, ...aliases].map((alias) => [nameKey(alias), seconds] as const)));

export const defaultTulOverheadSeconds = 60;
export const tulTimeVariation = 0.1;

export interface TimeEstimate {
  seconds: number;
  variation: number;
}

export function estimateDivisionTime(division: SecretaryDivision, plan: SecretaryDayPlan): TimeEstimate {
  if (division.discipline === "sparring" && division.sparringSeconds?.length === division.boutCount) {
    return { seconds: division.sparringSeconds.reduce((total, seconds) => total + seconds, 0), variation: 0 };
  }
  if (division.discipline !== "tul") {
    const count = division.discipline === "scored" ? division.performanceCount ?? division.athleteCount : division.boutCount;
    return { seconds: count * plan.minutesPerBout * 60, variation: 0 };
  }
  const fallback = plan.minutesPerTul * 60;
  const overhead = plan.tulOverheadSeconds ?? defaultTulOverheadSeconds;
  const fallbackPerformance = Math.max(0, fallback - overhead);
  if (!division.tulTiming) {
    const tuls = division.boutFormat?.kind === "tul" ? division.boutFormat.tuls : 1;
    return { seconds: division.boutCount * (overhead + tuls * fallbackPerformance), variation: 0 };
  }
  let fixed = 0;
  let execution = 0;
  for (const { tuls, programs } of division.tulTiming.meetings) {
    fixed += overhead;
    for (let pass = 0; pass < tuls; pass++) {
      const pool = programs[pass];
      if (!pool?.length) {
        fixed += fallbackPerformance;
        continue;
      }
      for (const name of pool) {
        const seconds = secondsByName.get(nameKey(name));
        if (seconds === undefined) fixed += fallbackPerformance / pool.length;
        else execution += seconds / pool.length;
      }
    }
  }
  return { seconds: fixed + execution, variation: execution * tulTimeVariation };
}
