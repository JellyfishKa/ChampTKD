import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { BracketCell, BracketView, DivisionRow, MatCommand, OperatorView } from "../../lib/view";
import { Bracket, EntrantCard } from "../Bracket";
import { DivisionList } from "../DivisionList";
import { AFTER_DIALOG_MS, OperatorPanels } from "../OperatorScreen";
import bracketJson from "../../fixtures/operator-bracket.json";
import finishedJson from "../../fixtures/operator-bracket-finished.json";
import runningJson from "../../fixtures/operator-running.json";
import teamJson from "../../fixtures/operator-team.json";

const withBracket = bracketJson as unknown as OperatorView;
const finished = finishedJson as unknown as OperatorView;
const running = runningJson as unknown as OperatorView;
const team = teamJson as unknown as OperatorView;

vi.mock("../../api", async (importActual) => {
  const actual = await importActual<typeof import("../../api")>();
  return { ...actual, logUiError: vi.fn() };
});

beforeAll(async () => {
  await initI18n("ru");
});

test("bracket_names_keep_the_given_name_and_details_disclose_the_coach_and_region", () => {
  const person = { name: "Иванов Александр Сергеевич", number: 1, team: false,
    club: "Север", region: "Томская область", coach: "Петров Иван Иванович" };
  const view = render(<EntrantCard side="Red" person={person} winner={null} />);
  expect(screen.getByText("Иванов Александр")).toBeInTheDocument();
  view.rerender(<EntrantCard side="Red" person={person} winner={null} full />);
  expect(screen.getByText("Иванов Александр Сергеевич")).toBeInTheDocument();
  expect(screen.getByText("Тренер · Петров Иван Иванович")).toBeInTheDocument();
  expect(screen.getByText("Томская область")).toBeInTheDocument();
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

/** A clock the click guard reads; `later()` moves it past the pause after a dialog. */
function fakeClock() {
  let now = 1_000_000;
  vi.spyOn(performance, "now").mockImplementation(() => now);
  return {
    later: (ms = AFTER_DIALOG_MS + 1) => {
      now += ms;
    },
  };
}

afterEach(() => {
  vi.restoreAllMocks();
});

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

test("the bracket is keyboard reachable without triggering bout shortcuts", () => {
  const send = renderPanels(running);
  const bracket = screen.getByRole("region", { name: "Сетка боёв" });
  expect(bracket.tabIndex).toBe(0);
  expect(bracket).toHaveAccessibleDescription(/стрелками/);
  bracket.focus();
  expect(bracket).toHaveFocus();
  expect(fireEvent.keyDown(bracket, { key: "ArrowRight" })).toBe(true);
  expect(fireEvent.keyDown(bracket, { key: "Enter" })).toBe(false);
  expect(fireEvent.keyDown(bracket, { key: " ", code: "Space" })).toBe(false);
  expect(send).not.toHaveBeenCalled();
});

test("click_on_ready_selects", () => {
  const send = renderPanels(withBracket);
  fireEvent.click(pairOf(4));
  expect(send).toHaveBeenCalledTimes(1);
  expect(send).toHaveBeenCalledWith({
    SelectBout: { division: 9, key: { Main: { round: 2, pair: 1 } }, confirmed: false },
  });
});

test("winner announcement is an explicit board action after confirmation", async () => {
  const send = vi.fn<(cmd: MatCommand) => Promise<void>>().mockResolvedValue();
  const { rerender } = render(<OperatorPanels view={withBracket} send={send} />);
  const show = "Показать победителя на табло";
  const hide = "Скрыть победителя с табло";
  expect(screen.queryByRole("button", { name: show })).not.toBeInTheDocument();
  rerender(<OperatorPanels view={{ ...withBracket, winnerDisplay: false }} send={send} />);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: show })));
  expect(send).toHaveBeenLastCalledWith({ SetWinnerDisplay: { visible: true } });
  rerender(<OperatorPanels view={{ ...withBracket, winnerDisplay: true }} send={send} />);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: hide })));
  expect(send).toHaveBeenLastCalledWith({ SetWinnerDisplay: { visible: false } });
  rerender(<OperatorPanels view={withBracket} send={send} />);
  expect(screen.queryByRole("button", { name: hide })).not.toBeInTheDocument();
  expect(send).toHaveBeenCalledTimes(2);
});

