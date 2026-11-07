import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { BracketCell, BracketView, DivisionRow, MatCommand, OperatorView } from "../../lib/view";
import { Bracket } from "../Bracket";
import { DivisionList } from "../DivisionList";
import { OperatorPanels } from "../OperatorScreen";
import bracketJson from "../../fixtures/operator-bracket.json";
import finishedJson from "../../fixtures/operator-bracket-finished.json";
import runningJson from "../../fixtures/operator-running.json";

const withBracket = bracketJson as unknown as OperatorView;
const finished = finishedJson as unknown as OperatorView;
const running = runningJson as unknown as OperatorView;

vi.mock("../../api", async (importActual) => {
  const actual = await importActual<typeof import("../../api")>();
  return { ...actual, logUiError: vi.fn() };
});

beforeAll(async () => {
  await initI18n("ru");
});

const before = (a: Node, b: Node) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;

/** The pair whose label starts with «Бой n ·», or the byes. */
function pairOf(n: number): HTMLElement {
  const found = screen.getAllByTestId("pair").find((p) => p.textContent?.startsWith(`Бой ${n} ·`));
  if (!found) throw new Error(`no pair of bout ${n}`);
  return found;
}

function renderPanels(view: OperatorView, send = vi.fn<(cmd: MatCommand) => Promise<void>>().mockResolvedValue()) {
  render(<OperatorPanels view={view} send={send} />);
  return send;
}

test("red_is_on_top_of_every_pair", () => {
  render(<Bracket bracket={finished.selectedDivision!.bracket!} onSelect={() => {}} onOpen={() => {}} />);
  const pairs = screen.getAllByTestId("pair");
  // Four first-round places, two semifinals, the final and the bout for third place.
  expect(pairs).toHaveLength(8);
  for (const pair of pairs) {
    const sides = [...pair.querySelectorAll("[data-side]")].map((e) => e.getAttribute("data-side"));
    expect(sides).toEqual(["Red", "Blue"]);
  }
  // In the final, the red fighter's name comes first.
  const final = pairOf(5);
  expect(before(within(final).getByText("Небывалов Илья"), within(final).getByText("Задумкина Вера"))).toBe(true);
});

test("click_on_ready_selects", () => {
  const send = renderPanels(withBracket);
  fireEvent.click(pairOf(4));
  expect(send).toHaveBeenCalledTimes(1);
  expect(send).toHaveBeenCalledWith({
    SelectBout: { division: 9, key: { Main: { round: 2, pair: 1 } }, confirmed: false },
  });
});

