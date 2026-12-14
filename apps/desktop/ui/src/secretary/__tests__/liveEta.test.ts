import { describe, expect, it } from "vitest";
import type { SecretaryDivision } from "../../api";
import { defaultDayPlan } from "../DayEstimate";
import { buildVkEtaPayload, computeLiveMatSchedule, tournamentDay, tulFinishAlerts } from "../liveEta";

const makeDiv = (overrides: Partial<SecretaryDivision>): SecretaryDivision => ({
  id: "d1",
  name: "Boys 12-13 Sparring",
  athleteCount: 8,
  boutCount: 7,
  mat: 1,
  discipline: "sparring",
  order: 1,
  ...overrides,
});

describe("liveEta", () => {
  it("uses the actual remaining rounds and rests, including when a final is played out of order", () => {
    const division = makeDiv({
      sparringSeconds: [60, 60, 60, 60, 300, 300, 300],
      liveTiming: { completedAt: [0, 0, 0, 0, null, null, null], onBoard: false },
    });
    const calculate = () => computeLiveMatSchedule([division], undefined, undefined, defaultDayPlan, 660)[0].categories[0];
    expect(calculate()).toMatchObject({ estimatedMinutes: 19, remainingMinutes: 15 });
    division.liveTiming = { completedAt: [null, 0, 0, 0, 0, null, null], onBoard: false };
    expect(calculate()).toMatchObject({ estimatedMinutes: 19, remainingMinutes: 11 });
  });

  it("calculates cumulative category start ETAs, remaining bouts, and mat deltas", () => {
    const divisions: SecretaryDivision[] = [
      makeDiv({
        id: "m1-1",
        code: "10101",
        name: "Mat 1 Cat A",
        mat: 1,
        boutCount: 4,
        matches: [
          { number: 1, round: 2, red: "A", blue: "B", winner: "A" },
          { number: 2, round: 2, red: "C", blue: "D", winner: "C" },
          { number: 3, round: 1, red: "A", blue: "C", winner: null },
          { number: 4, round: 1, red: "B", blue: "D", winner: null },
        ],
      }),
      makeDiv({
        id: "m1-2",
        code: "10102",
        name: "Mat 1 Cat B",
        mat: 1,
        boutCount: 6,
      }),
      makeDiv({
        id: "m2-1",
        code: "10201",
        name: "Mat 2 Cat A",
        mat: 2,
        boutCount: 2,
      }),
    ];

    // Now is 11:00 (660 min), workStart is 10:30 (630 min) -> uses 11:00.
    const schedule = computeLiveMatSchedule(divisions, undefined, undefined, defaultDayPlan, 11 * 60);
    expect(schedule).toHaveLength(2);

    const mat1 = schedule[0];
    expect(mat1.mat).toBe(1);
    expect(mat1.categories[0].status).toBe("running");
    expect(mat1.categories[0].playedBouts).toBe(2);
    expect(mat1.categories[0].remainingBouts).toBe(2);
    expect(mat1.categories[0].remainingMinutes).toBe(10); // 2 remaining bouts * 5 min
    expect(mat1.categories[0].etaStart).toBe("11:00");
    expect(mat1.categories[1].status).toBe("upcoming");
    expect(mat1.categories[1].etaMinutesFromNow).toBe(10);
    expect(mat1.categories[1].etaStart).toBe("11:10");
    expect(mat1.categories[1].etaEnd).toBe("11:40");
    expect(mat1.remainingMinutes).toBe(40);
    expect(mat1.deltaFromFastestMin).toBe(30); // Mat 2 only has 10 min left

    const mat2 = schedule[1];
    expect(mat2.remainingMinutes).toBe(10);
    expect(mat2.deltaFromFastestMin).toBe(0);

    const vk = buildVkEtaPayload("City Cup", schedule, "2026-12-08T08:00:00Z");
    expect(vk.version).toBe(2);
    expect(vk.mats).toHaveLength(2);
    expect(vk.categories).toHaveLength(3);
    // Neither a partially played bracket nor the first upcoming group proves activity.
    expect(vk.mats.map((mat) => mat.currentCategoryId)).toEqual([null, null]);
  });
});