test("leaving_a_played_bout_asks_first", async () => {
  const send = vi
    .fn<(cmd: MatCommand) => Promise<void>>()
    .mockRejectedValueOnce({ kind: "NeedsConfirmation", message: "this needs the operator's confirmation" })
    .mockResolvedValue();
  renderPanels(withBracket, send);
  fireEvent.click(pairOf(4));
  const dialog = await screen.findByRole("dialog");
  expect(dialog).toHaveTextContent("Бой 3 ещё не закончен");
  // The first button stays on the bout: nothing more is sent.
  const clock = fakeClock();
  fireEvent.click(within(dialog).getByRole("button", { name: "Остаться на бою 3" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(send).toHaveBeenCalledTimes(1);

  clock.later();
  send.mockRejectedValueOnce({ kind: "NeedsConfirmation", message: "this needs the operator's confirmation" });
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
  const clock = fakeClock();
  const send = renderPanels(withBracket);
  fireEvent.click(pairOf(2));
  const reopen = within(screen.getByRole("dialog")).getByRole("button", { name: "Открыть для правки" });
  // It loses a result, as the undo does: red, not the main blue.
  expect(reopen).toHaveClass("op-button-danger");
  expect(reopen).not.toHaveClass("op-button-main");
  fireEvent.click(reopen);
  const confirm = within(screen.getByRole("dialog")).getByRole("button", { name: "Отменить результат и открыть бой" });
  fireEvent.click(confirm);
  expect(send).not.toHaveBeenCalled();
  clock.later();
  fireEvent.click(confirm);
  expect(send).toHaveBeenCalledWith({ ReopenBout: { key: { Main: { round: 3, pair: 2 } }, confirmed: true } });
});

test("leaving the correction confirmation keeps the saved winner", () => {
  const clock = fakeClock();
  const send = renderPanels(withBracket);
  fireEvent.click(pairOf(1));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Открыть для правки" }));
  const keep = within(screen.getByRole("dialog")).getByRole("button", { name: /Оставить прежний результат/ });
  expect(keep).toHaveFocus();
  fireEvent.click(keep);
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(send).not.toHaveBeenCalled();
  clock.later();
  fireEvent.click(pairOf(1));
  expect(screen.getByRole("dialog")).toHaveTextContent("Победил Небывалов Илья");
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
  const intoView = vi.fn();
  const proto = Element.prototype as Partial<Element>;
  proto.scrollIntoView = intoView;
  proto.scrollTo = function (this: Element) {
    scrolled.push(this);
  } as Element["scrollTo"];
  try {
    renderPanels(withBracket);
    // Only the bracket's own box scrolls, never the window.
    expect(scrolled).toEqual([screen.getByTestId("bracket")]);
    expect(intoView).not.toHaveBeenCalled();
  } finally {
    delete proto.scrollIntoView;
    delete proto.scrollTo;
  }
});

test("cells_show_surname_and_given_name_and_details_show_the_full_name", () => {
  renderPanels(withBracket);
  const cell = pairOf(1);
  expect(within(cell).getByText("Небывалов Илья")).toBeInTheDocument();
  expect(within(cell).queryByText("Небывалов И.")).toBeNull();
  fireEvent.click(cell);
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).getByText("Небывалов Илья")).toBeInTheDocument();
  expect(within(dialog).getByText("Выдумкин Арсений")).toBeInTheDocument();
});

test("a_team_keeps_its_whole_name_in_the_bracket", () => {
  renderPanels(team);
  expect(within(pairOf(1)).getByText("Южные огни")).toBeInTheDocument();
  expect(within(pairOf(1)).getByText("Северные ветры")).toBeInTheDocument();
});

test("cells_show_the_draw_number", () => {
  renderPanels(withBracket);
  const numbers = within(pairOf(1)).getAllByTestId("draw-number").map((n) => n.textContent);
  const cell = withBracket.selectedDivision!.bracket!.rounds[0][0];
  expect(cell.red!.number).not.toBeNull();
  expect(numbers).toEqual([String(cell.red!.number), String(cell.blue!.number)]);
});

test("a_double_click_acts_once", async () => {
  let finish = () => {};
  const send = vi.fn<(cmd: MatCommand) => Promise<void>>(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  renderPanels(withBracket, send);
  fireEvent.click(pairOf(4));
  fireEvent.click(pairOf(4));
  expect(send).toHaveBeenCalledTimes(1);
  // While the command is on its way, the ready bout cannot be clicked.
  expect(pairOf(4)).toBeDisabled();
  await act(async () => finish());
  expect(pairOf(4)).not.toBeDisabled();
});

test("a_click_right_after_a_dialog_closes_is_ignored", () => {
  const clock = fakeClock();
  const send = renderPanels(withBracket);
  fireEvent.click(pairOf(1));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Закрыть" }));
  // The second click of a double click lands on the bracket: nothing happens.
  fireEvent.click(pairOf(4));
  expect(send).not.toHaveBeenCalled();
  clock.later();
  fireEvent.click(pairOf(4));
  expect(send).toHaveBeenCalledTimes(1);
});

test("a_new_view_does_not_move_the_focus_in_a_dialog", () => {
  const send = vi.fn<(cmd: MatCommand) => Promise<void>>().mockResolvedValue();
  const { rerender } = render(<OperatorPanels view={withBracket} send={send} />);
  fireEvent.click(pairOf(1));
  const button = (name: string) => within(screen.getByRole("dialog")).getByRole("button", { name });
  expect(button("Закрыть")).toHaveFocus();
  // Tab goes to the second button.
  fireEvent.keyDown(window, { key: "Tab" });
  expect(button("Открыть для правки")).toHaveFocus();
  // The mat sends new views several times a second while a bout runs: the focus stays.
  for (let i = 0; i < 3; i++) rerender(<OperatorPanels view={structuredClone(withBracket)} send={send} />);
  expect(button("Открыть для правки")).toHaveFocus();
  // The bout's protocol is the last button.
  fireEvent.keyDown(window, { key: "Tab" });
  expect(button("Протокол боя")).toHaveFocus();
  // From the last button Tab comes back to the first: the focus stays inside the dialog.
  fireEvent.keyDown(window, { key: "Tab" });
  expect(button("Закрыть")).toHaveFocus();
  fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
  expect(button("Протокол боя")).toHaveFocus();
});

test("the_details_follow_the_view", () => {
  const send = vi.fn<(cmd: MatCommand) => Promise<void>>().mockResolvedValue();
  const { rerender } = render(<OperatorPanels view={withBracket} send={send} />);
  fireEvent.click(pairOf(1));
  expect(screen.getByRole("dialog")).toHaveTextContent("Победил Небывалов Илья");
  // The result is undone elsewhere: bout 1 is ready again, and its details close.
  const undone = structuredClone(withBracket);
  const cell = undone.selectedDivision!.bracket!.rounds[0][0];
  cell.state = "ready";
  cell.winner = null;
  rerender(<OperatorPanels view={undone} send={send} />);
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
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
          red: first ? { number: 2 * pair + 1, name: `Красный ${pair}`, club: "Горный край", team: false } : null,
          blue: first ? { number: 2 * pair + 2, name: `Синий ${pair}`, club: "Южный край", team: false } : null,
          winner: null,
          state: first ? "ready" : "waiting",
        };
      }),
    );
  }
  return { rounds, thirdPlace: null, places: [] };
}

