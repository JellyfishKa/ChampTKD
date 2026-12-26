import type { SecretaryDayPlan, SecretaryDivision, SecretaryInput } from "../api";
import { estimateDivisionTime } from "./tulTiming";

export type CategoryEtaStatus = "finished" | "running" | "upcoming";

export interface CategoryEtaRow {
  id: string;
  code: string;
  name: string;
  day: number;
  mat: number;
  discipline: SecretaryDivision["discipline"] | "sparring";
  status: CategoryEtaStatus;
  playedBouts: number;
  totalBouts: number;
  remainingBouts: number;
  estimatedMinutes: number;
  remainingMinutes: number;
  etaMinutesFromNow: number;
  etaStart: string;
  etaEnd: string;
}

export interface MatEtaSummary {
  /** Includes scheduled pauses and the mat's measured pace. */
  tulMinutesLeft?: number;
  currentCategoryId: string | null;
  paceFactor: number;
  paceSamples: number;
  overrunMinutes: number;
  idleMinutes: number;
  finished: boolean;
  day: number;
  mat: number;
  remainingMinutes: number;
  etaFinish: string;
  deltaFromFastestMin: number;
  categories: CategoryEtaRow[];
}

export interface VkEtaPayload {
  version: 2;
  generatedAt: string;
  tournament: string;
  mats: {
    day: number;
    mat: number;
    remainingMinutes: number;
    etaFinish: string;
    deltaFromFastestMin: number;
    currentCategoryId: string | null;
  }[];
  categories: CategoryEtaRow[];
}

function minutesOf(time: string): number {
  const [hours, minutes] = time.split(":").map(Number);
  if (!Number.isFinite(hours) || !Number.isFinite(minutes)) return 10 * 60;
  return 60 * hours + minutes;
}

export function formatClockMinutes(totalMinutes: number): string {
  const clamped = ((Math.round(totalMinutes) % 1440) + 1440) % 1440;
  const h = Math.floor(clamped / 60);
  const m = clamped % 60;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
}

function prepare(div: SecretaryDivision, plan: SecretaryDayPlan) {
  const scored = div.discipline === "scored";
  const stamps = div.liveTiming?.completedAt;
  const total = stamps?.length ?? (scored ? div.performanceCount ?? div.athleteCount : div.boutCount);
  const oldPlayed = scored ? div.scoredPlayed ?? 0 : div.matches?.filter((m) => m.winner).length ?? 0;
  const played = scored && div.scoredClosed ? total
    : stamps ? stamps.filter((at) => at !== null).length : Math.min(total, oldPlayed);
  const remaining = total - played;
  const status: CategoryEtaStatus = !remaining ? "finished"
    : played || div.liveTiming?.onBoard ? "running" : "upcoming";
  const base = estimateDivisionTime(div, plan).seconds / 60;
  const perBout = total ? base / total : 0;
  // A two-pattern final is not interchangeable with a one-pattern semifinal.
  const durations = div.sparringSeconds?.map(seconds => seconds / 60) ?? div.tulTiming?.meetings.map((meeting) =>
    estimateDivisionTime({ ...div, tulTiming: { meetings: [meeting] } }, plan).seconds / 60);
  const duration = (i: number) => durations?.[i] ?? perBout;
  const left = !remaining ? 0 : stamps ? stamps.reduce<number>((sum, at, i) => sum + (at === null ? duration(i) : 0), 0)
    : remaining * perBout;
  return { div, total, played, remaining, status, base, left, duration };
}

type Interval = { start: number; end: number };
function overlap(a: number, b: number, pause: Interval) {
  return Math.max(0, Math.min(b, pause.end) - Math.max(a, pause.start));
}
function resume(at: number, pause: Interval) {
  return at >= pause.start && at < pause.end ? pause.end : at;
}

