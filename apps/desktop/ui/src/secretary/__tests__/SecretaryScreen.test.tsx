import { StrictMode } from "react";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import * as api from "../../api";
import bracket32 from "../../fixtures/print/bracket-32.json";
import { initI18n } from "../../i18n";
import type { BracketView } from "../../lib/view";
import SecretaryScreen from "../SecretaryScreen";
import { defaultDayPlan } from "../DayEstimate";

vi.mock("../../api");

test("the desk hides completed groups, filters by mat and opens the exact format in one click", async () => {
  const preview: api.SecretarySummary = { ...summary, divisions: [
    { ...summary.divisions[0], code: "10101", discipline: "sparring", boutFormat: {
      kind: "sparring", roundSeconds: 120, rounds: 2,
    } },
    { ...summary.divisions[1], mat: 2, code: "10201", discipline: "tul", boutFormat: {
      kind: "tul", tuls: 2,
    } },
    { ...summary.divisions[1], mat: 2, id: "3", name: "Done group", code: "10202", discipline: "tul",
      liveTiming: { onBoard: false, completedAt: [0, 0, 0] } },
  ] };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input: { name: "Saved", signups: "" }, preview });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByText("Filters and formats", { selector: "summary" }));
  const mats = screen.getByRole("combobox", { name: "Filter by mat" });
  expect(screen.queryByRole("rowheader", { name: /Done group/ })).toBeNull();
  fireEvent.change(mats, { target: { value: "2" } });
  expect(screen.queryByRole("button", { name: "Change format for Junior boys" })).toBeNull();
  fireEvent.click(screen.getByRole("checkbox", { name: "Completed (1)" }));
  expect(screen.getByRole("rowheader", { name: /Done group/ })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Change format for Junior girls" }));
  const modal = within(screen.getByRole("dialog", { name: "Bout settings" }));
  expect(modal.getByRole("checkbox", { name: /10201/ })).toBeChecked();
  expect(modal.queryByRole("checkbox", { name: /10101/ })).toBeNull();
});

test("a mat filter keeps the numeric field in place until the entire number has been entered", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input: { name: "Saved", signups: "" }, preview: summary });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByText("Filters and formats", { selector: "summary" }));
  const mats = screen.getByRole("combobox", { name: "Filter by mat" });
  fireEvent.change(mats, { target: { value: "1" } });
  const field = screen.getByRole("spinbutton", { name: "Mat for Junior boys" });
  fireEvent.focus(field);
  fireEvent.change(field, { target: { value: "2" } });
  expect(field).toBeInTheDocument();
  fireEvent.change(field, { target: { value: "23" } });
  fireEvent.blur(field);
  expect(field).not.toBeInTheDocument();
  fireEvent.change(mats, { target: { value: "23" } });
  expect(screen.getByRole("spinbutton", { name: "Mat for Junior boys" })).toHaveValue(23);
});

test("a reopened network tournament offers a safe transfer even for the local category", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "" }, preview: { ...summary, pairedMats: true },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  expect(await screen.findByRole("button", { name: "Move Junior boys from mat 1" })).toBeEnabled();
  expect(screen.queryByRole("spinbutton", { name: "Mat for Junior boys" })).toBeNull();
});

test("the first load warns about tul finishing and opens only the proposed mat and discipline", async () => {
  const date = new Date();
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "", date: {
      year: date.getFullYear(), month: date.getMonth() + 1, day: date.getDate(),
    }, dayPlan: { ...defaultDayPlan, start: "00:00", openingMinutes: 0, minutesPerTul: 5, breakMinutes: 0 } },
    preview: { ...summary, divisions: [
      { ...summary.divisions[0], discipline: "tul", boutCount: 6,
        liveTiming: { onBoard: true, completedAt: [Date.now(), null, null, null, null, null] } },
      { ...summary.divisions[1], discipline: "tul", mat: 2, boutCount: 9 },
      { ...summary.divisions[1], id: "3", discipline: "sparring", name: "Sparring", mat: 2 },
    ] },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  expect(await screen.findByText("Mat 1 should finish tul in about 25 min.")).toBeVisible();
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "View tul on mat 2" })));
  const queue = within(screen.getByRole("spinbutton", { name: "Mat for Junior girls" }).closest("table")!);
  expect(queue.getByRole("rowheader", { name: "Junior girls" })).toBeVisible();
  expect(queue.queryByRole("rowheader", { name: "Junior boys" })).toBeNull();
  expect(queue.queryByRole("rowheader", { name: "Sparring" })).toBeNull();
  expect(api.saveSecretaryPlan).not.toHaveBeenCalled();
});