const at = (minute: number) => new Date().setHours(0, minute, 0, 0);
const paced = (mat: number, marks: (number | null)[], extra: Partial<SecretaryDivision> = {}) =>
  makeDiv({ id: String(mat), mat, boutCount: marks.length,
    liveTiming: { onBoard: false, completedAt: marks.map((m) => m === null ? null : at(m)) }, ...extra });
const plan = { ...defaultDayPlan, breakMinutes: 0, end: "11:00" };

it("exports only a confirmed on-board category for today's original mat", () => {
  const active = paced(1, [null], { liveTiming: { onBoard: true, completedAt: [null] } });
  const current = (today: number, mat: number) => {
    const schedule = computeLiveMatSchedule([active], { "1": mat }, undefined, plan, 650, today);
    return buildVkEtaPayload("Cup", schedule).mats[0].currentCategoryId;
  };
  expect(current(1, 1)).toBe("1");
  expect(current(0, 1)).toBeNull();
  expect(current(1, 2)).toBeNull();
});

it("keeps tomorrow's start at the configured clock time, even when today's hour is later", () => {
  const today = tournamentDay({ year: 2026, month: 12, day: 14 }, new Date(2026, 11, 13, 14));
  expect(today).toBe(0);
  const [mat] = computeLiveMatSchedule([paced(1, [null])], undefined, undefined, plan, 14 * 60, today);
  expect(mat.categories[0]).toMatchObject({ etaStart: "10:00", etaMinutesFromNow: 1200 });
});

it("does not reserve time for closed scored groups with incomplete timestamps", () => {
  const closed = paced(1, [null], { discipline: "scored", scoredClosed: true,
    liveTiming: { onBoard: false, completedAt: [0, 0, null, null] } });
  const [mat] = computeLiveMatSchedule([closed, paced(1, [null], { id: "next", order: 2 })],
    undefined, undefined, plan, 650);
  expect(mat.categories[1]).toMatchObject({ status: "finished", remainingMinutes: 0, etaEnd: "10:50" });
  expect(mat.categories[0].etaStart).toBe("10:50");
  expect(mat.remainingMinutes).toBe(5);
});

it("alerts at 25 minutes for today's active tul block and suggests only unstarted tul", () => {
  const active = paced(1, [605, null, null, null, null, null], { discipline: "tul" });
  const spare = paced(2, Array(9).fill(null), { discipline: "tul" });
  const sparring = paced(1, Array(15).fill(null), { id: "s", order: 0 });
  const calculate = (minutesPerTul: number, move = false) => computeLiveMatSchedule(
    [sparring, active, spare], move ? { "2": 1 } : undefined, undefined, { ...plan, minutesPerTul }, 630);
  expect(calculate(5)[0].categories[0].discipline).toBe("tul");
  expect(tulFinishAlerts(calculate(6), 1)).toEqual([]);
  expect(tulFinishAlerts(calculate(5), 1)).toEqual([{ mat: 1, minutes: 25, donor: 2 }]);
  expect(tulFinishAlerts(calculate(5), 2)).toEqual([]);
  expect(tulFinishAlerts(calculate(5, true), 1)).toEqual([]);
  expect(tulFinishAlerts(calculate(4), 1)[0].minutes).toBe(20);
});

it("adapts independently to fast and slow mats without changing the saved plan", () => {
  const divisions = [paced(1, [600, 603, 606, 609, null, null]), paced(2, [600, 608, 616, 624, null, null])];
  const [fast, slow] = computeLiveMatSchedule(divisions, undefined, undefined, plan, 650);
  expect(fast).toMatchObject({ paceFactor: 0.6, paceSamples: 3, remainingMinutes: 6, etaFinish: "10:56", idleMinutes: 41 });
  expect(slow).toMatchObject({ paceFactor: 1.6, remainingMinutes: 16, etaFinish: "11:06", overrunMinutes: 6, deltaFromFastestMin: 10 });
  const manual = computeLiveMatSchedule(divisions, undefined, undefined, { ...plan, adjustPace: false }, 650);
  expect(manual.map((m) => m.remainingMinutes)).toEqual([10, 10]);
  expect(divisions[0].boutCount).toBe(6);
});