// Completion-to-completion intervals include changeovers. Use a short robust window;
// a single walkover, LAN burst or long unexplained pause must not scale a whole day.
function matPace(items: ReturnType<typeof prepare>[], now: number, pause: Interval, mat: number) {
  const events = items.flatMap(({ div, duration }) => {
    if (div.mat !== mat) return [];
    return (div.liveTiming?.completedAt ?? []).flatMap((stamp, i) => {
      if (!stamp || stamp < now - 86_400_000 || stamp > now) return [];
      const date = new Date(stamp);
      if (date.toDateString() !== new Date(now).toDateString()) return [];
      return [{ at: date.getHours() * 60 + date.getMinutes() + date.getSeconds() / 60, expected: duration(i) }];
    });
  }).sort((a, b) => a.at - b.at);
  const ratios: number[] = [];
  for (let i = 1; i < events.length; i++) {
    const { at, expected } = events[i];
    const previous = events[i - 1].at;
    const interval = at - previous - overlap(previous, at, pause);
    const ratio = interval / expected;
    if (interval >= 0.25 && ratio >= 0.25 && ratio <= 3) ratios.push(ratio);
  }
  const sample = ratios.slice(-9).sort((a, b) => a - b);
  const mid = Math.floor(sample.length / 2);
  const median = sample.length < 3 ? 1 : (sample[mid] + sample[Math.floor((sample.length - 1) / 2)]) / 2;
  return { factor: Math.max(0.5, Math.min(2, median)), samples: sample.length, latest: events.at(-1)?.at };
}

export function tournamentDay(date: SecretaryInput["date"], now = new Date()): number {
  if (!date) return 1;
  const first = Date.UTC(date.year, date.month - 1, date.day);
  const current = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
  // Day 0 is the eve of the tournament. Never push tomorrow's start to today's clock.
  return Math.floor((current - first) / 86_400_000) + 1;
}

export function programmeBlock(d: Pick<SecretaryDivision, "discipline">) {
  return d.discipline === "tul" ? 0 : d.discipline === "scored" ? 2 : 1;
}

export function tulFinishAlerts(schedule: MatEtaSummary[], today: number) {
  const active = schedule.filter(m => m.day === today && m.tulMinutesLeft &&
    m.categories.some(c => c.discipline === "tul" && (c.playedBouts || c.status === "running")));
  return active.filter(m => m.tulMinutesLeft! <= 25).map(m => {
    const donor = schedule.filter(other => other.day === today && other.mat !== m.mat &&
      (other.tulMinutesLeft ?? 0) > m.tulMinutesLeft! &&
      other.categories.some(c => c.discipline === "tul" && c.status === "upcoming" && c.remainingBouts))
      .sort((a, b) => b.tulMinutesLeft! - a.tulMinutesLeft!)[0];
    return { mat: m.mat, minutes: m.tulMinutesLeft!, donor: donor?.mat };
  });
}