test("New tournament opens a fresh entry form without replacing the saved tournament", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input: { name: "Saved", signups: "" }, preview: summary });
  vi.mocked(api.registeredSecretaryWorkbooks).mockResolvedValue([]);
  render(<SecretaryScreen onOpened={vi.fn()} />);
  await screen.findByRole("rowheader", { name: "Junior girls" });
  fireEvent.click(screen.getByRole("button", { name: "Entries" }));
  expect(screen.queryByRole("button", { name: "Create groups" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Load sample entries" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "New tournament" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(screen.getByText(/New draft opened\./)).toHaveAttribute("role", "status");
  expect(screen.getByRole("button", { name: "Create groups" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Open last prepared tournament" })).toBeEnabled();
  await vi.waitFor(() => expect(screen.getByRole("textbox", { name: "Tournament name" })).toHaveFocus());
  expect(api.prepareSecretaryTournament).not.toHaveBeenCalled();
});

const summary: api.SecretarySummary = {
  athleteCount: 8,
  clubCount: 3,
  divisionCount: 2,
  boutCount: 6,
  divisions: [
    { id: "1", name: "Junior boys", athleteCount: 4, boutCount: 3, mat: 1 },
    { id: "2", name: "Junior girls", athleteCount: 4, boutCount: 3, mat: 1 },
  ],
};

beforeEach(async () => {
  window.sessionStorage.clear();
  window.localStorage.clear();
  vi.resetAllMocks();
  await initI18n("en");
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(null);
  vi.mocked(api.previewSecretaryTournament).mockResolvedValue(summary);
  vi.mocked(api.prepareSecretaryTournament).mockResolvedValue(summary);
  vi.mocked(api.openSecretaryMat).mockResolvedValue(undefined);
  vi.mocked(api.registeredSecretaryWorkbooks).mockResolvedValue([]);
});

test("one navigation path and a keyboard-accessible settings dialog", async () => {
  render(<SecretaryScreen onOpened={vi.fn()} />);
  const nav = await screen.findByRole("navigation");
  expect(within(nav).getByRole("button", { name: "Entries" })).toHaveAttribute("aria-current", "step");
  expect(screen.queryByRole("button", { name: "Save logs" })).toBeNull();
  const settings = screen.getByRole("button", { name: "Settings and tools" });
  settings.focus();
  fireEvent.click(settings);
  const dialog = screen.getByRole("dialog", { name: "Settings and tools" });
  expect(within(dialog).getByRole("button", { name: "Save logs" })).toBeEnabled();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(settings).toHaveFocus();
});

test("saving logs in Strict Mode unlocks the button after success and failure", async () => {
  vi.mocked(api.exportDiagnosticsLogs).mockResolvedValueOnce("sample.log").mockRejectedValueOnce(new Error());
  render(<StrictMode><SecretaryScreen onOpened={vi.fn()} /></StrictMode>);
  fireEvent.click(await screen.findByRole("button", { name: "Settings and tools" }));
  const button = screen.getByRole("button", { name: "Save logs" });
  await act(async () => fireEvent.click(button));
  expect(button).toBeEnabled();
  expect(button).toHaveTextContent("Logs saved");
  await act(async () => fireEvent.click(button));
  expect(button).toBeEnabled();
  expect(button).toHaveTextContent("Failed to save logs");
});

test("prints selected brackets across mats in one job with complete sets in tournament order", async () => {
  const bracket = bracket32.bracket as unknown as BracketView;
  const entrant = bracket.rounds[0][0].red!;
  const single: BracketView = { rounds: [], thirdPlace: null, places: [{ place: { Exact: 1 }, entrant }] };
  const divisions: api.SecretaryDivision[] = [
    { ...summary.divisions[0], code: "10101", hasBracket: true, discipline: "sparring", order: 1 },
    { ...summary.divisions[1], code: "10201", mat: 2, hasBracket: true, discipline: "tul", order: 2 },
    { ...summary.divisions[0], id: "3", name: "Unselected", code: "10202", mat: 2, hasBracket: true, order: 3 },
    { ...summary.divisions[0], id: "4", name: "Undrawn", code: "10203", mat: 2, order: 4 },
  ];
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "" },
    preview: { ...summary, divisions },
  });
  vi.mocked(api.loadSecretaryPrintBrackets).mockResolvedValue([
    { id: "1", title: "10101 · Junior boys", bracket },
    { id: "2", title: "10201 · Junior girls", bracket: single },
  ]);
  const print = vi.spyOn(window, "print").mockImplementation(() => {});
  try {
    render(<SecretaryScreen onOpened={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Print brackets" }));
    const dialog = within(screen.getByRole("dialog", { name: "Print brackets" }));
    const submit = dialog.getByRole("button", { name: "Open print dialog" });
    expect(submit).toBeDisabled();
    expect(dialog.queryByRole("checkbox", { name: /Undrawn/ })).not.toBeInTheDocument();

    fireEvent.change(dialog.getByRole("combobox", { name: "Mat" }), { target: { value: "2" } });
    fireEvent.click(dialog.getByRole("checkbox", { name: /10201/ }));
    fireEvent.change(dialog.getByRole("combobox", { name: "Mat" }), { target: { value: "1" } });
    expect(dialog.queryByRole("checkbox", { name: /10201/ })).not.toBeInTheDocument();
    fireEvent.click(dialog.getByRole("button", { name: "Select all shown" }));
    expect(dialog.getByRole("status")).toHaveTextContent("Selected 2 of 3");
    fireEvent.change(dialog.getByRole("spinbutton"), { target: { value: "2" } });
    await act(async () => { fireEvent.click(submit); });

    expect(api.loadSecretaryPrintBrackets).toHaveBeenCalledExactlyOnceWith(["1", "2"]);
    expect(print).toHaveBeenCalledTimes(1);
    const pages = within(screen.getByTestId("print-sheet")).getAllByTestId("printed-bracket");
    expect(pages.map((page) => page.querySelector(".pr-title")?.textContent)).toEqual([
      "10101 · Junior boys", "10101 · Junior boys", "10101 · Junior boys", "10201 · Junior girls",
      "10101 · Junior boys", "10101 · Junior boys", "10101 · Junior boys", "10201 · Junior girls",
    ]);
    expect(pages[3]).toHaveTextContent(entrant.club);
    expect(submit).toBeDisabled();
    act(() => { window.dispatchEvent(new Event("afterprint")); });
    expect(screen.queryByTestId("print-sheet")).not.toBeInTheDocument();
    expect(submit).toBeEnabled();
  } finally {
    print.mockRestore();
  }
});

test("keeps the batch print dialog retryable if selected brackets cannot be loaded", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "" },
    preview: { ...summary, divisions: [{ ...summary.divisions[0], hasBracket: true }] },
  });
  vi.mocked(api.loadSecretaryPrintBrackets).mockRejectedValue(new Error("Bracket changed"));
  const print = vi.spyOn(window, "print").mockImplementation(() => {});
  try {
    render(<SecretaryScreen onOpened={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Print brackets" }));
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.click(dialog.getByRole("button", { name: "Select all shown" }));
    const submit = dialog.getByRole("button", { name: "Open print dialog" });
    await act(async () => { fireEvent.click(submit); });
    expect(dialog.getByRole("alert")).toHaveTextContent("Could not prepare the brackets.");
    expect(dialog.getByRole("checkbox")).toBeChecked();
    expect(submit).toBeEnabled();
    expect(print).not.toHaveBeenCalled();
  } finally {
    print.mockRestore();
  }
});

test("reopened brackets show saved winners before enabling the network", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "" },
    preview: {
      ...summary,
      divisions: [{
        ...summary.divisions[0],
        matches: [{ number: 1, round: 1, red: "Red athlete", blue: "Blue athlete", winner: "Blue athlete" }],
      }],
    },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  const header = await screen.findByRole("columnheader", { name: "Winner" });
  const table = within(header.closest("table")!);
  expect(table.getAllByRole("cell", { name: "Blue athlete" })).toHaveLength(2);
  expect(api.startLanHost).not.toHaveBeenCalled();
});

