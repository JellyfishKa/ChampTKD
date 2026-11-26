import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { exportSecretaryResultBrackets, getSecretaryResults, saveSecretaryReportOfficials, type SecretaryResults } from "../../api";
import { initI18n } from "../../i18n";
import { Results } from "../Results";

vi.mock("../../api");

const report: SecretaryResults = {
  tournament: "Example Cup",
  provisional: true,
  officials: { chiefJudge: "Judge First Middle", chiefSecretary: "Secretary First Middle" },
  divisions: [
    { id: "finished", label: "Junior sparring", code: "10101", state: "Finished", canExportBrackets: true, rows: [
      { id: "a", name: "Winner Example", club: "North", region: "North region", team: false, place: { Exact: 1 }, festivalMedals: 0 },
      { id: "b", name: "Bronze Example", club: "South", region: "South region", team: false, place: "SharedThird", festivalMedals: 0 },
    ] },
    { id: "unfinished", label: "Team tul", state: "Running", isFestival: true, rows: [
      { id: "t", name: "Example Team", club: "North", region: "North region", team: true, place: null, festivalMedals: 1 },
    ] },
  ],
  standings: [{ label: "North", medals: { gold: 1, silver: 0, bronze: 0, festival: 0 }, points: 5 }],
  standingsSettings: { level: "Club", order: "Medals", medalMinEntrants: 4, countFestivalMedals: false, points: [{ place: 1, points: 5 }] },
};

beforeEach(async () => {
  vi.resetAllMocks();
  await initI18n("en");
  vi.mocked(getSecretaryResults).mockResolvedValue(report);
});

test("shows unresolved places and provisional status without inventing a place for a team", async () => {
  render(<Results />);
  expect(screen.getByRole("status")).toHaveTextContent("Loading saved results");
  expect(screen.getByRole("button", { name: "Print / save PDF" })).toBeDisabled();
  await screen.findByRole("heading", { name: "Example Cup" });
  expect(screen.getByText(/^Provisional results/)).toBeInTheDocument();
  const team = screen.getByRole("rowheader", { name: "Example Team Team / pair" }).closest("tr")!;
  expect(within(team).getByText("Not decided")).toBeInTheDocument();
  expect(within(team).getByText("1")).toBeInTheDocument();
  expect(screen.getAllByRole("columnheader", { name: "Festival medals" })).toHaveLength(1);
  expect(screen.getByText("3 (shared)")).toBeInTheDocument();
});

