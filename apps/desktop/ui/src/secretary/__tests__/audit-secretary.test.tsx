import { render, screen, within, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { initI18n } from "../../i18n";
import type { SecretarySummary, SecretaryWorkspace } from "../../api";
import SecretaryScreen from "../SecretaryScreen";

// Keep the real API adapter: mocking api.ts concealed dropped IPC fields.
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({ ...await importOriginal<typeof import("@tauri-apps/api/core")>(), invoke: vi.fn() }));
const summary: SecretarySummary = { athleteCount: 4, clubCount: 2, divisionCount: 2, boutCount: 2, divisions: [
  { id: "one", name: "Junior boys", athleteCount: 2, boutCount: 1, mat: 1 },
  { id: "two", name: "Junior girls", athleteCount: 2, boutCount: 1, mat: 1 },
] };
let workspace: SecretaryWorkspace | null;
let prepareFails: boolean;
let planFails: boolean;
const calls = (command: string) => vi.mocked(invoke).mock.calls.filter(([name]) => name === command);
beforeEach(async () => {
  window.sessionStorage.clear();
  window.localStorage.clear();
  vi.resetAllMocks(); await initI18n("en"); workspace = null; prepareFails = false; planFails = false;
  window.location.hash = "#/secretary";
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "secretary_load") return workspace;
    if (command === "secretary_open_tournament") return null;
    if (command === "secretary_registered_workbooks") return [];
    if (command === "secretary_preview") return summary;
    if (command === "secretary_export_vk_coach") return "C:/Exports/VK coach package";
    if (command === "secretary_prepare") { if (prepareFails) throw "secretary.errors.failed"; return summary; }
    if (command === "secretary_save_plan") {
      if (planFails) throw "secretary.errors.failed";
      return { input: { ...workspace?.input, ...(args as { plan: object }).plan }, preview: summary };
    }
    if (command === "secretary_statistics") return { tournament: "Audit Cup", categories: [
      { id: "a", code: "10101", label: "North category", state: "Finished", mat: 1, discipline: "sparring", rows: [{ id: "athlete:1", name: "North winner", team: false, athleteIds: ["1"], club: "North", region: "North", federation: "A", qualifications: [10], sportRanks: [], medal: "Gold", festivalMedals: 0 }] },
      { id: "b", code: "20201", label: "South category", state: "Running", mat: 2, discipline: "tul", rows: [{ id: "athlete:2", name: "South athlete", team: false, athleteIds: ["2"], club: "South", region: "South", federation: "B", qualifications: [5], sportRanks: [], medal: null, festivalMedals: 0 }] },
    ] };
    throw new Error(`Unexpected IPC command: ${command}`);
  });
});
async function draft() {
  const user = userEvent.setup(); render(<SecretaryScreen onOpened={vi.fn()} />);
  await user.click(await screen.findByRole("button", { name: "Load sample entries" })); return user;
}
async function saved(codes: Record<string, string> = {}) {
  workspace = { input: { name: "Audit Cup", signups: "existing", categoryCodes: codes }, preview: summary };
  const user = userEvent.setup(); render(<SecretaryScreen onOpened={vi.fn()} />);
  await screen.findByRole("rowheader", { name: "Junior boys" }); return user;
}

test("VK bot export invokes the package picker and announces the output path", async () => {
  const user = await saved();
  await user.click(screen.getByText("Export brackets and protocols", { selector: "summary" }));
  await user.click(screen.getByRole("button", { name: "VK bot package" }));
  const notice = await screen.findByText("VK bot package saved to C:/Exports/VK coach package");
  expect(notice).toHaveAttribute("role", "status");
  expect(calls("secretary_export_vk_coach")).toEqual([["secretary_export_vk_coach"]]);
});

test("audit: cancelling a draft transition and then cancelling the file picker preserves draft and its guard", async () => {
  const user = await draft();
  await user.click(screen.getByRole("button", { name: "Open tournament" }));
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Keep editing" }));
  expect(calls("secretary_open_tournament")).toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "Open tournament" }));
  await user.click(screen.getByRole("button", { name: "Discard and continue" }));
  await waitFor(() => expect(calls("secretary_open_tournament")).toHaveLength(1));
  expect(screen.getByLabelText("Tournament name")).toHaveValue("City Cup training tournament");
  await user.click(screen.getByRole("button", { name: "Home" }));
  expect(screen.getByRole("dialog")).toHaveTextContent("Unsaved changes");
  expect(window.location.hash).toBe("#/secretary");
});

test("audit: failed draw save retains group edits and dirty guard for a retry", async () => {
  const user = await draft(); prepareFails = true;
  await user.click(screen.getByRole("button", { name: "Create groups" }));
  await screen.findByRole("rowheader", { name: "Junior boys" });
  await user.click(screen.getByText("Edit groups and brackets", { selector: "summary" }));
  await user.click(screen.getByRole("button", { name: "Merge groups" }));
  await user.click(screen.getByRole("button", { name: "Draw brackets and save" }));
  await screen.findByRole("alert");
  expect(calls("secretary_prepare")[0][1]).toEqual(expect.objectContaining({ input: expect.objectContaining({ groupEdits: [{ kind: "merge", source: "one", target: "two", override: false }] }) }));
  await user.click(screen.getByRole("button", { name: "Home" }));
  await user.click(screen.getByRole("button", { name: "Keep editing" }));
  prepareFails = false;
  await user.click(screen.getByRole("button", { name: "Draw brackets and save" }));
  await screen.findByRole("button", { name: "Open the mat" });
  expect(calls("secretary_prepare")[1][1]).toEqual(calls("secretary_prepare")[0][1]);
});