test("reorders athletes, entire pairs and corners from the saved bracket window", { timeout: 15_000 }, async () => {
  const matches: api.SecretaryMatch[] = [
    { number: 11, round: 2, red: "Same Name", redId: 11, blue: "Blue One", blueId: 12, canSwap: true },
    { number: 12, round: 2, red: "Same Name", redId: 13, blue: "Blue Two", blueId: 14, canSwap: true },
    { number: 13, round: 1, red: "Winner", redId: 15, blue: "Opponent", blueId: 16, winner: "Winner", canSwap: false },
    { number: 14, round: 3, red: "Other Round Red", redId: 17, blue: "Other Round Blue", blueId: 18, canSwap: true },
  ];
  const workspace = { input: { name: "Saved", signups: "" },
    preview: { ...summary, divisions: [{ ...summary.divisions[0], matches }] } };
  const next = { ...workspace, preview: { ...workspace.preview,
    divisions: [{ ...workspace.preview.divisions[0], matches: [
      { ...matches[0], blue: "Updated Blue One" }, ...matches.slice(1),
    ] }] } };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(workspace);
  vi.mocked(api.editSecretaryBracket).mockResolvedValue(next);
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Open bracket to edit · Junior boys" }));
  const dialog = within(screen.getByRole("dialog", { name: "Bracket · Junior boys" }));
  expect(dialog.queryByRole("button", { name: "Swap colors in bout 13" })).not.toBeInTheDocument();
  fireEvent.click(dialog.getByRole("button", { name: "Same Name, Red, bout 11" }));
  expect(dialog.getByRole("button", { name: "Swap athletes" })).toBeDisabled();
  fireEvent.click(dialog.getByRole("button", { name: "Same Name, Red, bout 12" }));
  await act(async () => { fireEvent.click(dialog.getByRole("button", { name: "Swap athletes" })); });
  expect(api.editSecretaryBracket).toHaveBeenLastCalledWith({ kind: "swap", group: "1", first: 11, second: 13 }, true);
  const dragSource = await dialog.findByRole("button", { name: "Updated Blue One, Blue, bout 11" });
  const dragTarget = dialog.getByRole("button", { name: "Blue Two, Blue, bout 12" });
  expect(dragSource).toHaveAttribute("draggable", "true");
  const transfer = {
    setData: vi.fn(),
    getData: vi.fn(() => "12"),
    effectAllowed: "none",
    dropEffect: "none",
  };
  fireEvent.drop(dragTarget, { dataTransfer: transfer });
  expect(api.editSecretaryBracket).toHaveBeenCalledTimes(1);
  fireEvent.dragStart(dragSource, { dataTransfer: transfer });
  fireEvent.dragOver(dragTarget, { dataTransfer: transfer });
  expect(dragTarget).toHaveAttribute("data-drag-to", "true");
  await act(async () => { fireEvent.drop(dragTarget, { dataTransfer: transfer }); });
  expect(api.editSecretaryBracket).toHaveBeenLastCalledWith({ kind: "swap", group: "1", first: 12, second: 14 }, true);

  fireEvent.click(dialog.getByRole("button", { name: "Select pair, bout 11" }));
  expect(dialog.getByRole("button", { name: "Select pair, bout 14" })).toBeDisabled();
  fireEvent.click(dialog.getByRole("button", { name: "Select pair, bout 12" }));
  await act(async () => { fireEvent.click(dialog.getByRole("button", { name: "Swap pairs" })); });
  expect(api.editSecretaryBracket).toHaveBeenLastCalledWith({ kind: "swapPairs", group: "1", first: 11, second: 12 }, true);

  await act(async () => { fireEvent.click(dialog.getByRole("button", { name: "Swap colors in bout 12" })); });
  expect(api.editSecretaryBracket).toHaveBeenLastCalledWith({ kind: "swapColors", group: "1", number: 12 }, true);

  fireEvent.contextMenu(dialog.getByRole("rowheader", { name: "13" }));
  expect(dialog.queryByRole("menu")).not.toBeInTheDocument();
  const pair = dialog.getByRole("button", { name: "Select pair, bout 12" });
  fireEvent.contextMenu(pair, { clientX: 120, clientY: 80 });
  const pairMenu = within(dialog.getByRole("menu"));
  const colors = pairMenu.getByRole("menuitem", { name: "Swap colors" });
  fireEvent.keyDown(colors, { key: "Escape" });
  expect(dialog.queryByRole("menu")).not.toBeInTheDocument();
  expect(pair).toHaveFocus();
  expect(screen.getByRole("dialog", { name: "Bracket · Junior boys" })).toBeInTheDocument();

  fireEvent.keyDown(pair, { key: "F10", shiftKey: true });
  await act(async () => { fireEvent.click(dialog.getByRole("menuitem", { name: "Swap colors" })); });
  expect(api.editSecretaryBracket).toHaveBeenLastCalledWith({ kind: "swapColors", group: "1", number: 12 }, true);

  const firstAthlete = dialog.getByRole("button", { name: "Same Name, Red, bout 11" });
  fireEvent.contextMenu(firstAthlete);
  fireEvent.click(dialog.getByRole("menuitem", { name: "Select athlete to swap" }));
  expect(firstAthlete).toHaveAttribute("aria-pressed", "true");
  fireEvent.contextMenu(firstAthlete);
  expect(dialog.getByRole("menuitem", { name: "Clear athlete selection" })).toBeVisible();
  fireEvent.keyDown(dialog.getByRole("menuitem", { name: "Clear athlete selection" }), { key: "Escape" });
  fireEvent.contextMenu(dialog.getByRole("button", { name: "Same Name, Red, bout 12" }));
  expect(dialog.queryByRole("menuitem", { name: "Swap colors" })).not.toBeInTheDocument();
  await act(async () => { fireEvent.click(dialog.getByRole("menuitem", { name: "Swap athletes" })); });
  expect(api.editSecretaryBracket).toHaveBeenLastCalledWith({ kind: "swap", group: "1", first: 11, second: 13 }, true);
});

test("describes the last swap and sends its revision when it is undone", async () => {
  const division = { ...summary.divisions[0], matches: [
    { number: 11, round: 2, red: "Red", blue: "Blue", redId: 11, blueId: 12, canSwap: true },
  ] };
  const input = { name: "Saved", signups: "" };
  const lastSwap = { revision: 3, canUndo: true, kind: "colors" as const, bouts: [11] };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input, preview: { ...summary, divisions: [{ ...division, lastSwap }] },
  });
  vi.mocked(api.editSecretaryBracket).mockResolvedValue({
    input, preview: { ...summary, divisions: [division] },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Open bracket to edit · Junior boys" }));
  const editor = within(screen.getByRole("dialog"));
  expect(editor.getByText("Last corner swap · bout 11")).toBeVisible();
  await act(async () => { fireEvent.click(editor.getByRole("button", { name: "Undo last swap" })); });
  expect(api.editSecretaryBracket).toHaveBeenLastCalledWith({ kind: "undoSwap", group: division.id, revision: 3 }, true);
  expect(editor.queryByRole("button", { name: "Undo last swap" })).not.toBeInTheDocument();
});