test("selected-category preview and print contain the same saved snapshot", async () => {
  const print = vi.spyOn(window, "print").mockImplementation(() => {});
  render(<Results />);
  await screen.findByRole("heading", { name: "Example Cup" });
  fireEvent.change(screen.getByLabelText("Category"), { target: { value: "finished" } });
  expect(screen.queryByText("Example Team")).not.toBeInTheDocument();
  expect(screen.getByText("The selected categories are finished.")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Print / save PDF" }));
  const paper = screen.getByTestId("print-sheet");
  expect(within(paper).getByText("Winner Example")).toBeInTheDocument();
  expect(within(paper).getByText("10101")).toBeInTheDocument();
  expect(within(paper).queryByText("Example Team")).not.toBeInTheDocument();
  expect(within(paper).queryByRole("columnheader", { name: "Festival medals" })).not.toBeInTheDocument();
  expect(within(paper).getByText("Judge First Middle")).toBeInTheDocument();
  expect(within(paper).getByText("Secretary First Middle")).toBeInTheDocument();
  expect(within(paper).getByText("The selected categories are finished.")).toBeInTheDocument();
  expect(print).toHaveBeenCalledOnce();
  act(() => { window.dispatchEvent(new Event("afterprint")); });
  expect(screen.queryByTestId("print-sheet")).not.toBeInTheDocument();
  print.mockRestore();
});

test("standings show backend medal totals and the active threshold and festival policy", async () => {
  render(<Results />);
  await screen.findByRole("heading", { name: "Example Cup" });
  fireEvent.change(screen.getByLabelText("Report"), { target: { value: "standings" } });
  expect(screen.queryByLabelText("Category")).not.toBeInTheDocument();
  expect(screen.getByText(/Minimum category size for standings: 4 participants/)).toBeInTheDocument();
  expect(screen.getByText("Festival medals are excluded from the standings.")).toBeInTheDocument();
  const row = screen.getByRole("rowheader", { name: "North" }).closest("tr")!;
  expect(within(row).getAllByRole("cell").map((cell) => cell.textContent)).toEqual(["1", "0", "0", "0", "5"]);
  expect(screen.getByText(/^Provisional results/)).toBeInTheDocument();
});

test("ordinary standings omit the festival column and policy even when festival counting is enabled", async () => {
  vi.mocked(getSecretaryResults).mockResolvedValueOnce({
    ...report,
    divisions: [report.divisions[0]],
    standingsSettings: { ...report.standingsSettings, countFestivalMedals: true },
  });
  render(<Results />);
  await screen.findByRole("heading", { name: "Example Cup" });
  fireEvent.change(screen.getByLabelText("Report"), { target: { value: "standings" } });
  expect(screen.queryByRole("columnheader", { name: "Festival medals" })).not.toBeInTheDocument();
  expect(screen.queryByText(/Festival medals/)).not.toBeInTheDocument();
});

test("requires saved names and exports only the selected finished category", async () => {
  vi.mocked(getSecretaryResults).mockResolvedValueOnce({ ...report, officials: undefined });
  vi.mocked(saveSecretaryReportOfficials).mockResolvedValue(report.officials!);
  vi.mocked(exportSecretaryResultBrackets).mockResolvedValue(1);
  render(<Results />);
  await screen.findByRole("heading", { name: "Example Cup" });
  const exportButton = screen.getByRole("button", { name: "Export final brackets as PNG" });
  expect(exportButton).toBeDisabled();
  expect(screen.getByRole("button", { name: "Print / save PDF" })).toBeDisabled();
  fireEvent.change(screen.getByLabelText("Chief judge's full name"), { target: { value: "  Judge First Middle  " } });
  fireEvent.change(screen.getByLabelText("Chief secretary's full name"), { target: { value: "Secretary First Middle" } });
  expect(exportButton).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Save full names" }));
  await screen.findByText("The signatories were saved for this tournament.");
  expect(saveSecretaryReportOfficials).toHaveBeenCalledWith(report.officials);
  fireEvent.change(screen.getByLabelText("Category"), { target: { value: "unfinished" } });
  expect(exportButton).toBeDisabled();
  fireEvent.change(screen.getByLabelText("Category"), { target: { value: "finished" } });
  fireEvent.click(exportButton);
  await screen.findByText("Brackets saved: 1.");
  expect(exportSecretaryResultBrackets).toHaveBeenCalledExactlyOnceWith("finished");
});

test("a failed request offers a working refresh and does not print stale data", async () => {
  const error = vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(getSecretaryResults).mockRejectedValueOnce(new Error("read failed"));
  render(<Results />);
  await screen.findByRole("alert");
  expect(screen.getByRole("button", { name: "Print / save PDF" })).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Refresh results" }));
  await screen.findByRole("heading", { name: "Example Cup" });
  expect(getSecretaryResults).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  error.mockRestore();
});

test("empty reports say there are no categories and refresh drops stale category selection", async () => {
  render(<Results />);
  await screen.findByRole("heading", { name: "Example Cup" });
  fireEvent.change(screen.getByLabelText("Category"), { target: { value: "finished" } });
  vi.mocked(getSecretaryResults).mockResolvedValueOnce({ ...report, divisions: [], standings: [] });
  fireEvent.click(screen.getByRole("button", { name: "Refresh results" }));
  await screen.findByText("No categories in this tournament.");
  expect(screen.getByLabelText("Category")).toHaveValue("");
  expect(screen.queryByText("Winner Example")).not.toBeInTheDocument();
});