test("audit: category code changes reach the save-plan IPC payload", async () => {
  const user = await saved();
  await user.click(screen.getByRole("button", { name: "Mats and day plan" }));
  await user.type(screen.getByLabelText("Code for Junior boys"), "10101");
  await user.click(screen.getByRole("button", { name: "Save day plan" }));
  await waitFor(() => expect(calls("secretary_save_plan")).toHaveLength(1));
  expect(calls("secretary_save_plan")[0][1]).toEqual(expect.objectContaining({ plan: expect.objectContaining({ categoryCodes: { one: "10101" } }) }));
});

test("audit: changing a coded category mat explains the blocked save on the same page", async () => {
  const user = await saved({ one: "10101" });
  await user.clear(screen.getByLabelText("Mat for Junior boys"));
  await user.type(screen.getByLabelText("Mat for Junior boys"), "2");
  expect(screen.getByRole("button", { name: "Save day plan" })).toBeDisabled();
  expect(screen.queryByRole("alert")).toBeInTheDocument();
});

test("audit: replacing mat number using clear and type does not append the old mat", async () => {
  const user = await saved();
  const field = screen.getByLabelText("Mat for Junior boys");
  await user.clear(field); await user.type(field, "2");
  expect(field).toHaveValue(2);
});

test("audit: failed plan save retains the draft and leaving still needs confirmation", async () => {
  const user = await saved(); planFails = true;
  await user.click(screen.getByRole("button", { name: "Mats and day plan" }));
  await user.clear(screen.getByLabelText("Opening, min")); await user.type(screen.getByLabelText("Opening, min"), "25");
  await user.click(screen.getByRole("button", { name: "Save day plan" }));
  await screen.findByRole("alert"); expect(screen.getByLabelText("Opening, min")).toHaveValue(25);
  await user.click(screen.getByRole("button", { name: "Home" }));
  expect(screen.getByRole("dialog")).toHaveTextContent("Unsaved changes");
  await user.click(screen.getByRole("button", { name: "Keep editing" }));
  planFails = false; await user.click(screen.getByRole("button", { name: "Save day plan" }));
  await screen.findByRole("button", { name: "Open the mat" });
  expect(calls("secretary_save_plan")[1][1]).toEqual(calls("secretary_save_plan")[0][1]);
});

test("audit: replacing a populated roster with TSV asks before discarding the existing entries", async () => {
  const user = await draft();
  const file = new File(["Replacement\tClub\t2010\tM\t50"], "replacement.tsv", { type: "text/tab-separated-values" });
  Object.defineProperty(file, "text", { value: async () => "Replacement\tClub\t2010\tM\t50" });
  await user.upload(screen.getByLabelText("Or choose a TSV file"), file);
  expect(screen.queryByRole("dialog")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Keep editing" }));
  expect((screen.getByLabelText("Athlete list") as HTMLTextAreaElement).value).toContain("Alisa");
  await user.upload(screen.getByLabelText("Or choose a TSV file"), file);
  await user.click(screen.getByRole("button", { name: "Discard and continue" }));
  expect(screen.getByLabelText("Athlete list")).toHaveValue("Replacement\tClub\t2010\tM\t50");
});

test("audit: saved statistics filters combine, show no matches and clear without reloading IPC", async () => {
  const user = await saved();
  await user.click(screen.getByRole("button", { name: "Statistics" }));
  await screen.findByRole("rowheader", { name: "North category" });
  await user.selectOptions(screen.getByLabelText("Federation"), "B");
  expect(screen.queryByRole("rowheader", { name: "North category" })).not.toBeInTheDocument();
  expect(screen.getByRole("rowheader", { name: "South category" })).toBeInTheDocument();
  await user.selectOptions(screen.getByLabelText("Category state"), "Finished");
  expect(screen.getByText("No categories match these filters.")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Clear filters" }));
  expect(screen.getByRole("rowheader", { name: "North category" })).toBeInTheDocument();
  expect(screen.getByRole("rowheader", { name: "South category" })).toBeInTheDocument();
  expect(calls("secretary_statistics")).toHaveLength(1);
});

test("audit: unapplied category editor is guarded and an explicit new draft clears its local changes", async () => {
  const user = await draft();
  await user.selectOptions(screen.getByLabelText("Category template"), "custom");
  await user.click(screen.getByRole("button", { name: "Add category rule" }));
  await user.type(screen.getByLabelText("Category name 1"), "Unsaved custom rule");
  expect(screen.getByRole("button", { name: "Create groups" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Groups and draws" }));
  await user.click(screen.getByRole("button", { name: "Keep editing" }));
  expect(screen.getByLabelText("Category name 1")).toHaveValue("Unsaved custom rule");
  await user.click(screen.getByRole("button", { name: "New tournament" }));
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "New tournament" }));
  expect(screen.queryByLabelText("Category name 1")).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Create groups" })).toBeEnabled();
});