test("Esc and Close protect changed format stages and skip confirmation for unchanged settings", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "" },
    preview: { ...summary, divisions: [{ ...summary.divisions[0], boutFormat: { kind: "tul", tuls: 1 } }] },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  const open = await screen.findByRole("button", { name: "Bout settings" });
  const escape = () => fireEvent.keyDown(window, { key: "Escape" });
  fireEvent.click(open);
  fireEvent.click(screen.getByRole("checkbox", { name: /Junior boys/ }));
  escape();
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(open);
  const settings = within(screen.getByRole("dialog", { name: "Bout settings" }));
  fireEvent.click(settings.getByRole("checkbox", { name: /Junior boys/ }));
  fireEvent.click(settings.getByLabelText("Change format at a later stage"));
  const field = settings.getByLabelText("Tuls per meeting from this stage");
  fireEvent.change(field, { target: { value: "2" } });
  field.focus();
  escape();
  expect(screen.getByRole("button", { name: "Keep editing" })).toHaveFocus();
  escape();
  expect(field).toHaveFocus();
  expect(field).toHaveValue("2");
  fireEvent.click(settings.getByRole("button", { name: "Close" }));
  fireEvent.click(screen.getByRole("button", { name: "Discard and continue" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(api.saveSecretaryBoutFormats).not.toHaveBeenCalled();
  fireEvent.click(open);
  fireEvent.click(screen.getByRole("checkbox", { name: /Junior boys/ }));
  const tuls = screen.getByLabelText("Tuls per meeting");
  fireEvent.change(tuls, { target: { value: "2" } });
  fireEvent.change(tuls, { target: { value: "1" } });
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Close" }));
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("Esc protects explicit consent to unify mixed formats without editing the suggested template", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "" },
    preview: { ...summary, divisions: [
      { ...summary.divisions[0], boutFormat: { kind: "tul", tuls: 1 } },
      { ...summary.divisions[1], boutFormat: { kind: "tul", tuls: 2 } },
    ] },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Bout settings" }));
  const settings = within(screen.getByRole("dialog", { name: "Bout settings" }));
  fireEvent.click(settings.getByRole("button", { name: "Select all shown" }));
  const consent = settings.getByLabelText("Replace all selected formats, including stage rules");
  fireEvent.click(consent);
  fireEvent.keyDown(window, { key: "Escape" });
  fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  expect(consent).toBeChecked();
  fireEvent.click(consent);
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(api.saveSecretaryBoutFormats).not.toHaveBeenCalled();
});

test("secretary saves sparring timing and Tul counts by category from the bout settings dialog", async () => {
  const workspace: api.SecretaryWorkspace = { input: { name: "Saved", signups: "" }, preview: {
    ...summary, divisions: [
      { ...summary.divisions[0], boutFormat: { kind: "tul", tuls: 1 } },
      { ...summary.divisions[1], boutFormat: { kind: "sparring", rounds: 2, roundSeconds: 120 } },
    ],
  } };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(workspace);
  vi.mocked(api.saveSecretaryBoutFormats).mockResolvedValue(workspace);
  render(<SecretaryScreen onOpened={vi.fn()} />);
  const button = await screen.findByRole("button", { name: "Bout settings" });
  fireEvent.click(button);
  let settings = within(screen.getByRole("dialog", { name: "Bout settings" }));
  expect(settings.getByRole("button", { name: "Save settings" })).toBeDisabled();
  fireEvent.click(settings.getByRole("checkbox", { name: /Junior boys/ }));
  fireEvent.change(settings.getByLabelText("Tuls per meeting"), { target: { value: "2" } });
  await act(async () => fireEvent.click(settings.getByRole("button", { name: "Save settings" })));
  expect(api.saveSecretaryBoutFormats).toHaveBeenLastCalledWith({ "1": { kind: "tul", tuls: 2 } });
  fireEvent.click(button);
  settings = within(screen.getByRole("dialog", { name: "Bout settings" }));
  fireEvent.change(settings.getByLabelText("Discipline"), { target: { value: "sparring" } });
  fireEvent.click(settings.getByRole("checkbox", { name: /Junior girls/ }));
  fireEvent.change(settings.getByLabelText("Number of rounds"), { target: { value: "1" } });
  fireEvent.change(settings.getByLabelText("Round duration, seconds"), { target: { value: "90" } });
  await act(async () => fireEvent.click(settings.getByRole("button", { name: "Save settings" })));
  expect(api.saveSecretaryBoutFormats).toHaveBeenLastCalledWith({ "2": { kind: "sparring", rounds: 1, roundSeconds: 90 } });
});

test.each([
  ["tul", { kind: "tul", tuls: 1 }, { kind: "tul", tuls: 2 }],
  ["sparring", { kind: "sparring", rounds: 2, roundSeconds: 120 }, { kind: "sparring", rounds: 1, roundSeconds: 90 }],
] as const)("applies %s settings only to checked categories on the selected mat", async (discipline, existing, updated) => {
  const divisions = [
    { id: "1", code: "10201", name: "First category", mat: 2 },
    { id: "2", code: "10202", name: "Second category", mat: 2 },
    { id: "3", code: "10203", name: "Third category", mat: 2 },
    { id: "4", code: "10101", name: "Other mat category", mat: 1 },
  ].map((division) => ({ ...division, athleteCount: 4, boutCount: 3, boutFormat: existing }));
  const workspace = { input: { name: "Saved", signups: "" }, preview: { ...summary, divisions } };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(workspace);
  vi.mocked(api.saveSecretaryBoutFormats).mockResolvedValue(workspace);
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Bout settings" }));

  const settings = within(screen.getByRole("dialog", { name: "Bout settings" }));
  const disciplineField = settings.getByLabelText("Discipline");
  const mat = settings.getByLabelText("Mat");
  const save = settings.getByRole("button", { name: "Save settings" });
  fireEvent.change(disciplineField, { target: { value: discipline } });
  fireEvent.click(settings.getByRole("checkbox", { name: /10101/ }));
  expect(save).toBeEnabled();
  fireEvent.change(disciplineField, { target: { value: discipline === "tul" ? "sparring" : "tul" } });
  fireEvent.change(disciplineField, { target: { value: discipline } });
  expect(settings.getByRole("checkbox", { name: /10101/ })).not.toBeChecked();
  fireEvent.click(settings.getByRole("checkbox", { name: /10101/ }));
  fireEvent.change(mat, { target: { value: "2" } });
  expect(settings.queryByRole("checkbox", { name: /10101/ })).not.toBeInTheDocument();
  expect(save).toBeDisabled();

  fireEvent.click(settings.getByRole("button", { name: "Select all shown" }));
  for (const code of ["10201", "10202", "10203"]) {
    expect(settings.getByRole("checkbox", { name: new RegExp(code) })).toBeChecked();
  }
  fireEvent.click(settings.getByRole("button", { name: "Clear selection" }));
  expect(save).toBeDisabled();
  fireEvent.click(settings.getByRole("checkbox", { name: /10201/ }));
  fireEvent.click(settings.getByRole("checkbox", { name: /10203/ }));
  expect(settings.getByRole("checkbox", { name: /10202/ })).not.toBeChecked();

  if (updated.kind === "tul") {
    fireEvent.change(settings.getByLabelText("Tuls per meeting"), { target: { value: String(updated.tuls) } });
  } else {
    fireEvent.change(settings.getByLabelText("Number of rounds"), { target: { value: String(updated.rounds) } });
    fireEvent.change(settings.getByLabelText("Round duration, seconds"), { target: { value: String(updated.roundSeconds) } });
  }
  expect(api.saveSecretaryBoutFormats).not.toHaveBeenCalled();
  await act(async () => fireEvent.click(save));
  expect(api.saveSecretaryBoutFormats).toHaveBeenCalledExactlyOnceWith({ "1": updated, "3": updated });
});

test("exports all brackets and offers separate general and final protocols", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input: { name: "Saved", signups: "" }, preview: summary });
  vi.mocked(api.exportSecretaryBracketPng).mockResolvedValue(2);
  vi.mocked(api.exportSecretaryProtocol).mockResolvedValue(true);
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByText("Export brackets and protocols", { selector: "summary" }));
  fireEvent.click(screen.getByRole("button", { name: "Save all brackets as PNG" }));
  await screen.findByText("Brackets saved: 2.");

  for (const [button, finalResults] of [["General protocol XLSX", false], ["Final protocol XLSX", true]] as const) {
    fireEvent.click(screen.getByRole("button", { name: button }));
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.click(dialog.getByRole("button", { name: "Export" }));
    await screen.findByText("Protocol saved.");
    expect(api.exportSecretaryProtocol).toHaveBeenLastCalledWith(finalResults, true);
  }
});

test("secretary shows connection instructions before saving and live details for a saved tournament", async () => {
  const { unmount } = render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByText("Create or open a tournament", { selector: "summary" }));
  expect(await screen.findByText("How to connect another laptop", { selector: "summary" })).toBeVisible();
  fireEvent.click(await screen.findByText("How to connect another laptop", { selector: "summary" }));
  expect(screen.getByText(/Mat referee on the local network/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Enable network and show details" })).toBeDisabled();
  unmount();

  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "" },
    preview: { ...summary, divisions: [...summary.divisions, { ...summary.divisions[0], id: "3", mat: 3 }] },
  });
  vi.mocked(api.startLanHost).mockResolvedValue({ address: "192.168.1.10:47831", code: "test-code" });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByText("Tournament, backups and export", { selector: "summary" }));
  expect(await screen.findByText("How to connect another laptop", { selector: "summary" })).toBeVisible();
  fireEvent.click(await screen.findByText("How to connect another laptop", { selector: "summary" }));
  fireEvent.click(screen.getByRole("button", { name: "Enable network and show details" }));

  const address = await screen.findByText("192.168.1.10:47831");
  const details = within(address.closest("dl")!);
  expect(details.getByText("test-code")).toBeVisible();
  expect(details.getByText("1, 3")).toBeVisible();
  expect(api.startLanHost).toHaveBeenCalledOnce();
});

test("sample entries go from group preview and mat assignment to a saved draw and training mat", async () => {
  const opened = vi.fn();
  render(<SecretaryScreen onOpened={opened} />);
  expect(screen.queryByRole("button", { name: "Open the mat" })).toBeNull();
  fireEvent.click(await screen.findByRole("button", { name: "Load sample entries" }));
  fireEvent.click(screen.getByRole("button", { name: "Create groups" }));
  await screen.findByRole("rowheader", { name: "Junior girls" });
  expect(api.previewSecretaryTournament).toHaveBeenCalledWith({
    name: "City Cup training tournament",
    date: { year: 2026, month: 11, day: 14 },
    signups: expect.stringContaining("Alisa Leskova\tOlympus\t2010\tF\t51.6"),
  });

  fireEvent.click(screen.getByRole("button", { name: "Mats and day plan" }));
  const mat = screen.getByRole("spinbutton", { name: "Mat for Junior girls" });
  fireEvent.change(mat, { target: { value: "2" } });
  fireEvent.change(screen.getByLabelText("End"), { target: { value: "10:40" } });
  expect(screen.getByText("Runs over time.")).toBeInTheDocument();
  expect(screen.getByText("Mat 2: 15 min")).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Draw brackets and save" }));
  expect(api.prepareSecretaryTournament).toHaveBeenCalledWith(expect.objectContaining({ matByDivision: { "2": 2 } }));
  fireEvent.click(await screen.findByRole("button", { name: "Open the mat" }));
  await screen.findByText("Tournament saved. Brackets are ready.");
  expect(api.openSecretaryMat).toHaveBeenCalledOnce();
  await vi.waitFor(() => expect(opened).toHaveBeenCalledOnce());
});

