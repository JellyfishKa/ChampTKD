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
  const nowMin =
    nowClockMinutes !== undefined
      ? Math.max(nowClockMinutes, workStart)
      : (() => {
          const d = new Date();
          return Math.max(d.getHours() * 60 + d.getMinutes(), workStart);
        })();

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

    let cursorMin = 0;
    const rows: CategoryEtaRow[] = [];
    for (const div of ordered) {
      const totalBouts = div.boutCount;
      const playedBouts = div.matches
        ? div.matches.filter((m) => Boolean(m.winner)).length
        : 0;
      const remainingBouts = Math.max(0, totalBouts - playedBouts);
      const est = estimateDivisionTime(div, plan);
      const estimatedMinutes = Math.max(1, Math.ceil(est.seconds / 60));

      let status: CategoryEtaStatus;
      let remainingMinutes: number;
      if (totalBouts > 0 && remainingBouts === 0) {
        status = "finished";
        remainingMinutes = 0;
      } else if (playedBouts > 0) {
        status = "running";
        remainingMinutes = Math.max(
          1,
          Math.ceil((est.seconds * (remainingBouts / totalBouts)) / 60),
        );
      } else {
        status = "upcoming";
        remainingMinutes = estimatedMinutes;
      }

      const etaMinutesFromNow = status === "finished" ? 0 : cursorMin;
      const etaStart = formatClockMinutes(nowMin + etaMinutesFromNow);
      const etaEnd = formatClockMinutes(nowMin + etaMinutesFromNow + remainingMinutes);
      cursorMin += remainingMinutes;

      rows.push({
        id: div.id,
        code: codes?.[div.id] ?? div.code ?? div.id,
        name: div.name,
        day,
        mat,
        discipline: div.discipline ?? "sparring",
        status,
        playedBouts,
        totalBouts,
        remainingBouts,
        estimatedMinutes,
        remainingMinutes,
        etaMinutesFromNow,
        etaStart,
        etaEnd,
      });
    }

    // If nothing has started yet on this mat, mark the first upcoming category as next/running when cursor > 0.
    mats.push({
      day,
      mat,
      remainingMinutes: cursorMin,
      etaFinish: formatClockMinutes(nowMin + cursorMin),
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
