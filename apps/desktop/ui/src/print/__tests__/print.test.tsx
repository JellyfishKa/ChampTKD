import { readFileSync } from "node:fs";
import { join } from "node:path";
import { useState } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { getBoutProtocol, getMatReportOfficials } from "../../api";
import { initI18n } from "../../i18n";
import type { BracketView, CallSheetView, DivisionDetail, OperatorView, ProtocolView } from "../../lib/view";
import { BoutJournal } from "../../operator/BoutJournal";
import { OperatorPanels } from "../../operator/OperatorScreen";
import { bracketName } from "../../operator/names";
import { CallSheetButton, CallSheetPaper } from "../CallSheet";
import { PrintBracketButton, PrintedBracket } from "../PrintBracket";
import { PowerPrintButton } from "../PowerPrint";
import withBracketJson from "../../fixtures/operator-bracket.json";
import sixteenJson from "../../fixtures/print/bracket-16.json";
import sixteenJson32 from "../../fixtures/print/bracket-32.json";
import sixteenJson64 from "../../fixtures/print/bracket-64.json";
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
const officials = { chiefJudge: "Главный Судья Тестович", chiefSecretary: "Главный Секретарь Тестович" };

vi.mock("../../api", async (importActual) => {
  const actual = await importActual<typeof import("../../api")>();
  return { ...actual, logUiError: vi.fn(), getBoutProtocol: vi.fn(), getMatReportOfficials: vi.fn() };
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

test("a power sheet prints the performance queue and a separate tie-break", async () => {
  const print = spyOnPrint();
  vi.mocked(getMatReportOfficials).mockResolvedValue(officials);
  const strikeLabels = [{ number: 1, name: null }];
  const athlete = { entrant: 7, name: "Спортсмен", withdrawn: false, strikes: [null] };
  render(<PowerPrintButton label="10303" scored={{
    powerMeter: true, rows: [], rerounds: [],
    rounds: [
      { roundNo: 1, contestedPlace: null, strikeLabels, entries: [athlete] },
      { roundNo: 2, contestedPlace: 1, strikeLabels, entries: [{ ...athlete, strikes: [{ Points: 123 }] }] },
    ],
  }} />);
  fireEvent.click(screen.getByRole("button", { name: "Печать листа силы удара" }));
  const paper = within(await screen.findByTestId("print-sheet"));
  expect(paper.getByText("10303")).toBeInTheDocument();
  const [main, tieBreak] = paper.getAllByRole("table");
  expect(within(main).getAllByRole("cell")[1]).toBeEmptyDOMElement();
  expect(within(tieBreak).getByText("123")).toBeInTheDocument();
  expect(paper.getByText("Главный судья соревнований")).toBeInTheDocument();
  expect(paper.getByText("Главный секретарь соревнований")).toBeInTheDocument();
  expect(paper.getByText(officials.chiefSecretary)).toBeInTheDocument();
  // The portal is visible before Printout's passive effect runs under load.
  await waitFor(() => expect(print).toHaveBeenCalledTimes(1));
  act(() => window.dispatchEvent(new Event("afterprint")));
  expect(screen.queryByTestId("print-sheet")).not.toBeInTheDocument();
});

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
  expect(upper).toHaveTextContent(bracketName(first.red!.name));
  expect(upper).toHaveTextContent(String(first.red!.number));
});

test("a_single_entrant_bracket_prints_the_place_without_rounds", () => {
  const entrant = sixteen.rounds[0][0].red!;
  const bracket: BracketView = {
    rounds: [],
    thirdPlace: null,
    places: [{ place: { Exact: 1 }, entrant }],
  };
  render(<PrintedBracket title="Категория" bracket={bracket} printedAt="12:20" />);
  expect(screen.queryByTestId("print-round")).toBeNull();
  expect(screen.getByTestId("print-places")).toHaveTextContent(bracketName(entrant.name));
  expect(screen.getByText("Главный судья соревнований")).toBeInTheDocument();
  expect(screen.getByText("Главный секретарь соревнований")).toBeInTheDocument();
  expect(screen.getAllByText("Подпись")).toHaveLength(2);
});