test.each([
  { label: "Tournament date", before: "2026-11-14", after: "2026-11-16", patch: { date: { year: 2026, month: 11, day: 16 } } },
  { label: "Disciplines", before: "sparring", after: "tul", patch: { discipline: "tul" } },
])("changing $label confirms before discarding stale group and plan adjustments", async ({ label, before, after, patch }) => {
  vi.mocked(api.previewSecretaryTournament).mockResolvedValue({
    ...summary, divisions: [{ ...summary.divisions[0], entrants: [
      { id: 1, participant: { Athlete: 1 }, name: "First athlete" },
      { id: 2, participant: { Athlete: 2 }, name: "Second athlete" },
    ] }, summary.divisions[1]],
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Load sample entries" }));
  fireEvent.click(screen.getByRole("button", { name: "Create groups" }));
  await screen.findByRole("rowheader", { name: "Junior boys" });
  fireEvent.click(screen.getByText("Edit groups and brackets", { selector: "summary" }));
  fireEvent.click(screen.getByRole("checkbox", { name: "First athlete" }));
  fireEvent.click(screen.getByRole("button", { name: "Split selected entrants" }));
  await vi.waitFor(() => expect(screen.getByRole("button", { name: "Entries" })).toBeEnabled());
  expect(api.previewSecretaryTournament).toHaveBeenLastCalledWith(expect.objectContaining({
    groupEdits: [{ kind: "split", source: "1", entrants: [1] }],
  }));
  fireEvent.click(screen.getByRole("button", { name: "Mats and day plan" }));
  fireEvent.change(screen.getByRole("spinbutton", { name: "Mat for Junior girls" }), { target: { value: "2" } });
  fireEvent.click(screen.getByRole("button", { name: "Entries" }));
  const field = screen.getByLabelText(label);
  fireEvent.change(field, { target: { value: after } });
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
  expect(field).toHaveValue(before);
  fireEvent.change(field, { target: { value: after } });
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Apply settings" }));
  fireEvent.click(screen.getByRole("button", { name: "Create groups" }));
  expect(api.previewSecretaryTournament).toHaveBeenLastCalledWith(expect.objectContaining({
    ...patch, groupEdits: undefined, bracketEdits: undefined, reportingByDivision: undefined, matByDivision: undefined,
  }));
});

test("a row error is localized and a saved tournament can be reopened", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input: { name: "Saved", signups: "" }, preview: summary });
  vi.mocked(api.previewSecretaryTournament).mockRejectedValue("secretary.errors.rowWeight:4");
  render(<SecretaryScreen onOpened={vi.fn()} />);
  expect(await screen.findByRole("button", { name: "Open the mat" })).toBeEnabled();
  fireEvent.click(screen.getByRole("button", { name: "New tournament" }));
  expect(screen.getByRole("button", { name: "Open last prepared tournament" })).toBeEnabled();
  fireEvent.click(await screen.findByRole("button", { name: "Load sample entries" }));
  fireEvent.click(screen.getByRole("button", { name: "Create groups" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Check the weight in row 4.");
  expect(screen.queryByRole("button", { name: "Draw brackets and save" })).toBeNull();
});

test("the day plan polls offline results without replacing a manual start time, and stops on departure", async () => {
  const load = vi.mocked(api.loadSecretaryTournament);
  const input = { name: "Saved", signups: "demo" };
  load.mockResolvedValue({ input, preview: summary });
  const { unmount } = render(<SecretaryScreen onOpened={vi.fn()} />);
  const plan = await screen.findByRole("button", { name: "Mats and day plan" });
  vi.useFakeTimers();
  try {
    await act(async () => { fireEvent.click(plan); });
    await act(async () => { fireEvent.change(screen.getByLabelText("Start"), { target: { value: "11:30" } }); });
    load.mockRejectedValueOnce(new Error("busy"));
    await act(async () => vi.advanceTimersByTimeAsync(10_000));
    expect(screen.getByText(/Forecast updates paused/)).toBeInTheDocument();
    load.mockResolvedValue({ input, preview: { ...summary, divisions: summary.divisions.map((row) => ({
      ...row, liveTiming: { completedAt: [0, 0, 0], onBoard: false },
    })) } });
    await act(async () => vi.advanceTimersByTimeAsync(10_000));
    expect(screen.getByText(/all events complete/)).toBeInTheDocument();
    expect(screen.getByLabelText("Start")).toHaveValue("11:30");
    unmount();
    const calls = load.mock.calls.length;
    await act(async () => vi.advanceTimersByTimeAsync(30_000));
    expect(load).toHaveBeenCalledTimes(calls);
  } finally { vi.useRealTimers(); }
});

test("saving a plan and refreshing LAN brackets keep the chosen mat, training mode and plan tab", async () => {
  const preview = { ...summary, divisions: [summary.divisions[0], { ...summary.divisions[1], mat: 2 }] };
  const workspace = { input: { name: "Saved", signups: "demo" }, preview };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(workspace);
  vi.mocked(api.saveSecretaryPlan).mockImplementation(async (input) => ({ input, preview }));
  vi.mocked(api.startLanHost).mockResolvedValue({ address: "192.168.1.10:47831", code: "test-code" });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  const plan = await screen.findByRole("button", { name: "Mats and day plan" });
  fireEvent.click(await screen.findByText("Tournament, backups and export", { selector: "summary" }));
  expect(await screen.findByText("How to connect another laptop", { selector: "summary" })).toBeVisible();
  fireEvent.click(screen.getByText("How to connect another laptop", { selector: "summary" }));
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "Enable network and show details" })));
  await act(async () => fireEvent.click(plan));
  fireEvent.change(screen.getByRole("combobox", { name: "Mat" }), { target: { value: "2" } });
  fireEvent.click(screen.getByRole("checkbox", { name: "Training handsets" }));
  await act(async () => fireEvent.change(screen.getByLabelText("Opening, min"), { target: { value: "20" } }));
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save day plan" })));
  expect(screen.getByText("192.168.1.10:47831")).toBeVisible();
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "Refresh brackets" })));
  expect(plan).toHaveAttribute("aria-current", "step");
  expect(screen.getByRole("combobox", { name: "Mat" })).toHaveValue("2");
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "Open the training mat" })));
  expect(api.openSecretaryMat).toHaveBeenCalledWith(2, true);
});