export function computeLiveMatSchedule(
  divisions: SecretaryDivision[],
  assignments: SecretaryInput["matByDivision"] | undefined,
  codes: SecretaryInput["categoryCodes"] | undefined,
  plan: SecretaryDayPlan,
  nowClockMinutes?: number,
  today = 1,
  explicitOrder = false,
): MatEtaSummary[] {
  const clock = new Date();
  const now = nowClockMinutes ?? clock.getHours() * 60 + clock.getMinutes();
  if (nowClockMinutes !== undefined) clock.setHours(0, now, 0, 0);
  const opening = minutesOf(plan.start) + plan.openingMinutes;
  // Earlier plans only stored the length and reserved it before the first bout.
  const start = plan.breakStart ? minutesOf(plan.breakStart) : opening;
  const pause = { start, end: start + plan.breakMinutes };
  const grouped = new Map<string, { day: number; mat: number; items: SecretaryDivision[] }>();
  for (const div of divisions) {
    const mat = assignments?.[div.id] ?? div.mat;
    if (!mat || mat <= 0) continue;
    const code = codes?.[div.id] ?? div.code ?? "";
    const day = /^[1-9]\d{4}$/.test(code) ? Number(code[0]) : 1;
    const key = day + ":" + mat;
    const bucket = grouped.get(key) ?? { day, mat, items: [] };
    bucket.items.push(div);
    grouped.set(key, bucket);
  }

  const mats: MatEtaSummary[] = [];
  const finishes = new Map<MatEtaSummary, number>();
  for (const { day, mat, items } of grouped.values()) {
    const prepared = items.map((div) => prepare(div, plan)).sort((a, b) =>
      Number(Boolean(b.div.liveTiming?.onBoard)) - Number(Boolean(a.div.liveTiming?.onBoard)) ||
      Number(a.status === "finished") - Number(b.status === "finished") ||
      (explicitOrder ? 0 : programmeBlock(a.div) - programmeBlock(b.div)) ||
      Number(b.status === "running") - Number(a.status === "running") ||
      (a.div.order ?? 0) - (b.div.order ?? 0) ||
      (codes?.[a.div.id] ?? a.div.code ?? "").localeCompare(codes?.[b.div.id] ?? b.div.code ?? ""));
    const currentDay = day === today;
    const pace = matPace(prepared, clock.getTime(), pause, mat);
    const paceFactor = currentDay && plan.adjustPace !== false ? pace.factor : 1;
    const finished = prepared.every((item) => item.status === "finished");
    const running = prepared.some((item) => item.status === "running");
    const anchor = currentDay ? Math.max(now, running ? 0 : opening) : opening;
    let cursor = anchor;
    let tulMinutesLeft: number | undefined;
    const rows: CategoryEtaRow[] = prepared.map(({ div, status, total, played, remaining, base, left }) => {
      const work = left * paceFactor;
      if (work > 0) cursor = resume(cursor, pause);
      const begin = cursor;
      cursor += work;
      if (begin < pause.start && cursor > pause.start) cursor += plan.breakMinutes;
      if (remaining && div.discipline === "tul") {
        tulMinutesLeft = Math.max(1, Math.ceil(cursor - (currentDay && running ? now : anchor)));
      }
      return {
        id: div.id, code: codes?.[div.id] ?? div.code ?? div.id, name: div.name, day, mat,
        discipline: div.discipline ?? "sparring", status, playedBouts: played, totalBouts: total,
        remainingBouts: remaining, estimatedMinutes: Math.ceil(base), remainingMinutes: Math.ceil(work),
        etaMinutesFromNow: status === "finished" ? 0 : Math.max(0, Math.ceil((day - today) * 1440 + begin - now)),
        etaStart: formatClockMinutes(Math.ceil(remaining ? begin : anchor)),
        etaEnd: formatClockMinutes(Math.ceil(remaining ? cursor : anchor)),
      };
    });
    const finish = finished ? pace.latest ?? anchor : cursor;
    const sinceResult = currentDay && !finished && pace.latest !== undefined
      ? now - pace.latest - overlap(pace.latest, now, pause) : 0;
    // Completed bouts prove progress, but the mat may have switched categories.
    const active = prepared.filter(({ div, status }) =>
      currentDay && div.mat === mat && div.liveTiming?.onBoard && status === "running");
    const summary: MatEtaSummary = {
      currentCategoryId: active.length === 1 ? active[0].div.id : null,
      day, mat, paceFactor, paceSamples: currentDay ? pace.samples : 0, tulMinutesLeft,
      idleMinutes: Math.max(0, Math.floor(sinceResult)),
      remainingMinutes: finished ? 0 : Math.ceil(cursor - anchor),
      overrunMinutes: finished ? 0 : Math.max(0, Math.ceil(cursor - minutesOf(plan.end))),
      finished, etaFinish: formatClockMinutes(Math.ceil(finish)), deltaFromFastestMin: 0,
      categories: rows,
    };
    mats.push(summary);
    finishes.set(summary, Math.ceil(finish));
  }
  mats.sort((a, b) => a.day - b.day || a.mat - b.mat);
  for (const m of mats) {
    const fastest = Math.min(...mats.filter((other) => other.day === m.day).map((other) => finishes.get(other)!));
    m.deltaFromFastestMin = finishes.get(m)! - fastest;
  }
  return mats;
}

export function buildVkEtaPayload(
  tournament: string,
  schedule: MatEtaSummary[],
  generatedAt = new Date().toISOString(),
): VkEtaPayload {
  return {
    version: 2,
    generatedAt,
    tournament,
    mats: schedule.map((m) => ({
      day: m.day,
      mat: m.mat,
      remainingMinutes: m.remainingMinutes,
      etaFinish: m.etaFinish,
      deltaFromFastestMin: m.deltaFromFastestMin,
      currentCategoryId: m.currentCategoryId,
    })),
    categories: schedule.flatMap((m) => m.categories),
  };
}