test("a_printed_name_is_whole_and_wraps", () => {
  render(<PrintedBracket title="Категория" bracket={sixteen} printedAt="12:20" />);
  // The longest name of the draw is on the paper with every word, its full name in the title.
  const long = "Воображаев Семён-Иван";
  const name = screen
    .getAllByTitle(long)
    .find((e) => e.classList.contains("pr-name"))!;
  expect(name).toHaveTextContent(bracketName(long));
  expect(name.textContent).toBe("Воображаев Семён-Иван");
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

test("the_print_button_prints_the_bracket_once_and_clears_the_sheet", async () => {
  const print = spyOnPrint();
  vi.mocked(getMatReportOfficials).mockResolvedValue(officials);
  render(<PrintBracketButton label="Мужчины, до 64 кг" bracket={sixteen} />);
  expect(screen.queryByTestId("print-sheet")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Напечатать сетку" }));
  const sheetEl = await screen.findByTestId("print-sheet");
  await vi.waitFor(() => expect(print).toHaveBeenCalledTimes(1));
  expect(sheetEl).toHaveTextContent("Мужчины, до 64 кг");
  expect(sheetEl).toHaveTextContent(officials.chiefJudge);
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
  expect(reds[2]).toBe("Небывалов Илья или Выдумкин Арсенийпобедитель боя 1");
  expect(screen.getAllByTestId("call-blue")[4]).toHaveTextContent("ждёт пары");
  // The first pair: red above blue in the row, the red entrant before the blue one.
  const red = screen.getAllByTestId("call-red")[0];
  const blue = screen.getAllByTestId("call-blue")[0];
  expect(red).toHaveTextContent("Небывалов Илья");
  expect(red.compareDocumentPosition(blue) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.getByTestId("call-tail")).toHaveTextContent("Это все пары в очереди ковра.");
});

test("call_sheet_names_who_advanced", () => {
  render(<CallSheetPaper sheet={advanced} printedAt="12:20" />);
  // Bout 1 is played: its winner stands in the semifinal, with the bout he came from.
  const reds = screen.getAllByTestId("call-red");
  expect(reds[1]).toHaveTextContent("Небывалов Илья");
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
  const load = vi.fn<(limit: number | null) => Promise<CallSheetView>>().mockResolvedValue({ ...sheet, officials });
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
  expect(screen.getByTestId("print-sheet")).toHaveTextContent(officials.chiefJudge);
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
  expect(status).toHaveTextContent("записей: 3");
  expect(screen.getByTestId("protocol-outcome")).toHaveTextContent("Результат не подтверждён.");
});

test("the_protocol_of_a_bout_with_no_journal_says_so_and_has_no_table", async () => {
  renderJournal(missing);
  expect(await screen.findByTestId("protocol-status")).toHaveTextContent("Журнала этого боя нет");
  expect(screen.queryByRole("table")).toBeNull();
});

test("team protocol keeps the pair and votes without the mat journal, even for an unnamed bout", async () => {
  const fight = { fight: 1, red: "Краснов Иван", blue: "Смирнов Алексей",
    votes: { red: 3, draw: 1, blue: 0 }, winner: null, firstTechnique: false };
  renderJournal({ ...missing, teamFights: [fight, { ...fight, fight: 2, red: null, blue: null },
    { ...fight, fight: 6 }, { ...fight, fight: 7, firstTechnique: true, votes: null, winner: "Blue" }] });
  const table = await screen.findByRole("table", { name: "Поединки командной встречи" });
  const rows = within(table).getAllByRole("row");
  expect(rows[1]).toHaveTextContent("1Краснов ИванСмирнов Алексей3 / 1 / 0");
  expect(rows[2]).toHaveTextContent("2——3 / 1 / 0");
  expect(rows[3]).toHaveTextContent("Дополнительный бой");
  expect(rows[4]).toHaveTextContent("до первого действияКраснов ИванСмирнов АлексейСиний");
  expect(screen.getByTestId("protocol-status")).toHaveTextContent("Для истории нажатий нужен журнал");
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
  expect(lines[0]).toHaveTextContent("тули встречи, 2-й туль");
  expect(lines[1]).toHaveTextContent("доп. туль 1");
  expect(lines[2]).toHaveTextContent("доп. туль 2");
  // Tenths of a point.
  expect(lines[0]).toHaveTextContent("очки 10.0 → 9.8 (\u22120.2)");
});

test("the_journal_prints_the_protocol_and_closes", async () => {
  const print = spyOnPrint();
  const { onClose } = renderJournal({ ...protocol, officials });
  await screen.findAllByTestId("protocol-line");
  fireEvent.click(screen.getByRole("button", { name: "Печать" }));
  expect(print).toHaveBeenCalledTimes(1);
  expect(within(screen.getByTestId("print-sheet")).getByTestId("protocol-paper")).toBeInTheDocument();
  expect(screen.getByTestId("print-sheet")).toHaveTextContent(officials.chiefSecretary);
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

// ---- large brackets: printed in parts ----

const thirtyTwo = (sixteenJson32 as unknown as DivisionDetail).bracket as BracketView;
const sixtyFour = (sixteenJson64 as unknown as DivisionDetail).bracket as BracketView;

function entrantsOnSheets(): string[] {
  return screen
    .getAllByTestId("print-entrant")
    .map((e) => e.querySelector(".pr-name")?.getAttribute("title"))
    .filter((n): n is string => !!n);
}

test("a_bracket_of_thirty_two_is_printed_by_halves", () => {
  render(<PrintedBracket title="Категория" bracket={thirtyTwo} printedAt="12:20" />);
  const sheets = screen.getAllByTestId("printed-bracket");
  // Two halves of eight first-round pairs, then the semifinals and the final with the places.
  expect(sheets).toHaveLength(3);
  const pairs = (s: HTMLElement) => within(s).getAllByTestId("print-pair").length;
  expect(sheets.map(pairs)).toEqual([15, 15, 3]);
  // Round titles are repeated on every sheet; the places only on the last.
  for (const sheet of sheets) {
    expect(within(sheet).getAllByTestId("print-round").length).toBeGreaterThan(1);
    expect(within(sheet).getAllByText(/финал/i).length).toBeGreaterThan(0);
    expect(within(sheet).getByText("Главный судья соревнований")).toBeInTheDocument();
    expect(within(sheet).getByText("Главный секретарь соревнований")).toBeInTheDocument();
  }
  expect(within(sheets[0]).getAllByTestId("print-round")).toHaveLength(4);
  expect(within(sheets[2]).getAllByTestId("print-round")).toHaveLength(2);
  expect(screen.getAllByTestId("print-places")).toHaveLength(1);
  expect(within(sheets[2]).getByTestId("print-places")).toBeInTheDocument();
  expect(sheets[0]).toHaveTextContent("Лист 1 из 3");
  // Every first-round pair is on exactly one sheet, red on top.
  const first = thirtyTwo.rounds[0];
  const seen = within(sheets[0]).getAllByTestId("print-round")[0].querySelectorAll("[data-testid=print-pair]");
  expect(seen).toHaveLength(8);
  expect(entrantsOnSheets().filter((n) => n === first[0].red!.name)).toHaveLength(1);
  expect(entrantsOnSheets().filter((n) => n === first[15].blue!.name)).toHaveLength(1);
  for (const pair of screen.getAllByTestId("print-pair")) {
    const sides = within(pair).getAllByTestId("print-entrant").map((e) => e.getAttribute("data-side"));
    expect(sides).toEqual(["Red", "Blue"]);
  }
});

test("a_bracket_of_sixty_four_is_printed_by_quarters", () => {
  render(<PrintedBracket title="Категория" bracket={sixtyFour} printedAt="12:20" />);
  const sheets = screen.getAllByTestId("printed-bracket");
  expect(sheets).toHaveLength(5);
  const pairs = (s: HTMLElement) => within(s).getAllByTestId("print-pair").length;
  expect(sheets.map(pairs)).toEqual([15, 15, 15, 15, 4 + 2 + 1]);
  expect(screen.getAllByTestId("print-places")).toHaveLength(1);
  // Each of the 32 first-round pairs is printed once.
  const firstRound = sheets
    .slice(0, 4)
    .flatMap((s) => [...within(s).getAllByTestId("print-round")[0].querySelectorAll("[data-testid=print-pair]")]);
  expect(firstRound).toHaveLength(32);
  // The sheets of the parts carry no join line out of their last column.
  const lastColumn = within(sheets[0]).getAllByTestId("print-round")[3];
  expect(lastColumn.querySelectorAll("[data-half]")).toHaveLength(0);
  const middle = within(sheets[0]).getAllByTestId("print-round")[1];
  expect(middle.querySelectorAll("[data-half]")).toHaveLength(4);
});

// ---- the call sheet: possible names, the pair on the mat ----

test("a_waiting_place_names_who_may_come_to_it", () => {
  render(<CallSheetPaper sheet={sheet} printedAt="12:20" />);
  const red = screen.getAllByTestId("call-red")[2];
  expect(screen.getAllByTestId("call-candidates")).toHaveLength(2);
  expect(red).toHaveTextContent("Небывалов Илья или Выдумкин Арсений");
  expect(red).toHaveTextContent("победитель боя 1");
});

test("the_pair_on_the_mat_is_marked_on_the_sheet", () => {
  const onMat = structuredClone(sheet);
  onMat.categories[0].pairs[0].onBoard = true;
  render(<CallSheetPaper sheet={onMat} printedAt="12:20" />);
  const marked = screen.getAllByText("сейчас на ковре");
  expect(marked).toHaveLength(1);
  expect(marked[0].closest("[data-on-mat]")).toHaveTextContent("Четвертьфинал, 1 из 2");
});

// ---- the dialogs keep the focus ----

test("the_call_sheet_dialog_holds_the_focus_and_gives_it_back", async () => {
  const load = vi.fn<(limit: number | null) => Promise<CallSheetView>>().mockResolvedValue({ ...sheet, officials });
  render(<CallSheetButton load={load} />);
  const opener = screen.getByRole("button", { name: "Лист вызова" });
  opener.focus();
  fireEvent.click(opener);
  const dialog = screen.getByRole("dialog");
  const button = (name: string) => within(dialog).getByRole("button", { name });
  expect(button("Закрыть")).toHaveFocus();
  await waitFor(() => expect(button("Печать")).toBeEnabled());
  // A new load does not move the focus; Tab stays inside, Shift+Tab goes back round.
  fireEvent.keyDown(window, { key: "Tab" });
  expect(within(dialog).getByRole("combobox")).toHaveFocus();
  fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
  expect(button("Закрыть")).toHaveFocus();
  fireEvent.keyDown(window, { key: "Tab" });
  fireEvent.keyDown(window, { key: "Tab" });
  fireEvent.keyDown(window, { key: "Tab" });
  expect(button("Закрыть")).toHaveFocus();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(opener).toHaveFocus();
});

test("the_journal_dialog_holds_the_focus_and_gives_it_back", async () => {
  const load = vi.fn().mockResolvedValue({ ...protocol, officials });
  function Host() {
    const [open, setOpen] = useState(false);
    return (
      <>
        <button type="button" onClick={() => setOpen(true)}>
          открыть
        </button>
        {open && <BoutJournal division={protocol.division} boutKey={protocol.key} onClose={() => setOpen(false)} load={load} />}
      </>
    );
  }
  render(<Host />);
  const opener = screen.getByRole("button", { name: "открыть" });
  opener.focus();
  fireEvent.click(opener);
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).getByRole("button", { name: "Закрыть" })).toHaveFocus();
  await screen.findAllByTestId("protocol-line");
  fireEvent.keyDown(window, { key: "Tab" });
  expect(within(dialog).getByRole("button", { name: "Печать" })).toHaveFocus();
  fireEvent.keyDown(window, { key: "Tab" });
  expect(within(dialog).getByRole("button", { name: "Закрыть" })).toHaveFocus();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(opener).toHaveFocus();
});

test("escape_does_not_close_a_dialog_while_the_print_dialog_is_open", async () => {
  const print = spyOnPrint();
  renderJournal({ ...protocol, officials });
  await screen.findAllByTestId("protocol-line");
  fireEvent.click(screen.getByRole("button", { name: "Печать" }));
  expect(print).toHaveBeenCalledTimes(1);
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.getByRole("dialog")).toBeInTheDocument();
});

test("a bracket cannot be printed until the tournament has both officials", async () => {
  const print = spyOnPrint();
  vi.mocked(getMatReportOfficials).mockRejectedValueOnce("secretary.errors.reportOfficialsRequired");
  render(<PrintBracketButton label="Категория" bracket={sixteen} />);
  fireEvent.click(screen.getByRole("button", { name: "Напечатать сетку" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Укажите и сохраните ФИО");
  expect(print).not.toHaveBeenCalled();
});

// ---- the protocol: a journal that cannot be read, the header, the meeting's tuls ----

test("the_protocol_of_a_journal_that_cannot_be_read_says_so_and_is_not_a_missing_one", async () => {
  renderJournal({ ...protocol, status: { state: "unreadable" }, lines: [], outcome: null });
  const status = await screen.findByTestId("protocol-status");
  expect(status).toHaveTextContent("не читается");
  expect(status).not.toHaveTextContent("Журнала этого боя нет");
  expect(screen.queryByRole("table")).toBeNull();
});

test("the_period_column_is_headed_round", async () => {
  renderJournal(protocol);
  await screen.findAllByTestId("protocol-line");
  expect(screen.getByRole("columnheader", { name: "Раунд" })).toBeInTheDocument();
  expect(screen.queryByRole("columnheader", { name: "Круг" })).toBeNull();
});
