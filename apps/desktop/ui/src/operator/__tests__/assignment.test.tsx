import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import {
  assignHostCategory, cancelHostCategoryAssignment, getHostCategoryOverview, saveHostCategoryFormat,
  type HostCategoryOverview,
} from "../../api";
import type { DivisionRow } from "../../lib/view";
import { HostCategoryAssignments } from "../HostCategoryAssignments";

vi.mock("../../api", () => ({
  getHostCategoryOverview: vi.fn(),
  assignHostCategory: vi.fn(),
  cancelHostCategoryAssignment: vi.fn(),
  saveHostCategoryFormat: vi.fn(),
}));

const overview: HostCategoryOverview = {
  currentMat: 1,
  mats: [
    { mat: 1, categories: 1, participants: 2 },
    { mat: 2, categories: 1, participants: 3 },
  ],
  divisions: [
    {
      id: 1, label: "First tul", mat: 1, participants: 2, started: false, onBoard: false,
      state: "Drawn", boutFormat: { kind: "tul", tuls: 1 }, formatLocked: false,
    },
    {
      id: 2, label: "Other category", mat: 2, participants: 3, started: true, onBoard: false,
      state: "Running", boutFormat: null, formatLocked: true,
    },
    {
      id: 3, label: "Waiting sparring", mat: null, participants: 2, started: false, onBoard: false,
      state: "Drawn", boutFormat: { kind: "sparring", rounds: 2, roundSeconds: 90 }, formatLocked: false,
    },
  ],
};
const local: DivisionRow = {
  id: 1, label: "First tul", state: "Drawn", played: 0, bouts: 1, scored: false, selected: false, onBoard: false,
};

beforeAll(async () => { await initI18n("en"); });
beforeEach(() => {
  vi.mocked(getHostCategoryOverview).mockResolvedValue(structuredClone(overview));
  vi.mocked(assignHostCategory).mockResolvedValue(structuredClone(overview));
  vi.mocked(cancelHostCategoryAssignment).mockResolvedValue();
  vi.mocked(saveHostCategoryFormat).mockResolvedValue(structuredClone(overview));
});
afterEach(() => { cleanup(); vi.clearAllMocks(); });

function view(rows = [local], onPick = vi.fn()) {
  render(<HostCategoryAssignments rows={rows} onPick={onPick} />);
  return onPick;
}
async function openHead() {
  return screen.findByRole("navigation", { name: "Tournament categories" });
}
function selectAction(label: string) {
  fireEvent.click(screen.getByRole("menuitem", { name: label }));
}
function openFolder(name: string) {
  const summary = screen.getByText(name, { selector: "summary > span" }).closest("summary")!;
  fireEvent.click(summary);
  return summary.closest("details")!;
}

it("hides head-only controls on a client and keeps its original queue", async () => {
  vi.mocked(getHostCategoryOverview).mockResolvedValue(null);
  const pick = view();
  await waitFor(() => expect(getHostCategoryOverview).toHaveBeenCalled());
  expect(screen.queryByText("Mats and participant counts")).toBeNull();
  const row = screen.getByRole("button", { name: /First tul/ });
  fireEvent.contextMenu(row);
  expect(screen.queryByRole("menu")).toBeNull();
  fireEvent.click(row);
  expect(pick).toHaveBeenCalledWith(local);
});

it("opens another mat independently and never starts its category on the head", async () => {
  const pick = view();
  const sidebar = await openHead();
  const localFolder = within(sidebar).getByText("Current mat").closest("details")!;
  expect(localFolder).toHaveAttribute("open");
  const remoteFolder = openFolder("Mat 2");
  expect(remoteFolder).toHaveAttribute("open");
  fireEvent.contextMenu(within(remoteFolder).getByRole("button", { name: /Other category/ }));
  expect(screen.queryByRole("menuitem", { name: "Open to conduct" })).toBeNull();
  expect(pick).not.toHaveBeenCalled();
  expect(localFolder).toHaveAttribute("open");
});