test("leaving_a_played_bout_asks_first", async () => {
  const send = vi
    .fn<(cmd: MatCommand) => Promise<void>>()
    .mockRejectedValueOnce("this needs the operator's confirmation")
    .mockResolvedValue();
  renderPanels(withBracket, send);
  fireEvent.click(pairOf(4));
  const dialog = await screen.findByRole("dialog");
  expect(dialog).toHaveTextContent("Бой 3 ещё не закончен");
  // The first button stays on the bout: nothing more is sent.
  fireEvent.click(within(dialog).getByRole("button", { name: "Остаться на бою 3" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(send).toHaveBeenCalledTimes(1);

  send.mockRejectedValueOnce("this needs the operator's confirmation");
  fireEvent.click(pairOf(4));
  fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Уйти с боя" }));
  expect(send).toHaveBeenLastCalledWith({
    SelectBout: { division: 9, key: { Main: { round: 2, pair: 1 } }, confirmed: true },
  });
});

test("a_refused_selection_says_so", async () => {
  const send = vi.fn<(cmd: MatCommand) => Promise<void>>().mockRejectedValue("the store could not be read");
  renderPanels(withBracket, send);
  fireEvent.click(pairOf(4));
  expect(await screen.findByRole("alert")).toHaveTextContent("Не получилось");
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

test("click_on_waiting_does_nothing", () => {
  const send = renderPanels(withBracket);
  const final = screen.getAllByTestId("pair").find((p) => p.getAttribute("data-state") === "waiting")!;
  expect(final.tagName).not.toBe("BUTTON");
  expect(final).toHaveTextContent("Ждёт пары");
  // The final waits for the winners of bouts 3 and 4.
  expect(final).toHaveTextContent("боя 3");
  expect(final).toHaveTextContent("боя 4");
  fireEvent.click(final);
  expect(send).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

test("bye_has_no_cell_action", () => {
  const send = renderPanels(withBracket);
  const byes = screen.getAllByTestId("pair").filter((p) => p.getAttribute("data-state") === "bye");
  expect(byes).toHaveLength(2);
  for (const bye of byes) {
    expect(bye.tagName).not.toBe("BUTTON");
    expect(within(bye).queryByRole("button")).toBeNull();
    expect(bye).toHaveTextContent("Без боя");
    fireEvent.click(bye);
  }
  expect(send).not.toHaveBeenCalled();
});

test("played_opens_details", () => {
  const send = renderPanels(withBracket);
  fireEvent.click(pairOf(1));
  const dialog = screen.getByRole("dialog");
  expect(dialog).toHaveTextContent("Бой 1");
  expect(dialog).toHaveTextContent("Четвертьфинал");
  expect(dialog).toHaveTextContent("Победил Небывалов Илья");
  const red = within(dialog).getByText("Небывалов Илья", { selector: ".op-entrant-name" });
  expect(before(red, within(dialog).getByText("Выдумкин Арсений"))).toBe(true);
  expect(send).not.toHaveBeenCalled();
  fireEvent.click(within(dialog).getByRole("button", { name: "Закрыть" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

test("a_played_bout_reopens_from_its_details", () => {
  const send = renderPanels(withBracket);
  fireEvent.click(pairOf(2));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Открыть для правки" }));
  expect(send).toHaveBeenCalledWith({ ReopenBout: { key: { Main: { round: 3, pair: 2 } }, confirmed: true } });
});

test("a_played_bout_is_not_reopened_while_a_bout_runs", () => {
  // The finished bracket, with a bout running on the board.
  renderPanels({ ...finished, bout: running.bout });
  fireEvent.click(pairOf(1));
  const dialog = screen.getByRole("dialog");
  expect(dialog).toHaveTextContent("между боями");
  expect(within(dialog).queryByRole("button", { name: "Открыть для правки" })).toBeNull();
});

test("selected_and_on_board_are_marked", () => {
  renderPanels(withBracket);
  const selected = pairOf(3);
  expect(selected).toHaveAttribute("data-state", "selected");
  expect(selected).toHaveTextContent("Бой 3 · выбран");
  expect(selected).toHaveAttribute("data-current", "true");
  expect(selected.tagName).not.toBe("BUTTON");
  expect(pairOf(4)).toHaveTextContent("Бой 4 · готов");
  expect(pairOf(4)).not.toHaveAttribute("data-current");

  cleanup();
  renderPanels(running);
  const onBoard = pairOf(1);
  expect(onBoard).toHaveAttribute("data-state", "onBoard");
  expect(onBoard).toHaveTextContent("Бой 1 · на табло");
  expect(onBoard).toHaveAttribute("data-current", "true");
});

test("the_current_bout_is_scrolled_into_view", () => {
  const scrolled: Element[] = [];
  const original = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = function (this: Element) {
    scrolled.push(this);
  };
  try {
    renderPanels(withBracket);
    expect(scrolled).toEqual([pairOf(3)]);
  } finally {
    Element.prototype.scrollIntoView = original;
  }
});

test("places_are_roman_numerals", () => {
  renderPanels(finished);
  const places = screen.getAllByTestId("place").map((p) => p.textContent);
  expect(places).toEqual(["IНебывалов ИльяГорный край", "IIЗадумкина ВераСеверная обл.", "IIIОбразцова НинаЮжный край"]);
});

/** A full bracket of `entrants` (a power of two), every bout waiting but the first round's. */
function bracketOf(entrants: number): BracketView {
  const rounds: BracketCell[][] = [];
  let number = 1;
  for (let pairs = entrants / 2, round = Math.log2(entrants); pairs >= 1; pairs /= 2, round -= 1) {
    rounds.push(
      Array.from({ length: pairs }, (_, pair): BracketCell => {
        const first = pairs === entrants / 2;
        return {
          key: { Main: { round, pair } },
          number: number++,
          position: null,
          red: first ? { name: `Красный ${pair}`, club: "Горный край" } : null,
          blue: first ? { name: `Синий ${pair}`, club: "Южный край" } : null,
          winner: null,
          state: first ? "ready" : "waiting",
        };
      }),
    );
  }
  return { rounds, thirdPlace: null, places: [] };
}

test("sixty_four_entrants_render", () => {
  const bracket = bracketOf(64);
  // A first render warms up the modules; the second is measured.
  const warm = render(<Bracket bracket={bracket} onSelect={() => {}} onOpen={() => {}} />);
  warm.unmount();
  const start = performance.now();
  render(<Bracket bracket={bracket} onSelect={() => {}} onOpen={() => {}} />);
  const took = performance.now() - start;
  expect(screen.getAllByTestId("pair")).toHaveLength(63);
  expect(screen.getAllByTestId("round").map((r) => r.firstChild?.textContent)).toEqual([
    "1/32 финала",
    "1/16 финала",
    "1/8 финала",
    "Четвертьфинал",
    "Полуфинал",
    "Финал",
  ]);
  expect(took).toBeLessThan(100);
});

test("division_list_shows_states", () => {
  const row = (over: Partial<DivisionRow>): DivisionRow => ({
    id: 1,
    label: "Мужчины, 14-15 лет, Спарринг",
    state: "Drawn",
    played: 0,
    bouts: 7,
    scored: false,
    selected: false,
    onBoard: false,
    ...over,
  });
  const rows = [
    row({ id: 1, state: "Running", played: 3, onBoard: true, selected: true }),
    row({ id: 2, state: "Running", played: 2 }),
    row({ id: 3 }),
    row({ id: 4, state: "Finished", played: 7 }),
    row({ id: 5, state: "Draft" }),
    row({ id: 6, scored: true, state: "Running", bouts: 0 }),
  ];
  const picked: DivisionRow[] = [];
  render(<DivisionList rows={rows} onPick={(r) => picked.push(r)} />);
  expect(screen.getAllByTestId("division-state").map((s) => s.textContent)).toEqual([
    "На табло, сыграно 3 из 7",
    "Сыграно 2 из 7",
    "Ждёт, боёв: 7",
    "Закончена, места определены",
    "Сетка ещё не готова",
    "Идут выступления",
  ]);
  const [first, second] = screen.getAllByTestId("division");
  expect(first).toHaveAttribute("aria-current", "true");
  expect(second).not.toHaveAttribute("aria-current");
  fireEvent.click(second);
  expect(picked.map((r) => r.id)).toEqual([2]);
});

test("picking_another_division_selects_it", () => {
  const view: OperatorView = {
    ...withBracket,
    divisions: [
      ...withBracket.divisions,
      { ...withBracket.divisions[0], id: 10, label: "Женщины, 14-15 лет, Спарринг", selected: false },
    ],
  };
  const send = renderPanels(view);
  const [current, other] = screen.getAllByTestId("division");
  fireEvent.click(current);
  expect(send).not.toHaveBeenCalled();
  fireEvent.click(other);
  expect(send).toHaveBeenCalledWith({ SelectDivision: { division: 10, confirmed: false } });
});

test("the_small_board_has_red_on_the_left", () => {
  renderPanels(withBracket);
  const board = screen.getByTestId("mini-board");
  const [left, right] = within(board).getAllByTestId("cells");
  expect(left).toHaveAttribute("data-side", "Red");
  expect(right).toHaveAttribute("data-side", "Blue");
  // Small board: red «Небывалов Илья» before blue «Образцова Нина».
  expect(
    before(within(board).getByText("Небывалов Илья"), within(board).getByText("Образцова Нина")),
  ).toBe(true);
});

test("the_bracket_header_counts_entrants_and_bouts", () => {
  renderPanels(withBracket);
  expect(screen.getByTestId("bracket-title")).toHaveTextContent("Мужчины, 14-15 лет, Спарринг");
  expect(screen.getByTestId("bracket-sub")).toHaveTextContent("Участников: 6 · сыграно 2 из 6");
});
