import type { SecretaryDayPlan, SecretaryDivision } from "../api";
import { estimateDivisionTime } from "./tulTiming";

export type PlanDivision = Omit<SecretaryDivision, "boutCount"> & { boutCount?: number };
export type PlanAssignment = { id: string; mat: number };

export function juniorRedBlack(d: PlanDivision) {
  if (d.discipline === "scored" || !/(?:^|\D)14\s*[-–—−]\s*17(?!\d)/.test(d.name)) return false;
  // Do not move an entire mixed belt group (e.g. 4–1 gup) without the operator's choice.
  const belt = d.name.match(/(?:^|\D)(\d{1,2})\s*(?:[-–—−]\s*\d+\s*)?(\u0433\u0443\u043f|gup|\u0434\u0430\u043d|dan)/i);
  return !!belt && (/\u0434\u0430\u043d|dan/i.test(belt[2]) || [1, 2].includes(Number(belt[1])));
}

export function reservedForScoring(divisions: PlanDivision[], mat: number) {
  const groups = divisions.filter(d => d.mat === mat);
  return groups.length > 0 && groups.every(d => d.discipline === "scored");
}

type PlanOptions = {
  mats: number[];
  priority: string[];
  firstMat: number;
  tulFirst: boolean;
  dayPlan: SecretaryDayPlan;
};

export function autoMatPlan(divisions: PlanDivision[], options: PlanOptions) {
  const { mats, firstMat, tulFirst, dayPlan } = options;
  const priority = new Set(options.priority);
  const valid = (m: number) => Number.isInteger(m) && m > 0 && m <= 50;
  if (!mats.length || !mats.every(valid) || (priority.size && !mats.includes(firstMat))) return null;
  if (divisions.some(d => d.formatLock || d.liveTiming?.onBoard || d.liveTiming?.completedAt.some(t => t != null) ||
    d.scoredClosed || d.scoredPlayed || d.matches?.some(m => m.winner))) return null;
  const jobs = divisions.map(d => ({
    id: d.id, name: d.name, mat: d.mat, scored: d.discipline === "scored",
    day: d.code && /^[1-9]\d{4}$/.test(d.code) ? Number(d.code[0]) : 1,
    priority: priority.has(d.id), tul: d.discipline === "tul",
    seconds: estimateDivisionTime({ ...d, boutCount: d.boutCount ?? Math.max(0, d.athleteCount - 1) }, dayPlan).seconds,
  }));
  if (!jobs.some(j => !j.scored) || jobs.some(j => j.scored && (!valid(j.mat) || j.priority))) return null;
  if (jobs.filter(j => j.priority).length !== priority.size) return null;
  const preview = [];
  for (const day of [...new Set(jobs.map(j => j.day))].sort((a,b) => a - b)) {
    const groups = jobs.filter(j => j.day === day);
    const loads = new Map(mats.map(mat => [mat, { seconds: 0, count: 0 }]));
    function place(job: typeof groups[number], mat: number) {
      job.mat = mat;
      const load = loads.get(mat);
      if (load) { load.seconds += job.seconds; load.count++; }
    }
    for (const j of groups) {
      if (j.scored) place(j, j.mat);
      else if (j.priority) place(j, firstMat);
    }
    // Longest processing time first, then restore the original order within each programme.
    const movable = groups.filter(j => !j.scored && !j.priority);
    for (const job of movable.sort((a,b) => b.seconds - a.seconds)) {
      const [mat] = [...loads].sort(([,a],[,b]) => a.seconds - b.seconds || a.count - b.count)[0];
      place(job, mat);
    }
    const block = (j: typeof groups[number]) => j.scored ? 4 : j.priority ? (j.tul ? 0 : 1) : tulFirst && !j.tul ? 3 : 2;
    preview.push(...groups.sort((a,b) => block(a) - block(b)));
  }
  return preview;
}