test("an existing tournament saves day and reporting changes without drawing again", async () => {
  const input = { name: "Saved", signups: "demo" };
  vi.mocked(api.openSecretaryTournament).mockResolvedValue({ input, preview: summary });
  vi.mocked(api.saveSecretaryPlan).mockImplementation(async (next) => ({ input: next, preview: summary }));
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Open tournament" }));
  await screen.findByRole("rowheader", { name: "Junior girls" });
  fireEvent.click(screen.getByRole("button", { name: "Mats and day plan" }));
  fireEvent.click(screen.getByRole("button", { name: "Move Junior girls up" }));
  fireEvent.click(screen.getByRole("checkbox", { name: "Reportable category Junior girls" }));
  fireEvent.change(screen.getByLabelText("Opening, min"), { target: { value: "20" } });
  fireEvent.change(screen.getByLabelText("Code for Junior girls"), { target: { value: "10101" } });
  fireEvent.change(screen.getByLabelText("Code for Junior boys"), { target: { value: "10101" } });
  expect(screen.getByRole("button", { name: "Save day plan" })).toBeDisabled();
  fireEvent.change(screen.getByLabelText("Code for Junior boys"), { target: { value: "10102" } });
  fireEvent.click(screen.getByRole("button", { name: "Save day plan" }));
  expect(api.saveSecretaryPlan).toHaveBeenCalledWith(expect.objectContaining({
    orderByDivision: { "1": 2, "2": 1 }, reportingByDivision: { "2": true }, dayPlan: expect.objectContaining({ openingMinutes: 20 }),
    categoryCodes: { "1": "10102", "2": "10101" },
  }));
  expect(api.prepareSecretaryTournament).not.toHaveBeenCalled();
  expect(await screen.findByRole("button", { name: "Open the mat" })).toBeEnabled();
});

test.each([0, 2])("backup requires confirmation and reports missing journals (%i)", async (missingJournals) => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input: { name: "Saved", signups: "" }, preview: summary });
  vi.mocked(api.exportSecretaryTournament).mockResolvedValue({ missingJournals });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByText("Tournament, backups and export"));
  fireEvent.click(screen.getByText("Backups and bout journals"));
  fireEvent.click(screen.getByRole("button", { name: "Backup" }));
  expect(api.exportSecretaryTournament).not.toHaveBeenCalled();
  expect(screen.getByRole("dialog")).toHaveTextContent("adjacent .journals folder");
  fireEvent.click(screen.getByRole("button", { name: "Export" }));
  expect(api.exportSecretaryTournament).toHaveBeenCalledWith(true);
  expect(await screen.findByText(missingJournals ? /2 bout journals missing/ : /Backup saved:/)).toBeInTheDocument();
});

test("accreditation edits are submitted together and refresh the saved workspace", async () => {
  const input = { name: "Saved", signups: "" };
  const preview = { ...summary, athletes: [{ id: 4, name: "Alex", club: "North", weightGrams: 58200, admitted: true }] };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input, preview });
  vi.mocked(api.applySecretaryMandate).mockResolvedValue({ input, preview });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  await screen.findByRole("rowheader", { name: "Junior girls" });
  fireEvent.click(screen.getByRole("button", { name: "Accreditation" }));
  fireEvent.change(screen.getByRole("spinbutton", { name: "Weight for Alex" }), { target: { value: "59.5" } });
  fireEvent.change(screen.getByRole("textbox", { name: "Qualification for Alex" }), { target: { value: "1 dan" } });
  fireEvent.change(screen.getByRole("textbox", { name: "Document note for Alex" }), { target: { value: "Checked" } });
  fireEvent.click(screen.getByRole("button", { name: "Save corrections" }));
  expect(api.applySecretaryMandate).toHaveBeenCalledWith("4\t59.5\tyes\t1 dan\tChecked\tmandate\tyes");
  expect(await screen.findByText("Accreditation changes saved.")).toBeInTheDocument();
});


test("initial workspace loading does not expose an editable draft", async () => {
  let resolve!: (workspace: api.SecretaryWorkspace | null) => void;
  vi.mocked(api.loadSecretaryTournament).mockReturnValue(new Promise((done) => { resolve = done; }));
  render(<SecretaryScreen onOpened={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent("Loading");
  expect(screen.queryByRole("button", { name: "Load sample entries" })).toBeNull();
  expect(screen.queryByRole("button", { name: "New tournament" })).toBeNull();
  await act(async () => resolve({ input: { name: "Saved", signups: "" }, preview: summary }));
  expect(await screen.findByRole("rowheader", { name: "Junior girls" })).toBeInTheDocument();
  expect(screen.queryByText("Loading")).toBeNull();
});

test("initial workspace failure is visible and leaves a usable new draft", async () => {
  vi.mocked(api.loadSecretaryTournament).mockRejectedValue(new Error("unavailable"));
  render(<SecretaryScreen onOpened={vi.fn()} />);
  expect(await screen.findByRole("alert")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Load sample entries" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Open tournament" })).toBeEnabled();
});

test("leaving a roster draft requires confirmation and cancelling keeps its values", async () => {
  window.location.hash = "#/secretary";
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Load sample entries" }));
  fireEvent.click(screen.getByRole("button", { name: "Home" }));
  expect(screen.getByRole("dialog")).toHaveTextContent("Unsaved changes");
  expect(window.location.hash).toBe("#/secretary");
  fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  expect(screen.getByLabelText("Tournament name")).toHaveValue("City Cup training tournament");
  fireEvent.click(screen.getByRole("button", { name: "Home" }));
  fireEvent.click(screen.getByRole("button", { name: "Discard and continue" }));
  expect(window.location.hash).toBe("#/home");
});

test("cancelling the open-file picker after discard confirmation does not erase a draft", async () => {
  vi.mocked(api.openSecretaryTournament).mockResolvedValue(null);
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Load sample entries" }));
  fireEvent.click(screen.getByRole("button", { name: "Open tournament" }));
  expect(api.openSecretaryTournament).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Discard and continue" }));
  await vi.waitFor(() => expect(screen.getByRole("button", { name: "Open tournament" })).toBeEnabled());
  expect(screen.getByLabelText("Tournament name")).toHaveValue("City Cup training tournament");
  fireEvent.click(screen.getByRole("button", { name: "Open tournament" }));
  expect(screen.getByRole("dialog")).toBeInTheDocument();
});

test("pending mandate corrections survive cancelling a tab switch and discard only when confirmed", async () => {
  const preview = { ...summary, athletes: [{ id: 4, name: "Alex", club: "North", weightGrams: 58200, admitted: true }] };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input: { name: "Saved", signups: "" }, preview });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  await screen.findByRole("rowheader", { name: "Junior girls" });
  fireEvent.click(screen.getByRole("button", { name: "Accreditation" }));
  fireEvent.change(screen.getByRole("spinbutton", { name: "Weight for Alex" }), { target: { value: "59.5" } });
  fireEvent.click(screen.getByRole("button", { name: "Groups and draws" }));
  fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  expect(screen.getByRole("spinbutton", { name: "Weight for Alex" })).toHaveValue(59.5);
  fireEvent.click(screen.getByRole("button", { name: "Groups and draws" }));
  fireEvent.click(screen.getByRole("button", { name: "Discard and continue" }));
  fireEvent.click(screen.getByRole("button", { name: "Accreditation" }));
  expect(screen.getByRole("spinbutton", { name: "Weight for Alex" })).toHaveValue(58.2);
  expect(api.applySecretaryMandate).not.toHaveBeenCalled();
});

