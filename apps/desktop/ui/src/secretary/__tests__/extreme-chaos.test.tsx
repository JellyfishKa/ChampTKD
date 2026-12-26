import { afterEach, describe, expect, test, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { SecretaryDivision, SecretarySummary } from "../../api";
import { GroupEditor } from "../GroupEditor";
import { suggestCategoryName } from "../categoryAutoName";
import { autoMatPlan } from "../autoMatPlan";
import { defaultDayPlan } from "../DayEstimate";

afterEach(cleanup);

function makeSummary(divisions: SecretaryDivision[], athletes: SecretarySummary["athletes"]): SecretarySummary {
  return {
    athleteCount: athletes?.length ?? 0,
    clubCount: 2,
    divisionCount: divisions.length,
    boutCount: divisions.reduce((sum, d) => sum + d.boutCount, 0),
    divisions,
    athletes,
  };
}

describe("Extreme & chaos UI regression checks (1.3.1)", () => {
  test("3.3 & 11.1: suggestCategoryName recalculates age, rank, and weight concisely", () => {
    const div: SecretaryDivision = {
      id: "d1",
      name: "Спарринг, Юниоры, 14-15 лет, 6-3 гуп, до 50 кг",
      discipline: "sparring",
      mat: 1,
      athleteCount: 3,
      boutCount: 2,
      entrants: [
        { id: 1, name: "Иванов Иван", participant: { Athlete: 1 } },
        { id: 2, name: "Петров Пётр", participant: { Athlete: 2 } },
        { id: 3, name: "Сидоров Сидор", participant: { Athlete: 3 } },
      ],
    };
    const athletes: SecretarySummary["athletes"] = [
      { id: 1, name: "Иванов Иван", club: "А", admitted: true, age: 14, qualification: "6 гуп", weightGrams: 48000 },
      { id: 2, name: "Петров Пётр", club: "Б", admitted: true, age: 15, qualification: "3 гуп", weightGrams: 50000 },
      { id: 3, name: "Сидоров Сидор", club: "В", admitted: true, age: 16, qualification: "1 дан", weightGrams: 55000 },
    ];
    const suggested = suggestCategoryName(div, athletes, {
      ageRange: (min, max) => `${min}-${max} лет`,
      ageSingle: (age) => `${age} лет`,
      gup: (n) => `${n} гуп`,
      dan: (n) => `${n} дан`,
      weightRange: (min, max) => `${min}-${max} кг`,
      weightUpTo: (max) => `до ${max} кг`,
    });
    expect(suggested).toBe("Спарринг, Юниоры, 14-16 лет, 6 гуп - 1 дан, 48-55 кг");
  });

  test("3.3, 8.3 & 11.1: GroupEditor shows solo merge shortcut, 2-entrant final badge, and asks before auto-rename", async () => {
    await initI18n("ru");
    const onGroup = vi.fn();
    const athletes: SecretarySummary["athletes"] = [
      { id: 1, name: "Одинцов Олег", club: "А", admitted: true, age: 16, qualification: "2 гуп", weightGrams: 58000 },
      { id: 2, name: "Двойнин Денис", club: "Б", admitted: true, age: 14, qualification: "6 гуп", weightGrams: 50000 },
      { id: 3, name: "Тройнин Тимур", club: "В", admitted: true, age: 15, qualification: "4 гуп", weightGrams: 52000 },
    ];
    const soloDiv: SecretaryDivision = {
      id: "solo",
      name: "Спарринг, Юниоры, 16-17 лет, 2 гуп, до 60 кг",
      discipline: "sparring",
      mat: 1,
      athleteCount: 1,
      boutCount: 0,
      compatibleGroupIds: ["pair"],
      entrants: [{ id: 1, name: "Одинцов Олег", participant: { Athlete: 1 } }],
    };
    const pairDiv: SecretaryDivision = {
      id: "pair",
      name: "Спарринг, Юниоры, 14-15 лет, 6-4 гуп, до 52 кг",
      discipline: "sparring",
      mat: 1,
      athleteCount: 2,
      boutCount: 1,
      compatibleGroupIds: ["solo"],
      entrants: [
        { id: 2, name: "Двойнин Денис", participant: { Athlete: 2 } },
        { id: 3, name: "Тройнин Тимур", participant: { Athlete: 3 } },
      ],
    };

    const { rerender } = render(
      <GroupEditor
        summary={makeSummary([soloDiv, pairDiv], athletes)}
        saved={false}
        busy={false}
        onGroup={onGroup}
        onBracket={vi.fn()}
      />,
    );

    // Expand editor details
    fireEvent.click(screen.getByText("Правка групп и сеток"));

    // 8.3: Solo division offers 1-click merge with the best compatible group
    const mergeBtn = screen.getByRole("button", { name: /Объединить с «Спарринг, Юниоры, 14-15 лет/ });
    fireEvent.click(mergeBtn);
    expect(onGroup).toHaveBeenCalledWith({
      kind: "merge",
      source: "solo",
      target: "pair",
      override: false,
    });

    // Simulate updated summary after merge -> 11.1 dialog asks whether to update name
    const mergedDiv: SecretaryDivision = {
      ...pairDiv,
      athleteCount: 3,
      boutCount: 2,
      entrants: [
        ...pairDiv.entrants!,
        { id: 1, name: "Одинцов Олег", participant: { Athlete: 1 } },
      ],
    };
    rerender(
      <GroupEditor
        summary={makeSummary([mergedDiv], athletes)}
        saved={false}
        busy={false}
        onGroup={onGroup}
        onBracket={vi.fn()}
      />,
    );

    const dialog = screen.getByRole("dialog", { name: "Обновить название категории?" });
    expect(dialog.textContent).toContain("14-16 лет");
    fireEvent.click(within(dialog).getByRole("button", { name: "Обновить название" }));
    expect(onGroup).toHaveBeenLastCalledWith({
      kind: "rename",
      source: "pair",
      name: "Спарринг, Юниоры, 14-16 лет, 6 гуп - 2 гуп, 50-58 кг",
    });

    // 8.3: 2-entrant non-scored division displays direct-final badge
    rerender(
      <GroupEditor
        summary={makeSummary([pairDiv], athletes)}
        saved={false}
        busy={false}
        onGroup={onGroup}
        onBracket={vi.fn()}
      />,
    );
    expect(screen.getByText("2 участника · сразу финал")).toBeInTheDocument();
  });

  test("2.1 & 2.2: autoMatPlan refuses to reshuffle once bouts are active or finished", () => {
    const activeDiv: SecretaryDivision = {
      id: "d1",
      name: "Туль, Юниоры, 14-15 лет, 1 дан",
      discipline: "tul",
      mat: 1,
      athleteCount: 8,
      boutCount: 7,
      liveTiming: { onBoard: true, completedAt: [1000, null, null, null, null, null, null] },
    };
    const pendingDiv: SecretaryDivision = {
      id: "d2",
      name: "Спарринг, Юниоры, 14-15 лет, до 55 кг",
      discipline: "sparring",
      mat: 2,
      athleteCount: 6,
      boutCount: 5,
    };
    expect(
      autoMatPlan([activeDiv, pendingDiv], {
        mats: [1, 2],
        priority: [],
        firstMat: 1,
        tulFirst: true,
        dayPlan: defaultDayPlan,
      }),
    ).toBeNull();
  });
});
