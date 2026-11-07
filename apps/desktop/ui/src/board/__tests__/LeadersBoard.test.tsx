import { render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { LeadersBoard, type LeadersView } from "../LeadersBoard";
import leadersJson from "../../fixtures/board-leaders.json";

const leaders = leadersJson as unknown as LeadersView;

beforeAll(async () => {
  await initI18n("ru");
});

function rows(container: HTMLElement): string[][] {
  return [...container.querySelectorAll("[data-row]")].map((row) =>
    ["rank", "name", "strikes", "total"].map(
      (f) => row.querySelector(`[data-field="${f}"]`)?.textContent ?? "",
    ),
  );
}

test("leaders_are_sorted_and_update", () => {
  const { container, rerender } = render(<LeadersBoard view={leaders} />);
  expect(screen.getByText("До Янг № 3")).toBeInTheDocument();
  expect(rows(container)).toEqual([
    ["1", "Выдумкин Арсений", "2 из 3", "255"],
    ["2", "Примеров Глеб", "1 из 3", "140"],
    ["", "Сочинёнов Тимур", "0 из 3", "0"],
    ["", "Небывалов Илья", "0 из 3", "0"],
  ]);
  expect(screen.getByText("Южный край")).toBeInTheDocument();

  // The next strike puts the second entrant ahead: the board follows the view's order.
  const [first, second, ...rest] = leaders.rows;
  rerender(
    <LeadersBoard
      view={{
        ...leaders,
        rows: [
          { ...second, rank: 1, total: 300, strikesDone: 2 },
          { ...first, rank: 2 },
          ...rest,
        ],
      }}
    />,
  );
  expect(rows(container).map((r) => r[1])).toEqual([
    "Примеров Глеб",
    "Выдумкин Арсений",
    "Сочинёнов Тимур",
    "Небывалов Илья",
  ]);
  expect(rows(container)[0]).toEqual(["1", "Примеров Глеб", "2 из 3", "300"]);
});

test("a leader's state is said in words", () => {
  const [a, b, c, d] = leaders.rows;
  render(
    <LeadersBoard
      view={{
        ...leaders,
        rows: [
          { ...a, inReround: true },
          { ...b, eliminated: true, finished: true },
          { ...c, withdrawn: true },
          d,
        ],
      }}
    />,
  );
  expect(screen.getByText("ПЕРЕБИВКА")).toBeInTheDocument();
  expect(screen.getByText("ВЫБЫЛ")).toBeInTheDocument();
  expect(screen.getByText("СНЯТ")).toBeInTheDocument();
});