test("pending measured weights survive cancelled preview and tab navigation", async () => {
  const row: api.SecretarySignupRow = {
    rowNo: 7, fullName: "Alex", birthDate: "01.01.2010", sex: "M", sportQual: "", techQual: "1 dan",
    weight: "60", disciplines: "sparring", city: "", region: "", district: "", department: "", club: "Club",
    coach: "Coach", medical: "",
  };
  vi.mocked(api.previewSecretaryWorkbook).mockResolvedValue({
    sourceName: "entries.xlsx", sheets: [{ name: "Entries", rows: { 0: { 0: "Заявка ChampTKD — команда" } } }],
  });
  vi.mocked(api.importMappedSecretaryWorkbook).mockResolvedValue({ kind: "signup", data: [row] });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Import Excel entries" }));
  fireEvent.click(await screen.findByRole("button", { name: "Validate and add" }));
  const weight = await screen.findByRole("textbox", { name: /Measured weight, kg.*Alex/ });
  fireEvent.change(screen.getByLabelText("Tournament name"), { target: { value: "Cup" } });
  fireEvent.change(weight, { target: { value: "61.4" } });
  fireEvent.click(screen.getByRole("button", { name: "Create groups" }));
  fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  expect(weight).toHaveValue("61.4");
  fireEvent.click(screen.getByRole("button", { name: "Groups and draws" }));
  fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  expect(weight).toHaveValue("61.4");
  fireEvent.click(screen.getByRole("button", { name: "Groups and draws" }));
  fireEvent.click(screen.getByRole("button", { name: "Discard and continue" }));
  fireEvent.click(screen.getByRole("button", { name: "Entries" }));
  expect(screen.getByRole("textbox", { name: /Measured weight, kg.*Alex/ })).toHaveValue("60");
});

test("unsaved day plan remains after saving a separate mandate correction", async () => {
  const input = { name: "Saved", signups: "" };
  const preview = { ...summary, athletes: [{ id: 4, name: "Alex", club: "North", weightGrams: 58200, admitted: true }] };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input, preview });
  vi.mocked(api.applySecretaryMandate).mockResolvedValue({ input, preview });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  await screen.findByRole("rowheader", { name: "Junior girls" });
  fireEvent.click(screen.getByRole("button", { name: "Mats and day plan" }));
  fireEvent.change(screen.getByLabelText("Opening, min"), { target: { value: "25" } });
  fireEvent.click(screen.getByRole("button", { name: "Accreditation" }));
  fireEvent.change(screen.getByRole("spinbutton", { name: "Weight for Alex" }), { target: { value: "59.5" } });
  fireEvent.click(screen.getByRole("button", { name: "Save corrections" }));
  await screen.findByText("Accreditation changes saved.");
  fireEvent.click(screen.getByRole("button", { name: "Mats and day plan" }));
  expect(screen.getByLabelText("Opening, min")).toHaveValue(25);
  expect(screen.getByRole("button", { name: "Save day plan" })).toBeEnabled();
  fireEvent.click(screen.getByRole("button", { name: "Home" }));
  expect(screen.getByRole("dialog")).toHaveTextContent("Unsaved changes");
});

test("navigation stays disabled while a workspace operation is pending", async () => {
  let resolve!: (workspace: api.SecretaryWorkspace | null) => void;
  vi.mocked(api.openSecretaryTournament).mockReturnValue(new Promise((done) => { resolve = done; }));
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Open tournament" }));
  expect(screen.getByRole("button", { name: "Home" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Accreditation" })).toBeDisabled();
  await act(async () => resolve(null));
  expect(screen.getByRole("button", { name: "Home" })).toBeEnabled();
});

test("finds the current category by its edited code or name without changing the draw", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "", categoryCodes: { "2": "10214" } },
    preview: summary,
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  const search = await screen.findByRole("searchbox", { name: "Find a category by code or name" });
  for (const query of ["10214", "GIRLS"]) {
    fireEvent.change(search, { target: { value: query } });
    expect(screen.getByRole("rowheader", { name: "Junior girls" })).toBeVisible();
    expect(screen.queryByRole("rowheader", { name: "Junior boys" })).toBeNull();
  }
  fireEvent.change(search, { target: { value: "99999" } });
  expect(screen.getByText("No categories match your search.")).toBeVisible();
  fireEvent.change(search, { target: { value: "" } });
  expect(screen.getByRole("rowheader", { name: "Junior boys" })).toBeVisible();
  expect(api.saveSecretaryPlan).not.toHaveBeenCalled();
});

test("opening Groups accepts the saved code of a transferred category", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "", categoryCodes: { "1": "10101" }, matByDivision: { "1": 2 } },
    preview: { ...summary, divisions: [{ ...summary.divisions[0], code: "10101", mat: 2 }] },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  await screen.findByRole("rowheader", { name: "Junior boys" });
  expect(screen.queryByText("Correct the category codes before saving.")).not.toBeInTheDocument();

  fireEvent.change(screen.getByRole("spinbutton", { name: /Junior boys/ }), { target: { value: "3" } });
  expect(screen.getByText("Correct the category codes before saving.")).toBeVisible();
});

test("opening a different tournament clears the previous category search", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Old tournament", signups: "" },
    preview: { ...summary, divisions: [{ ...summary.divisions[0], name: "Old category" }] },
  });
  vi.mocked(api.openSecretaryTournament).mockResolvedValue({
    input: { name: "New tournament", signups: "" },
    preview: { ...summary, divisions: [{ ...summary.divisions[0], name: "New category" }] },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  const search = await screen.findByRole("searchbox", { name: "Find a category by code or name" });
  fireEvent.change(search, { target: { value: "Old category" } });
  fireEvent.click(screen.getByText("Tournament, backups and export", { selector: "summary" }));
  fireEvent.click(screen.getByRole("button", { name: "Open tournament" }));
  expect(await screen.findByRole("rowheader", { name: "New category" })).toBeVisible();
  expect(search).toHaveValue("");
});

test("journal collection reports partial success and clears after switching tournaments", async () => {
  const input = { name: "Saved", signups: "" };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({ input, preview: summary });
  vi.mocked(api.importSecretaryJournals)
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce({ imported: 4, alreadyPresent: 3, missing: 2, conflicts: 1, invalid: 1, issues: [{ division: 142, file: "bout-00001-1.jnl", kind: "conflict" }] });
  vi.mocked(api.openSecretaryTournament).mockResolvedValue({ input: { ...input, name: "Different cup" }, preview: summary });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByText("Tournament, backups and export"));
  fireEvent.click(screen.getByText("Backups and bout journals"));
  const importButton = screen.getByRole("button", { name: "Import mat journals" });
  await act(async () => { fireEvent.click(importButton); });
  expect(screen.queryByText("Already present")).not.toBeInTheDocument();
  await act(async () => { fireEvent.click(importButton); });
  const region = screen.getByText("Already present").closest("[aria-live]") as HTMLElement;
  expect(within(region).getByText("4")).toBeVisible();
  expect(within(region).getByText(/Keep the original mat folder/)).toBeVisible();
  fireEvent.click(screen.getByText("Files to check"));
  expect(screen.getByText("142/bout-00001-1.jnl")).toBeVisible();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open tournament" })); });
  expect(screen.queryByText("Already present")).not.toBeInTheDocument();
});

test("draft explains missing participants and keeps the entered name for correction", async () => {
  render(<SecretaryScreen onOpened={vi.fn()} />);
  const name = await screen.findByRole("textbox", { name: "Tournament name" });
  fireEvent.change(name, { target: { value: "Town cup" } });
  fireEvent.click(screen.getByRole("button", { name: "Create groups" }));
  expect(screen.getByRole("alert")).toHaveTextContent("Import entries");
  expect(name).toHaveValue("Town cup");
  expect(document.querySelector("textarea")).toHaveFocus();
  expect(api.previewSecretaryTournament).not.toHaveBeenCalled();
});

