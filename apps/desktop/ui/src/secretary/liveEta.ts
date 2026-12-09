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

export function computeLiveMatSchedule(
  divisions: SecretaryDivision[],
  assignments: SecretaryInput["matByDivision"] | undefined,
  codes: SecretaryInput["categoryCodes"] | undefined,
  plan: SecretaryDayPlan,
  nowClockMinutes?: number,
): MatEtaSummary[] {
  const workStart = minutesOf(plan.start) + plan.breakMinutes + plan.openingMinutes;
  const actualNowMin =
    nowClockMinutes !== undefined
      ? nowClockMinutes
      : (() => {
          const d = new Date();
          return d.getHours() * 60 + d.getMinutes();
        })();
  const effectiveDay1Start = Math.max(actualNowMin, workStart);
  const waitBeforeOpening = Math.max(0, workStart - actualNowMin);

  const grouped = new Map<string, { day: number; mat: number; items: SecretaryDivision[] }>();
  for (const div of divisions) {
    const mat = assignments?.[div.id] ?? div.mat;
    if (!mat || mat <= 0) continue;
    const code = codes?.[div.id] ?? div.code ?? "";
    const day = /^[1-9]\d{4}$/.test(code) ? Number(code[0]) : 1;
    const key = `${day}:${mat}`;
    const bucket = grouped.get(key) ?? { day, mat, items: [] };
    bucket.items.push(div);
    grouped.set(key, bucket);
  }

  const mats: MatEtaSummary[] = [];
  for (const { day, mat, items } of grouped.values()) {
    const ordered = [...items].sort((a, b) => {
      const ca = codes?.[a.id] ?? a.code ?? "";
      const cb = codes?.[b.id] ?? b.code ?? "";
      if (ca && cb && ca !== cb) return ca.localeCompare(cb);
      return (a.order ?? 0) - (b.order ?? 0);
    });

    // Classify every category first so out-of-order running categories are scheduled on the cursor
    // ahead of waiting upcoming categories.
    const prepared = ordered.map((div) => {
      const isScored = div.discipline === "scored";
      const totalBouts = isScored
        ? (div.performanceCount ?? div.athleteCount)
        : div.boutCount;
      const playedBouts = isScored
        ? (div.scoredClosed ? totalBouts : Math.min(totalBouts, div.scoredPlayed ?? 0))
        : div.matches
          ? div.matches.filter((m) => Boolean(m.winner)).length
          : 0;
      const remainingBouts = Math.max(0, totalBouts - playedBouts);
      const est = estimateDivisionTime(div, plan);
      const estimatedMinutes = Math.max(1, Math.ceil(est.seconds / 60));

      let status: CategoryEtaStatus;
      let remainingMinutes: number;
      if ((isScored && div.scoredClosed) || (totalBouts > 0 && remainingBouts === 0)) {
        status = "finished";
        remainingMinutes = 0;
      } else if (playedBouts > 0) {
        status = "running";
        remainingMinutes = Math.max(
          1,
          Math.ceil((est.seconds * (remainingBouts / Math.max(1, totalBouts))) / 60),
        );
      } else {
        status = "upcoming";
        remainingMinutes = estimatedMinutes;
      }
      return { div, totalBouts, playedBouts, remainingBouts, estimatedMinutes, status, remainingMinutes };
    });

    // Future tournament days start at workStart of that day, independent of today's clock.
    const baseStartMin = day === 1 ? effectiveDay1Start : workStart;
    const baseOffsetFromNow = day === 1 ? waitBeforeOpening : 0;

    // Assign cursor offsets: running categories execute first, then upcoming categories in mat order.
    let cursorMin = 0;
    const etaById = new Map<string, { etaMinutesFromNow: number; etaStart: string; etaEnd: string }>();
    for (const pass of ["running", "upcoming"] as const) {
      for (const item of prepared) {
        if (item.status !== pass) continue;
        const offsetFromBase = cursorMin;
        const etaMinutesFromNow = pass === "running" && day === 1 && offsetFromBase === 0
          ? 0
          : baseOffsetFromNow + offsetFromBase;
        const startMin = pass === "running" && day === 1 && offsetFromBase === 0
          ? actualNowMin
          : baseStartMin + offsetFromBase;
        const etaStart = formatClockMinutes(startMin);
        const etaEnd = formatClockMinutes(startMin + item.remainingMinutes);
        etaById.set(item.div.id, { etaMinutesFromNow, etaStart, etaEnd });
        cursorMin += item.remainingMinutes;
      }
    }

    const rows: CategoryEtaRow[] = prepared.map((item) => {
      const timing = etaById.get(item.div.id) ?? {
        etaMinutesFromNow: 0,
        etaStart: formatClockMinutes(baseStartMin),
        etaEnd: formatClockMinutes(baseStartMin),
      };
      return {
        id: item.div.id,
        code: codes?.[item.div.id] ?? item.div.code ?? item.div.id,
        name: item.div.name,
        day,
        mat,
        discipline: item.div.discipline ?? "sparring",
        status: item.status,
        playedBouts: item.playedBouts,
        totalBouts: item.totalBouts,
        remainingBouts: item.remainingBouts,
        estimatedMinutes: item.estimatedMinutes,
        remainingMinutes: item.remainingMinutes,
        etaMinutesFromNow: timing.etaMinutesFromNow,
        etaStart: timing.etaStart,
        etaEnd: timing.etaEnd,
      };
    });

    mats.push({
      day,
      mat,
      remainingMinutes: cursorMin,
      etaFinish: formatClockMinutes(baseStartMin + cursorMin),
      deltaFromFastestMin: 0,
      categories: rows,
    });
  }

  mats.sort((a, b) => a.day - b.day || a.mat - b.mat);
  // Compute delta vs fastest mat on the same day so the director sees where to move categories.
  const minByDay = new Map<number, number>();
  for (const m of mats) {
    const prev = minByDay.get(m.day);
    if (prev === undefined || m.remainingMinutes < prev) {
      minByDay.set(m.day, m.remainingMinutes);
    }
  }
  for (const m of mats) {
    m.deltaFromFastestMin = m.remainingMinutes - (minByDay.get(m.day) ?? m.remainingMinutes);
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
      currentCategoryId:
        m.categories.find((c) => c.status === "running")?.id ??
        m.categories.find((c) => c.status === "upcoming")?.id ??
        null,
    })),
    categories: schedule.flatMap((m) => m.categories),
  };
}
