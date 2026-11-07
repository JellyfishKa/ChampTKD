import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { getBoutProtocol } from "../../api";
import { initI18n } from "../../i18n";
import type { BracketView, CallSheetView, DivisionDetail, OperatorView, ProtocolView } from "../../lib/view";
import { BoutJournal } from "../../operator/BoutJournal";
import { OperatorPanels } from "../../operator/OperatorScreen";
import { shortName } from "../../operator/names";
import { CallSheetButton, CallSheetPaper } from "../CallSheet";
import { PrintBracketButton, PrintedBracket } from "../PrintBracket";
import withBracketJson from "../../fixtures/operator-bracket.json";
import sixteenJson from "../../fixtures/print/bracket-16.json";
import sheetJson from "../../fixtures/print/call-sheet.json";
import advancedJson from "../../fixtures/print/call-sheet-advanced.json";
import protocolJson from "../../fixtures/print/protocol.json";
import damagedJson from "../../fixtures/print/protocol-damaged.json";
import missingJson from "../../fixtures/print/protocol-missing.json";

const sixteen = (sixteenJson as unknown as DivisionDetail).bracket as BracketView;
const sheet = sheetJson as unknown as CallSheetView;
const advanced = advancedJson as unknown as CallSheetView;
const protocol = protocolJson as unknown as ProtocolView;
const damaged = damagedJson as unknown as ProtocolView;
const missing = missingJson as unknown as ProtocolView;

vi.mock("../../api", async (importActual) => {
  const actual = await importActual<typeof import("../../api")>();
  return { ...actual, logUiError: vi.fn(), getBoutProtocol: vi.fn() };
});

beforeAll(async () => {
  await initI18n("ru");
});

afterEach(() => {
  vi.restoreAllMocks();
});

/** `window.print` is not in jsdom: it is counted, and the print dialog "closes" at once. */
function spyOnPrint() {
  return vi.spyOn(window, "print").mockImplementation(() => {});
}

test("print_keeps_red_on_top", () => {
  render(<PrintedBracket title="Категория" bracket={sixteen} printedAt="12:20" />);
  // Four rounds for sixteen entrants: eight, four, two pairs and the final.
  const rounds = screen.getAllByTestId("print-round");
  expect(rounds.map((r) => within(r).getAllByTestId("print-pair").length)).toEqual([8, 4, 2, 1]);
  const pairs = screen.getAllByTestId("print-pair");
  for (const pair of pairs) {
    const sides = within(pair)
      .getAllByTestId("print-entrant")
      .map((e) => e.getAttribute("data-side"));
    expect(sides).toEqual(["Red", "Blue"]);
  }
  // Red of the first pair is the upper entrant of the bracket's cell.
  const first = sixteen.rounds[0][0];
  const upper = within(pairs[0]).getAllByTestId("print-entrant")[0];
  expect(upper).toHaveTextContent(shortName(first.red!.name));
  expect(upper).toHaveTextContent(String(first.red!.number));
});

test("a_printed_name_is_whole_and_wraps", () => {
  render(<PrintedBracket title="Категория" bracket={sixteen} printedAt="12:20" />);
  // The longest name of the draw is on the paper with every word, its full name in the title.
  const long = "Воображаев Семён-Иван";
  const name = screen
    .getAllByTitle(long)
    .find((e) => e.classList.contains("pr-name"))!;
  expect(name).toHaveTextContent(shortName(long));
  expect(name.textContent).toBe("Воображаев С.-И.");
  // No rule of the sheet cuts a name.
  const css = readFileSync(join(__dirname, "..", "print.css"), "utf8");
  expect(css).not.toMatch(/text-overflow|ellipsis|line-clamp/);
  expect(css).toMatch(/\.pr-name\s*\{[^}]*overflow-wrap:\s*anywhere/);
});