it("assigns a category from the unassigned folder to a chosen mat", async () => {
  view([]);
  await openHead();
  const unassigned = openFolder("Unassigned");
  fireEvent.click(within(unassigned).getByRole("button", { name: /Waiting sparring/ }));
  selectAction("Assign to a mat…");
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "2" } });
  fireEvent.click(screen.getByRole("button", { name: "Apply / retry" }));
  await waitFor(() => expect(assignHostCategory).toHaveBeenCalledWith(3, 2, false, null, undefined));
});

it("requires confirmation for a started category and cancels a pending release", async () => {
  view([]);
  fireEvent.click(await screen.findByRole("button", { name: "Mats and participant counts" }));
  const dialog = within(screen.getByRole("dialog", { name: "Category assignments" }));
  fireEvent.click(dialog.getByText("All categories by mat"));
  fireEvent.click(dialog.getByRole("button", { name: /Other category/ }));
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "0" } });
  expect(screen.getByRole("button", { name: "Apply / retry" })).toBeDisabled();
  fireEvent.click(screen.getByRole("checkbox"));
  vi.mocked(assignHostCategory).mockRejectedValue("operator.assignment.waiting");
  fireEvent.click(screen.getByRole("button", { name: "Apply / retry" }));
  await screen.findByText(/Waiting for the previous mat/);
  expect(assignHostCategory).toHaveBeenCalledWith(2, null, true, 2, undefined);
  expect(screen.getByRole("combobox")).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(cancelHostCategoryAssignment).toHaveBeenCalledWith(2));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("supports keyboard context menu, Escape and opening the local category", async () => {
  const pick = view();
  await openHead();
  const row = screen.getByRole("button", { name: /^First tul/ });
  row.focus();
  fireEvent.keyDown(row, { key: "F10", shiftKey: true });
  const items = within(screen.getByRole("menu")).getAllByRole("menuitem");
  expect(items[0]).toHaveFocus();
  fireEvent.keyDown(items[0], { key: "ArrowDown" });
  expect(items[1]).toHaveFocus();
  fireEvent.keyDown(items[1], { key: "Escape" });
  expect(screen.queryByRole("menu")).toBeNull();
  expect(row).toHaveFocus();
  fireEvent.click(screen.getByRole("button", { name: "Actions for category First tul" }));
  selectAction("Open to conduct");
  expect(pick).toHaveBeenCalledExactlyOnceWith(local);
});

