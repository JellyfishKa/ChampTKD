import { fireEvent, render, screen } from "@testing-library/react";
import { getSecretaryStatistics, type SecretaryStatistics, type StatisticsRow } from "../../api";
import { initI18n } from "../../i18n";
import { Statistics } from "../Statistics";
import { emptyStatisticsFilters, filterStatistics, statisticsLeaders, summarizeStatistics } from "../statistics-data";

vi.mock("../../api");

const athlete: StatisticsRow = { id: "athlete:1", name: "Example Winner", team: false, athleteIds: ["1"], club: "North club", region: "North", federation: "Federation A",
  qualifications: [10], sportRanks: ["I"], medal: "Gold", festivalMedals: 0 };
const second: StatisticsRow = { ...athlete, id: "athlete:2", name: "Example Second", athleteIds: ["2"], club: "South club", region: "South", federation: "Federation B", qualifications: [5], sportRanks: ["II"], medal: "Silver" };
const team: StatisticsRow = { ...athlete, id: "team:1", name: "North Team", team: true, athleteIds: ["1", "2", "3", "4", "5"], qualifications: [5, 10], sportRanks: ["I", "II"], festivalMedals: 2 };
const report: SecretaryStatistics = { tournament: "Statistics Cup", categories: [
  { id: "one", code: "10101", label: "Junior sparring", state: "Finished", mat: 1, discipline: "sparring", rows: [athlete, second] },
  { id: "two", code: "10201", label: "Team tul", state: "Running", mat: 2, discipline: "tul", isFestival: true, rows: [team] },
  { id: "three", code: "20201", label: "Individual tul", state: "Finished", mat: 2, discipline: "tul", rows: [{ ...athlete, medal: "Bronze" }] },
] };

beforeEach(async () => { vi.resetAllMocks(); await initI18n("en"); vi.mocked(getSecretaryStatistics).mockResolvedValue(report); });

test("unique athletes, multiple participations and one medal per team are counted separately", () => {
  expect(summarizeStatistics(report.categories)).toEqual({ categories: 3, finished: 2, athletes: 5, participations: 4, teams: 1,
    medals: { gold: 2, silver: 1, bronze: 1, festival: 2 }, provisional: true });
  expect(statisticsLeaders(report.categories, "athlete")).toEqual([
    { id: "athlete:1", name: "Example Winner", gold: 1, silver: 0, bronze: 1, festival: 0 },
    { id: "athlete:2", name: "Example Second", gold: 0, silver: 1, bronze: 0, festival: 0 },
  ]);
  expect(statisticsLeaders(report.categories, "team")).toEqual([{ id: "team:1", name: "North Team", gold: 1, silver: 0, bronze: 0, festival: 2 }]);
});

test("filters combine category dates/mats/disciplines and actual affiliation", () => {
  expect(filterStatistics(report, { ...emptyStatisticsFilters, day: "2", mat: "2", discipline: "tul" }).map((category) => category.id)).toEqual(["three"]);
  const filtered = filterStatistics(report, { ...emptyStatisticsFilters, federation: "Federation B", region: "South", club: "South club", sportRank: "II" });
  expect(filtered.map((category) => category.id)).toEqual(["one"]);
  expect(filtered[0].rows.map((row) => row.id)).toEqual(["athlete:2"]);
  expect(filterStatistics(report, { ...emptyStatisticsFilters, state: "Drawn" })).toEqual([]);
});

test("the first day includes unnumbered categories, as in the day plan", () => {
  const unnumbered = { ...report.categories[2], code: null };
  const withUnnumbered = { ...report, categories: [...report.categories.slice(0, 2), unnumbered] };
  expect(filterStatistics(withUnnumbered, { ...emptyStatisticsFilters, day: "1" })).toHaveLength(3);
});

test("a team matches a member qualification but contradictory belt and qualification do not match", () => {
  const filtered = filterStatistics(report, { ...emptyStatisticsFilters, belt: "gup", qualification: "5" });
  expect(filtered.flatMap((category) => category.rows.map((row) => row.id))).toEqual(["athlete:2", "team:1"]);
  expect(summarizeStatistics(filtered).medals).toEqual({ gold: 1, silver: 1, bronze: 0, festival: 2 });
  expect(filterStatistics(report, { ...emptyStatisticsFilters, belt: "dan", qualification: "5" })).toEqual([]);
});

test("leaders use medal ordering without points or splitting team medals across members", () => {
  expect(statisticsLeaders(report.categories, "federation")).toEqual([
    { id: "federation a", name: "Federation A", gold: 2, silver: 0, bronze: 1, festival: 2 },
    { id: "federation b", name: "Federation B", gold: 0, silver: 1, bronze: 0, festival: 0 },
  ]);
});

test("affiliation spelling whitespace and case do not split leaders or filters", () => {
  const mixed = [{ ...report.categories[0], rows: [athlete, { ...second, club: " north   club ", federation: " federation a " }] }];
  expect(statisticsLeaders(mixed, "club")).toEqual([{ id: "north club", name: "North club", gold: 1, silver: 1, bronze: 0, festival: 0 }]);
  expect(filterStatistics({ tournament: "Cup", categories: mixed }, { ...emptyStatisticsFilters, federation: "Federation A" })[0].rows).toHaveLength(2);
});

test("filter controls update the category list and reset restores the selection", async () => {
  render(<Statistics />);
  expect(screen.getByRole("status")).toHaveTextContent("Loading statistics");
  await screen.findByText("Statistics Cup");
  expect(screen.getByText(/This is not the official team standings/)).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Federation"), { target: { value: "Federation B" } });
  expect(screen.queryByRole("rowheader", { name: "Team tul" })).not.toBeInTheDocument();
  expect(screen.getByRole("rowheader", { name: "Junior sparring" })).toBeInTheDocument();
  expect(screen.queryByRole("columnheader", { name: "Festival medals" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
  expect(screen.getByRole("rowheader", { name: "Team tul" })).toBeInTheDocument();
  expect(screen.getByRole("columnheader", { name: "Festival medals" })).toBeInTheDocument();
  expect(screen.getByLabelText("Federation")).toHaveValue("");
  fireEvent.change(screen.getByLabelText("Show leaders by"), { target: { value: "athlete" } });
  expect(screen.getByText(/Team medals are not added to each member/)).toBeInTheDocument();
  expect(screen.getByRole("rowheader", { name: "Example Winner" })).toBeInTheDocument();
  expect(screen.queryByRole("rowheader", { name: "North Team" })).not.toBeInTheDocument();
});

test("empty filters explain the result and a failed request can be retried", async () => {
  const error = vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(getSecretaryStatistics).mockRejectedValueOnce(new Error("missing"));
  render(<Statistics />);
  await screen.findByRole("alert");
  fireEvent.click(screen.getByRole("button", { name: "Refresh statistics" }));
  await screen.findByText("Statistics Cup");
  fireEvent.change(screen.getByLabelText("Category state"), { target: { value: "Draft" } });
  expect(screen.getByText("No categories match these filters.")).toBeInTheDocument();
  expect(screen.queryByText("Example Winner")).not.toBeInTheDocument();
  error.mockRestore();
});
