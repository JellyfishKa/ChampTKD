import { describe, expect, it } from "vitest";
import type { SecretaryDivision } from "../../api";
import { defaultDayPlan } from "../DayEstimate";
import { buildVkEtaPayload, computeLiveMatSchedule } from "../liveEta";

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
    expect(vk.mats[0].currentCategoryId).toBe("m1-1");
  });
});