it("prefills the current format and updates only the category chosen from its menu", async () => {
  view();
  fireEvent.click(await screen.findByRole("button", { name: "Actions for category First tul" }));
  selectAction("Change format…");
  const dialog = screen.getByRole("dialog", { name: "Category format" });
  const tuls = within(dialog).getByRole("combobox");
  expect(tuls).toHaveValue("1");
  fireEvent.change(tuls, { target: { value: "2" } });
  fireEvent.click(within(dialog).getByRole("button", { name: /Save/ }));
  await waitFor(() => expect(saveHostCategoryFormat).toHaveBeenCalledExactlyOnceWith(1, { kind: "tul", tuls: 2 }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("blocks editing a category already on the board", async () => {
  view([{ ...local, onBoard: true }]);
  fireEvent.click(await screen.findByRole("button", { name: "Actions for category First tul" }));
  selectAction("Change format…");
  const dialog = screen.getByRole("dialog", { name: "Category format" });
  expect(within(dialog).getByRole("alert")).toHaveTextContent("Finish or clear the bout on the board first.");
  expect(within(dialog).queryByRole("button", { name: /Save/ })).toBeNull();
  expect(saveHostCategoryFormat).not.toHaveBeenCalled();
});

it("keeps a short menu and shows the load of all 50 destinations in the picker", async () => {
  const many = structuredClone(overview);
  many.mats = Array.from({ length: 50 }, (_, i) => ({ mat: i + 1, categories: i, participants: i * 2 }));
  vi.mocked(getHostCategoryOverview).mockResolvedValue(many);
  view();
  fireEvent.click(await screen.findByRole("button", { name: "Actions for category First tul" }));
  expect(screen.queryByRole("menuitem", { name: /^Move to mat / })).toBeNull();
  selectAction("Move to another mat…");
  expect(screen.getByRole("option", { name: /Mat 50 · Categories 49 · Participants 98/ })).toHaveValue("50");
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "50" } });
  fireEvent.click(screen.getByRole("button", { name: "Apply / retry" }));
  await waitFor(() => expect(assignHostCategory).toHaveBeenCalledWith(1, 50, false, 1, undefined));
});

async function moveToSecondMat() {
  const moved = structuredClone(overview);
  moved.divisions[0].mat = 2;
  moved.divisions[0].assignmentRevision = "first-move";
  vi.mocked(assignHostCategory).mockResolvedValueOnce(moved);
  view();
  fireEvent.click(await screen.findByRole("button", { name: "Actions for category First tul" }));
  selectAction("Move to mat 2");
  const button = await screen.findByRole("button", { name: "Undo move" });
  expect(assignHostCategory).toHaveBeenCalledWith(1, 2, false, 1);
  return button;
}

it("checks the expected mat and shows conflicts even outside the dialog", async () => {
  const button = await moveToSecondMat();
  vi.mocked(assignHostCategory).mockRejectedValueOnce("operator.assignment.stale");
  fireEvent.click(button);
  expect(await screen.findByRole("alert")).toHaveTextContent("The assignment has changed");
  await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Mat 1"));
  expect(assignHostCategory).toHaveBeenLastCalledWith(1, 1, false, 2, "first-move");
  expect(screen.queryByRole("button", { name: "Undo move" })).toBeNull();
});

it("invalidates the undo if a fresh overview has the same mat but a different revision", async () => {
  await moveToSecondMat();
  const updated = structuredClone(overview);
  updated.divisions[0].mat = 2;
  updated.divisions[0].assignmentRevision = "later-move";
  vi.mocked(getHostCategoryOverview).mockResolvedValue(updated);
  openFolder("Mat 2");
  expect(await screen.findByRole("alert")).toHaveTextContent("The assignment has changed");
  expect(screen.queryByRole("button", { name: "Undo move" })).toBeNull();
  expect(assignHostCategory).toHaveBeenCalledTimes(1);
});

it("lets the operator cancel an undo that awaits LAN release", async () => {
  const button = await moveToSecondMat();
  const moved = structuredClone(overview);
  moved.divisions[0].mat = 2;
  moved.divisions[0].assignmentRevision = "first-move";
  vi.mocked(getHostCategoryOverview).mockResolvedValue(moved);
  vi.mocked(assignHostCategory).mockRejectedValueOnce("operator.assignment.waiting");
  fireEvent.click(button);
  expect(await screen.findByRole("alert")).toHaveTextContent("Waiting for the previous mat");
  expect(screen.getByRole("combobox")).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(cancelHostCategoryAssignment).toHaveBeenCalledWith(1));
});

it("formats unassign notice cleanly and refreshes overview while waiting", async () => {
  const unassigned = structuredClone(overview);
  unassigned.divisions[0].mat = null;
  unassigned.divisions[0].assignmentRevision = "unassigned-move";
  vi.mocked(assignHostCategory).mockResolvedValueOnce(unassigned);
  view();
  fireEvent.click(await screen.findByRole("button", { name: "Actions for category First tul" }));
  selectAction("Unassign from mat…");
  fireEvent.click(screen.getByRole("button", { name: "Apply / retry" }));
  const status = await screen.findByRole("status");
  expect(status).toHaveTextContent('Unassigned "First tul"');
  expect(status).not.toHaveTextContent("mat Unassigned");
});
