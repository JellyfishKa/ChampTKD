import { act, render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { LeadersBoard, WHO_PX, layoutWho, type LeadersView } from "../LeadersBoard";
import { twoLines } from "../fitFont";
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

test("a long name and club never hide the state, which has its own column", () => {
  const [a, ...rest] = leaders.rows;
  const long = {
    ...a,
    name: "Константинопольский Максимилиан",
    club: "Северо-Западный федеральный округ",
    eliminated: true,
    finished: true,
  };
  const { container } = render(<LeadersBoard view={{ ...leaders, rows: [long, ...rest] }} />);
  const row = container.querySelector("[data-row]")!;
  expect(row.querySelector('[data-field="state"]')).toHaveTextContent("ВЫБЫЛ");
  expect(row.querySelector('[data-field="name"]')).toHaveTextContent("Константинопольский Максимилиан");
  // No room for the club in this row: it is dropped; a short row keeps its club.
  expect(row.querySelector('[data-field="club"]')).toBeNull();
  expect(screen.getByText("Южный край")).toBeInTheDocument();
});

describe("more rows than a page", () => {
  const many: LeadersView = {
    ...leaders,
    rows: Array.from({ length: 12 }, (_, i) => ({
      ...leaders.rows[i % 4],
      name: `N${i + 1}`,
      rank: i + 1,
      total: 300 - i,
    })),
  };

  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  test("eight rows a page, cycling slowly with the page shown", () => {
    const { container } = render(<LeadersBoard view={many} />);
    expect(rows(container).map((r) => r[1])).toEqual(["N1", "N2", "N3", "N4", "N5", "N6", "N7", "N8"]);
    expect(container.querySelector("[data-pages]")).toHaveTextContent("1/2");
    act(() => vi.advanceTimersByTime(7999));
    expect(container.querySelector("[data-pages]")).toHaveTextContent("1/2");
    act(() => vi.advanceTimersByTime(1));
    expect(rows(container).map((r) => r[1])).toEqual(["N9", "N10", "N11", "N12"]);
    expect(container.querySelector("[data-pages]")).toHaveTextContent("2/2");
    act(() => vi.advanceTimersByTime(8000));
    expect(container.querySelector("[data-pages]")).toHaveTextContent("1/2");
  });

  test("the page change fades only with animations on", () => {
    const { container, rerender } = render(<LeadersBoard view={many} />);
    expect(container.querySelector(".sb-page-fade")).not.toBeNull();
    rerender(<LeadersBoard view={many} animations={false} />);
    expect(container.querySelector(".sb-page-fade")).toBeNull();
  });

  test("one page shows no page number", () => {
    const { container } = render(<LeadersBoard view={leaders} />);
    expect(container.querySelector("[data-pages]")).toBeNull();
  });
});

// Widths as a bold and a regular face give them: 0.62 and 0.52 em a character.
const bold = (t: string, px: number) => t.length * 0.62 * px;
const regular = (t: string, px: number) => t.length * 0.52 * px;

test("a long leader's name takes two lines in its column, nothing overflows, the club is dropped", () => {
  const name = "Константинопольский Максимилиан";
  // One line at 28 px would not fit: 31 characters are 538 px, the column is WHO_PX.
  expect(bold(name, 28)).toBeGreaterThan(WHO_PX);
  const who = layoutWho(name, "Южный край", bold, regular);
  expect(who.name).toEqual({ px: 28, lines: 2 });
  expect(who.club).toBe(false);
  const lines = twoLines(name, who.name.px, WHO_PX, bold)!;
  expect(lines.join(" ")).toBe(name);
  for (const line of lines) expect(bold(line, who.name.px)).toBeLessThanOrEqual(WHO_PX);

  const { container } = render(
    <LeadersBoard
      view={{ ...leaders, rows: [{ ...leaders.rows[0], name, eliminated: true }, ...leaders.rows.slice(1)] }}
      measure={{ bold, regular }}
    />,
  );
  const row = container.querySelector("[data-row]")!;
  const shown = row.querySelector<HTMLElement>('[data-field="name"]')!;
  expect(shown).toHaveClass("sb-leaders-name-wrap");
  expect(shown.style.fontSize).toBe("calc(28 * var(--sb-u))");
  expect(row.querySelector('[data-field="club"]')).toBeNull();
  expect(row.querySelector('[data-field="state"]')).toHaveTextContent("ВЫБЫЛ");
});

test("a short name keeps its club beside it only when both fit", () => {
  expect(layoutWho("Примеров Глеб", "Южный край", bold, regular)).toEqual({ name: { px: 38, lines: 1 }, club: true });
  const who = layoutWho("Примеров Глеб", "Северо-Западный федеральный округ", bold, regular);
  expect(who.name.lines).toBe(1);
  expect(who.club).toBe(false);
});