/** The best of five renders of a bracket of `entrants`, after a first one warms up the modules. */
function renderTime(entrants: number): number {
  const bracket = bracketOf(entrants);
  render(<Bracket bracket={bracket} onSelect={() => {}} onOpen={() => {}} />).unmount();
  let took = Infinity;
  for (let i = 0; i < 5; i++) {
    const start = performance.now();
    const run = render(<Bracket bracket={bracket} onSelect={() => {}} onOpen={() => {}} />);
    took = Math.min(took, performance.now() - start);
    run.unmount();
  }
  return took;
}

test("sixty_four_entrants_render", () => {
  render(<Bracket bracket={bracketOf(64)} onSelect={() => {}} onOpen={() => {}} />);
  expect(screen.getAllByTestId("pair")).toHaveLength(63);
  expect(screen.getAllByTestId("round").map((r) => r.firstChild?.textContent)).toEqual([
    "1/32 финала",
    "1/16 финала",
    "1/8 финала",
    "Четвертьфинал",
    "Полуфинал",
    "Финал",
  ]);
});

test("a_bracket_renders_in_time_that_grows_with_its_pairs", () => {
  // Nine times the pairs: the time grows about as much, never as their square. A ratio is
  // steady on a busy machine, where a budget in milliseconds is not.
  const eight = renderTime(8);
  const sixtyFour = renderTime(64);
  expect(sixtyFour / eight).toBeLessThan(16);
});