test("the_printed_page_shows_only_the_sheet", () => {
  const css = readFileSync(join(__dirname, "..", "print.css"), "utf8");
  expect(css).toMatch(/@media print\s*\{[^@]*body > \*:not\(\.pr-sheet\)\s*\{[^}]*display:\s*none/);
  expect(css).toMatch(/\.pr-sheet\s*\{\s*display:\s*none/);
  expect(css).toMatch(/size:\s*A4 landscape/);
});

test("the_print_button_prints_the_bracket_once_and_clears_the_sheet", () => {
  const print = spyOnPrint();
  render(<PrintBracketButton label="Мужчины, до 64 кг" bracket={sixteen} />);
  expect(screen.queryByTestId("print-sheet")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Напечатать сетку" }));
  expect(print).toHaveBeenCalledTimes(1);
  const sheetEl = screen.getByTestId("print-sheet");
  expect(sheetEl).toHaveTextContent("Мужчины, до 64 кг");
  expect(within(sheetEl).getAllByTestId("print-pair")).toHaveLength(15);
  // A new render while the print dialog is open prints nothing more.
  fireEvent.keyDown(window, { key: "a" });
  expect(print).toHaveBeenCalledTimes(1);
  act(() => {
    window.dispatchEvent(new Event("afterprint"));
  });
  expect(screen.queryByTestId("print-sheet")).toBeNull();
});

test("the_bye_pair_of_a_printed_bracket_has_no_waiting_text", () => {
  const withBye = structuredClone(sixteen);
  const cell = withBye.rounds[0][0];
  cell.state = "bye";
  cell.blue = null;
  render(<PrintedBracket title="Категория" bracket={withBye} printedAt="12:20" />);
  const pair = screen.getAllByTestId("print-pair")[0];
  expect(pair).toHaveTextContent("Без боя");
  const blue = within(pair).getAllByTestId("print-entrant")[1];
  expect(blue.textContent).toBe("С");
});

// ---- the call sheet ----

test("call_sheet_paper_lists_the_pairs_in_order_with_blank_columns_for_the_judges", () => {
  render(<CallSheetPaper sheet={sheet} printedAt="12:20" />);
  expect(screen.getByTestId("call-sheet-paper")).toHaveTextContent("До Янг № 3: судьи при участниках");
  expect(screen.getByTestId("call-sheet-paper")).toHaveTextContent("Напечатано в 12:20");
  for (const head of ["Бой", "Круг", "Красный", "Синий", "Цвет, экип.", "На месте", "Победил", "Пометки"]) {
    expect(screen.getByText(head)).toBeInTheDocument();
  }
  expect(screen.getAllByTestId("call-band")).toHaveLength(1);
  expect(screen.getAllByTestId("call-no").map((c) => c.textContent)).toEqual(["1", "2", "", "", "", ""]);
  // Pairs not yet complete say where their places come from.
  const reds = screen.getAllByTestId("call-red").map((c) => c.textContent);
  expect(reds[2]).toBe("победитель боя 1");
  expect(screen.getAllByTestId("call-blue")[4]).toHaveTextContent("ждёт пары");
  // The first pair: red above blue in the row, the red entrant before the blue one.
  const red = screen.getAllByTestId("call-red")[0];
  const blue = screen.getAllByTestId("call-blue")[0];
  expect(red).toHaveTextContent("Небывалов И.");
  expect(red.compareDocumentPosition(blue) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.getByTestId("call-tail")).toHaveTextContent("Это все пары в очереди ковра.");
});

test("call_sheet_names_who_advanced", () => {
  render(<CallSheetPaper sheet={advanced} printedAt="12:20" />);
  // Bout 1 is played: its winner stands in the semifinal, with the bout he came from.
  const reds = screen.getAllByTestId("call-red");
  expect(reds[1]).toHaveTextContent("Небывалов И.");
  expect(reds[1]).toHaveTextContent("победитель боя 1");
  expect(screen.getAllByTestId("call-no").map((c) => c.textContent)).toEqual(["2", "3", "", "", ""]);
});

test("the_call_sheet_says_what_is_left_off_by_its_limit", () => {
  render(<CallSheetPaper sheet={{ ...sheet, more: 4 }} printedAt="12:20" />);
  expect(screen.getByTestId("call-tail")).toHaveTextContent("Ещё пар в очереди: 4.");
  cleanup();
  render(<CallSheetPaper sheet={{ ...sheet, categories: [], more: 0 }} printedAt="12:20" />);
  expect(screen.getByTestId("call-tail")).toHaveTextContent("В очереди ковра пар нет.");
});

test("the_call_sheet_button_opens_the_sheet_asks_for_the_count_and_prints", async () => {
  const print = spyOnPrint();
  const load = vi.fn<(limit: number | null) => Promise<CallSheetView>>().mockResolvedValue(sheet);
  render(<CallSheetButton load={load} />);
  expect(load).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Лист вызова" }));
  const dialog = screen.getByRole("dialog");
  await waitFor(() => expect(within(dialog).getByTestId("call-sheet-paper")).toBeInTheDocument());
  expect(load).toHaveBeenLastCalledWith(10);
  fireEvent.change(within(dialog).getByRole("combobox"), { target: { value: "all" } });
  await waitFor(() => expect(load).toHaveBeenLastCalledWith(null));
  fireEvent.change(within(dialog).getByRole("combobox"), { target: { value: "20" } });
  await waitFor(() => expect(load).toHaveBeenLastCalledWith(20));
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Печать" })).toBeEnabled());
  fireEvent.click(within(dialog).getByRole("button", { name: "Печать" }));
  expect(print).toHaveBeenCalledTimes(1);
  // The printed copy is the same sheet, on its own.
  expect(within(screen.getByTestId("print-sheet")).getByTestId("call-sheet-paper")).toBeInTheDocument();
  act(() => {
    window.dispatchEvent(new Event("afterprint"));
  });
  expect(screen.queryByTestId("print-sheet")).toBeNull();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("a_call_sheet_that_cannot_be_made_says_so", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  render(<CallSheetButton load={() => Promise.reject(new Error("store"))} />);
  fireEvent.click(screen.getByRole("button", { name: "Лист вызова" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Лист не получился");
  expect(screen.getByRole("button", { name: "Печать" })).toBeDisabled();
});

// ---- the bout's journal ----

function renderJournal(view: ProtocolView) {
  const load = vi.fn().mockResolvedValue(view);
  const onClose = vi.fn();
  render(<BoutJournal division={view.division} boutKey={view.key} onClose={onClose} load={load} />);
  return { load, onClose };
}

test("protocol_shows_who_when_how_much", async () => {
  const { load } = renderJournal(protocol);
  const lines = await screen.findAllByTestId("protocol-line");
  expect(load).toHaveBeenCalledWith(protocol.division, protocol.key);
  expect(screen.getByTestId("protocol-paper")).toHaveTextContent(
    `Судейство: ${protocol.red!.name} – ${protocol.blue!.name}`,
  );
  const points = lines.filter((l) => /очки/.test(l.textContent ?? ""));
  // Who, how much, and the score after it; the board's clock and the period are in the row.
  expect(points[0]).toHaveTextContent("Красный, судья 1");
  expect(points[0]).toHaveTextContent("очки 0 → 3 (+3)");
  expect(points[0]).toHaveTextContent("1:50");
  expect(points[0]).toHaveTextContent("3 : 0");
  expect(points[1]).toHaveTextContent("Синий, судья 2");
  expect(points[1]).toHaveTextContent("очки 0 → 2 (+2)");
  expect(points[1]).toHaveTextContent("3 : 2");
  // When: a time of day with seconds.
  expect(points[0].querySelector("td")!.textContent).toMatch(/^\d\d:\d\d:\d\d$/);
  expect(screen.getByTestId("protocol-outcome")).toHaveTextContent(
    `Победитель по записи оператора: ${protocol.red!.name}, по голосам судей.`,
  );
  expect(screen.queryByTestId("protocol-status")).toBeNull();
});

test("the_protocol_of_a_damaged_journal_says_so", async () => {
  renderJournal(damaged);
  const status = await screen.findByTestId("protocol-status");
  expect(status).toHaveTextContent("Журнал боя повреждён");
  expect(status).toHaveTextContent("3 записей");
  expect(screen.getByTestId("protocol-outcome")).toHaveTextContent("Результат не подтверждён.");
});

test("the_protocol_of_a_bout_with_no_journal_says_so_and_has_no_table", async () => {
  renderJournal(missing);
  expect(await screen.findByTestId("protocol-status")).toHaveTextContent("Журнала этого боя нет");
  expect(screen.queryByRole("table")).toBeNull();
});

test("a_tul_tie_break_is_printed_with_one_numbering", async () => {
  const tul: ProtocolView = {
    ...protocol,
    mode: "Tul",
    lines: [1, 2, 3].map((attempt) => ({
      seq: attempt,
      at: 1_762_300_000_000 + attempt,
      time: null,
      period: { kind: "attempt", attempt, stage: attempt === 1 ? 2 : null },
      change: { kind: "points", side: "Red", judge: 1, from: 100, to: 98 },
      redTotal: 98,
      blueTotal: 100,
    })),
  };
  renderJournal(tul);
  const lines = await screen.findAllByTestId("protocol-line");
  expect(lines[0]).toHaveTextContent("тулы встречи, 2-й тул");
  expect(lines[1]).toHaveTextContent("доп. тул 1");
  expect(lines[2]).toHaveTextContent("доп. тул 2");
  // Tenths of a point.
  expect(lines[0]).toHaveTextContent("очки 10.0 → 9.8 (\u22120.2)");
});

test("the_journal_prints_the_protocol_and_closes", async () => {
  const print = spyOnPrint();
  const { onClose } = renderJournal(protocol);
  await screen.findAllByTestId("protocol-line");
  fireEvent.click(screen.getByRole("button", { name: "Печать" }));
  expect(print).toHaveBeenCalledTimes(1);
  expect(within(screen.getByTestId("print-sheet")).getByTestId("protocol-paper")).toBeInTheDocument();
  act(() => {
    window.dispatchEvent(new Event("afterprint"));
  });
  fireEvent.click(screen.getByRole("button", { name: "Закрыть" }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

// ---- the operator screen: the way to the printouts ----

test("the_operator_screen_offers_the_call_sheet_the_bracket_and_the_protocol_of_a_played_bout", async () => {
  vi.mocked(getBoutProtocol).mockResolvedValue(protocol);
  const view = withBracketJson as unknown as OperatorView;
  render(<OperatorPanels view={view} send={vi.fn().mockResolvedValue(undefined)} />);
  expect(screen.getByRole("button", { name: "Лист вызова" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Напечатать сетку" })).toBeInTheDocument();
  // A played bout opens its details; the protocol is read from the journal of that bout.
  const played = screen.getAllByTestId("pair").find((p) => p.getAttribute("data-state") === "played")!;
  fireEvent.click(played);
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Протокол боя" }));
  expect(await screen.findAllByTestId("protocol-line")).not.toHaveLength(0);
  const key = view.selectedDivision!.bracket!.rounds.flat().find((c) => c.state === "played")!.key;
  expect(getBoutProtocol).toHaveBeenCalledWith(view.selectedDivision!.id, key);
  // Closing the protocol goes back to the details of the bout.
  fireEvent.click(screen.getByRole("button", { name: "Закрыть" }));
  expect(screen.getByRole("dialog")).toHaveTextContent("Победил");
});