it("leaves bursts, extended downtime, future results and insufficient samples out of the pace", () => {
  const [one, two] = computeLiveMatSchedule([
    paced(1, [600, 600, 603, 606, 670, 673, 700, null]),
    paced(2, [600, 603, 606, 670, null]),
  ], undefined, undefined, plan, 680);
  expect(one).toMatchObject({ paceSamples: 3, paceFactor: 0.6, idleMinutes: 7 });
  expect(two).toMatchObject({ paceSamples: 2, paceFactor: 1 });
});

it("uses the last nine intervals and bounds extreme changes in either direction", () => {
  const [fast, slow] = computeLiveMatSchedule([
    paced(1, [600, 608, 616, 624, 632, 640, 642, 644, 646, 648, 650, null]),
    paced(2, [600, 613, 626, 639, null]),
  ], undefined, undefined, plan, 650);
  expect(fast).toMatchObject({ paceSamples: 9, paceFactor: 0.5 });
  expect(slow.paceFactor).toBe(2);
});

it("subtracts the scheduled break from observations, only reserves the remaining part, and never double counts", () => {
  const timed = { ...plan, breakStart: "10:15", breakMinutes: 20 };
  const estimate = (now: number) => computeLiveMatSchedule([paced(1, [600, 605, 610, 636, null])], undefined, undefined, timed, now)[0];
  expect(estimate(636)).toMatchObject({ paceSamples: 3, paceFactor: 1, etaFinish: "10:41" });
  const single = (now: number) => computeLiveMatSchedule([paced(1, [null])], undefined, undefined, timed, now)[0];
  expect(single(610).etaFinish).toBe("10:15");
  expect(single(611).etaFinish).toBe("10:36");
  expect(single(630)).toMatchObject({ remainingMinutes: 10, etaFinish: "10:40" });
  expect(single(630).categories[0].etaStart).toBe("10:35");
  expect(single(635).etaFinish).toBe("10:40");
  expect(single(580).categories[0].etaMinutesFromNow).toBe(20);
});

it("excludes completed patterns, prioritises the actual bout and uses plan order over historical codes", () => {
  const divisions = [
    paced(1, [null], { id: "waiting", code: "10101", order: 4 }),
    paced(1, [null], { id: "first", code: "10103", order: 2 }),
    paced(1, [null], { id: "active", liveTiming: { onBoard: true, completedAt: [null] }, order: 9 }),
    paced(1, [600, null], { id: "tul", discipline: "tul", tulTiming: { meetings: [
      { tuls: 1, programs: [["Chon-Ji"]] }, { tuls: 2, programs: [["Чон-Джи"], ["Дан-Гун"]] },
    ] } }),
  ];
  const [m] = computeLiveMatSchedule(divisions, undefined, undefined, plan, 640);
  expect(m.categories.map((row) => row.id)).toEqual(["active", "tul", "first", "waiting"]);
  expect(m.categories[1].remainingMinutes).toBe(2);
  expect(m.etaFinish).toBe("10:57");
});

it("isolates days, completed mats, missing timestamps and an unsaved transfer", () => {
  const result = computeLiveMatSchedule([
    paced(1, [600, 603, 606, 609, null]), paced(2, [600, 603, 606, 609, null], {code: "20201"}),
    paced(3, [null], { liveTiming: { completedAt: [0], onBoard: false }}),
  ], {"1":4}, undefined, plan, 650);
  expect(result[0]).toMatchObject({ mat: 3, finished: true, remainingMinutes: 0 });
  expect(result[1]).toMatchObject({ mat: 4, paceSamples: 0, etaFinish: "10:55" });
  expect(result[2]).toMatchObject({ day: 2, paceSamples: 0, etaFinish: "10:05" });
});