test("launch stays on the draft when the draw fails, then opens the selected live mat on retry", async () => {
  const opened = vi.fn();
  const prepared = { ...summary, divisions: [{ ...summary.divisions[0], mat: 2 }] };
  vi.mocked(api.prepareSecretaryTournament).mockRejectedValueOnce("secretary.errors.exists").mockResolvedValueOnce(prepared);
  render(<SecretaryScreen onOpened={opened} />);
  fireEvent.click(await screen.findByRole("button", { name: "Load sample entries" }));
  fireEvent.click(screen.getByRole("button", { name: "Create groups" }));
  fireEvent.click(await screen.findByRole("button", { name: "Assign to mats" }));
  fireEvent.click(screen.getByRole("button", { name: "Draw brackets and save" }));
  await screen.findByRole("alert");
  expect(screen.queryByRole("button", { name: "Open the mat" })).toBeNull();
  expect(api.openSecretaryMat).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Draw brackets and save" }));
  const launch = await screen.findByRole("button", { name: "Open the mat" });
  expect(screen.getByRole("button", { name: "Mat overview" })).toBeEnabled();
  expect(screen.getByRole("checkbox", { name: "Training handsets" })).not.toBeChecked();
  fireEvent.click(launch);
  await vi.waitFor(() => expect(opened).toHaveBeenCalledOnce());
  expect(api.openSecretaryMat).toHaveBeenCalledWith(2, false);
});

test("no assigned mats disables live launch and explains how to recover", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "" },
    preview: { ...summary, divisions: summary.divisions.map(d => ({ ...d, mat: 0 })) },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  expect(await screen.findByRole("button", { name: "Open the mat" })).toBeDisabled();
  expect(screen.getByText(/Assign a mat to a category/)).toBeVisible();
  expect(api.openSecretaryMat).not.toHaveBeenCalled();
});

test("remounting the same saved tournament restores the last clean tab and filters, while a different tournament resets them", async () => {
  const first = { input: { name: "Cup A", signups: "" }, preview: summary };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(first);
  const view1 = render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Mats and day plan" }));
  fireEvent.click(screen.getByText("Filters and formats", { selector: "summary" }));
  fireEvent.change(screen.getByRole("combobox", { name: "Filter by mat" }), { target: { value: "1" } });
  view1.unmount();

  const view2 = render(<SecretaryScreen onOpened={vi.fn()} />);
  expect(await screen.findByRole("button", { name: "Mats and day plan" })).toHaveAttribute("aria-current", "step");
  expect(screen.getByRole("combobox", { name: "Filter by mat" })).toHaveValue("1");
  view2.unmount();

  const second = { input: { name: "Cup B", signups: "" }, preview: summary };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(second);
  render(<SecretaryScreen onOpened={vi.fn()} />);
  expect(await screen.findByRole("button", { name: "Groups and draws" })).toHaveAttribute("aria-current", "step");
});

test("portable draft saves an empty new tournament without drawing", async () => {
  vi.mocked(api.saveSecretaryDraftFile).mockResolvedValue("cup.champ");
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Save draft .champ…" }));
  await screen.findByText("Draft saved to cup.champ");
  const payload = JSON.parse(vi.mocked(api.saveSecretaryDraftFile).mock.calls[0][0]);
  expect(payload).toMatchObject({ input: { name: "", signups: "" }, tab: "entries", preview: false });
  expect(api.prepareSecretaryTournament).not.toHaveBeenCalled();
});

test("portable draft reopens the plan and blocks a draw for missing mats and solo entries", async () => {
  const input = { name: "Cup", signups: "in progress", matByDivision: { "1": 0 }, extraMats: [2] };
  vi.mocked(api.openSecretaryTournament).mockResolvedValue({
    draftPath: "cup.champ", draftPayload: JSON.stringify({ input, tab: "plan", preview: true }),
  });
  vi.mocked(api.previewSecretaryTournament).mockResolvedValue({
    ...summary, divisions: [summary.divisions[0], { ...summary.divisions[1], athleteCount: 1 }],
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Open tournament" }));
  await screen.findByText(/Unassigned groups .*Junior boys/);
  expect(screen.getByText(/Single entries .*Junior girls/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Create mat 3" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Mats and day plan" })).toHaveAttribute("aria-current", "step");
  const draw = screen.getByRole("button", { name: "Draw brackets and save" });
  expect(draw).toBeDisabled();
  fireEvent.change(screen.getByRole("spinbutton", { name: "Mat for Junior boys" }), { target: { value: "2" } });
  expect(draw).toBeDisabled();
  expect(api.prepareSecretaryTournament).not.toHaveBeenCalled();
});

test("the draft button writes the whole category plan; it reopens with no browser cache", async () => {
  const input = {
    name: "Cup backup", signups: "test roster",
    categoryRules: "custom categories", extraMats: [2, 3],
    matByDivision: { "1": 1, "2": 2 }, orderByDivision: { "1": 4, "2": 7 },
    categoryCodes: { "1": "10101", "2": "10201" },
    groupEdits: [{ kind: "split", source: "1", entrants: [11, 12, 13] }],
    bracketEdits: [{ kind: "thirdPlace", group: "2", enabled: true }],
  };
  vi.mocked(api.openSecretaryTournament).mockResolvedValueOnce({
    draftPath: "original.champ", draftPayload: JSON.stringify({ input, tab: "plan", preview: true }),
  });
  vi.mocked(api.previewSecretaryTournament).mockResolvedValue(summary);
  vi.mocked(api.saveSecretaryDraftFile).mockResolvedValue("backup.champ");
  const first = render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Open tournament" }));
  await screen.findByText("Opened draft original.champ");
  fireEvent.change(screen.getByRole("spinbutton", { name: "Mat for Junior boys" }), { target: { value: "3" } });
  fireEvent.click(screen.getByRole("button", { name: "Save draft .champ…" }));
  await screen.findByText("Draft saved to backup.champ");
  const draftPayload = vi.mocked(api.saveSecretaryDraftFile).mock.calls[0][0];
  const savedInput = JSON.parse(draftPayload).input;
  expect(savedInput).toMatchObject({ ...input, matByDivision: { "1": 3, "2": 2 } });
  first.unmount();
  window.localStorage.clear();
  vi.mocked(api.openSecretaryTournament).mockResolvedValueOnce({ draftPath: "backup.champ", draftPayload });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Open tournament" }));
  await vi.waitFor(() => expect(api.previewSecretaryTournament).toHaveBeenLastCalledWith(savedInput));
  expect(await screen.findByRole("button", { name: "Mats and day plan" })).toHaveAttribute("aria-current", "step");
  expect(screen.getByRole("spinbutton", { name: "Mat for Junior boys" })).toHaveValue(3);
  expect(api.prepareSecretaryTournament).not.toHaveBeenCalled();
});

test("a draft withdrawal persists the selected bracket edit and retains the other mat plan", async () => {
  const input = {
    name: "Cup", signups: "in progress", matByDivision: { "1": 1, "2": 2 },
    categoryCodes: { "2": "A02" },
  };
  vi.mocked(api.openSecretaryTournament).mockResolvedValue({
    draftPath: "cup.champ", draftPayload: JSON.stringify({ input, tab: "groups", preview: true }),
  });
  vi.mocked(api.previewSecretaryTournament).mockResolvedValue({
    ...summary, divisions: [
      { ...summary.divisions[0], hasBracket: true, discipline: "sparring", entrants: [
        { id: 10, name: "Alex", participant: { Athlete: 1 } },
        { id: 11, name: "Sam", participant: { Athlete: 2 } },
      ] },
      { ...summary.divisions[1], mat: 2, code: "A02" },
    ],
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Open tournament" }));
  fireEvent.click(await screen.findByText("Edit groups and brackets", { selector: "summary" }));
  fireEvent.click(screen.getByRole("checkbox", { name: "Sam" }));
  fireEvent.click(screen.getByRole("button", { name: "Remove from bracket" }));
  await vi.waitFor(() => {
    const next = JSON.parse(window.localStorage.getItem("champtkd.secretaryDraft") ?? "{}");
    expect(next).toMatchObject({
      ...input, bracketEdits: [{ kind: "remove", group: "1", entrant: 11 }],
    });
  });
  expect(api.prepareSecretaryTournament).not.toHaveBeenCalled();
});
