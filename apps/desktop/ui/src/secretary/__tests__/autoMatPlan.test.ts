import { autoMatPlan, juniorRedBlack, type PlanDivision } from "../autoMatPlan";

const options = {
  mats: [1, 2], firstMat: 1, priority: [], tulFirst: true,
  dayPlan: { start: "09:00", end: "17:00", openingMinutes: 0, breakMinutes: 0, minutesPerBout: 5, minutesPerTul: 4 },
};
function division(id: string, boutCount: number, discipline: PlanDivision["discipline"] = "sparring"): PlanDivision {
  return { id, name: id, boutCount, athleteCount: boutCount + 1, mat: 1, discipline };
}

test("balances duration, preserving order within each discipline", () => {
  const input = [division("A", 4), division("B", 3, "tul"), division("C", 2, "tul")];
  const result = autoMatPlan(input, options);
  expect(result?.map(d => [d.id, d.mat])).toEqual([["B", 2], ["C", 2], ["A", 1]]);
  expect(autoMatPlan(input, { ...options, tulFirst: false })?.map(d => d.id)).toEqual(["A", "B", "C"]);
  expect(input.map(d => d.mat)).toEqual([1, 1, 1]);
});

test("rejects locked groups, missing scored assignments and invalid priority destinations", () => {
  const a = division("a", 3);
  expect(autoMatPlan([{ ...a, formatLock: "started" }], options)).toBeNull();
  expect(autoMatPlan([a, { ...division("p", 0, "scored"), mat: 0 }], options)).toBeNull();
  expect(autoMatPlan([a], { ...options, priority: ["a"], firstMat: 3 })).toBeNull();
  expect(autoMatPlan([a], { ...options, mats: [] })).toBeNull();
});

test("junior preset distinguishes 14–17 red and black belts from mixed groups", () => {
  const isJunior = (name: string) => juniorRedBlack(division(name, 2));
  expect(isJunior("Туль, Юниоры, 14-17 лет, 2 гуп - 1 гуп")).toBe(true);
  expect(isJunior("Спарринг, Юниорки, 14–17 лет, от 1 дан, 50-55 кг")).toBe(true);
  expect(isJunior("Спарринг, Юниорки, 14-17 лет, 4 гуп - 1 гуп")).toBe(false);
  expect(isJunior("Спарринг, Юниорки, 12-13 лет, 2 гуп - 1 гуп")).toBe(false);
});