// The absolute budget, on a quiet machine only: `PERF=1 npm test`.
test.runIf(process.env.PERF === "1")("sixty_four_entrants_render_within_the_budget", () => {
  expect(renderTime(64)).toBeLessThan(100);
});

test("division_list_shows_states", () => {
  const row = (over: Partial<DivisionRow>): DivisionRow => ({
    id: 1,
    label: "Спарринг, Мужчины, 14-15 лет",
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
    "Сетка ещё не готова",
    "Идут выступления",
    "Закончена, места определены",
  ]);
  const [first, second] = screen.getAllByTestId("division");
  expect(first).toHaveAttribute("aria-current", "true");
  expect(second).not.toHaveAttribute("aria-current");
  fireEvent.click(second);
  expect(picked.map((r) => r.id)).toEqual([2]);
  const completed = screen.getByText("Завершённые").closest("details")!;
  expect(completed).not.toHaveAttribute("open");
  expect(completed.querySelector("summary")).toHaveTextContent("1");
  fireEvent.click(completed.querySelector("summary")!);
  fireEvent.click(completed.querySelector("button")!);
  expect(picked.map((r) => r.id)).toEqual([2, 4]);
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
  // Only names, time and scores: no header line and no clubs.
  expect(within(board).queryByTestId("header")).toBeNull();
  expect(within(board).queryByText("Горный край")).toBeNull();
  expect(within(board).getByTestId("clock")).toHaveTextContent("2:00");
});

test("the_bracket_header_counts_entrants_and_bouts", () => {
  renderPanels(withBracket);
  expect(screen.getByTestId("bracket-title")).toHaveTextContent("Спарринг, Мужчины, 14-15 лет");
  expect(screen.getByTestId("bracket-sub")).toHaveTextContent("Участников: 6 · сыграно 2 из 6");
});

test("the_equipment_check_waits_for_the_bout_to_end", () => {
  const { unmount } = render(<OperatorPanels view={running} send={vi.fn()} />);
  expect(screen.queryByRole("link", { name: "Проверка оборудования" })).toBeNull();
  const off = screen.getByText("Проверка оборудования");
  expect(off).toHaveAttribute("aria-disabled", "true");
  expect(off).not.toHaveAttribute("href");
  expect(off).toHaveAttribute("title", "Проверка оборудования — между боями");
  unmount();
  render(<OperatorPanels view={withBracket} send={vi.fn()} />);
  expect(screen.getByRole("link", { name: "Проверка оборудования" })).toHaveAttribute("href", "#/equipment");
});
