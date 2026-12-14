import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { initI18n } from "../../i18n";
import {
  assignHostCategory, cancelHostCategoryAssignment, getHostCategoryOverview,
  type HostCategoryOverview, type SecretaryDivision,
} from "../../api";
import TransferCategory from "../TransferCategory";

vi.mock("../../api", () => ({
  assignHostCategory: vi.fn(), cancelHostCategoryAssignment: vi.fn(), getHostCategoryOverview: vi.fn(),
}));

const division: SecretaryDivision = {
  id: "manual-7", code: "10101", name: "Tul", mat: 1, athleteCount: 2, boutCount: 1,
};
const overview: HostCategoryOverview = {
  currentMat: null,
  divisions: [{
    id: 7, secretary: { key: "manual-7", version: "file-and-assignment" },
    assignmentRevision: "r1", label: "10101 · Tul", mat: 1, participants: 2,
    started: false, state: "Drawn", onBoard: false, boutFormat: null, formatLocked: true,
  }],
  mats: [{ mat: 1, categories: 1, participants: 2 }, { mat: 2, categories: 0, participants: 0 }],
};
const apply = () => screen.getByRole("button", { name: "Apply" });
async function open(plan = overview) {
  vi.mocked(getHostCategoryOverview).mockResolvedValue(plan);
  const onClose = vi.fn();
  const onSaved = vi.fn();
  render(<TransferCategory division={division} onClose={onClose} onSaved={onSaved} />);
  await waitFor(() => expect(getHostCategoryOverview).toHaveBeenCalledWith(true));
  return { onClose, onSaved };
}
beforeAll(async () => { await initI18n("en"); });
afterEach(() => { cleanup(); vi.resetAllMocks(); });

it("transfers by secretary key with no local mat, keeping the version until release", async () => {
  const { onSaved } = await open();
  const select = await screen.findByRole("combobox");
  expect(apply()).toBeDisabled();
  fireEvent.change(select, { target: { value: "2" } });
  vi.mocked(assignHostCategory).mockRejectedValueOnce("operator.assignment.waiting").mockResolvedValueOnce(overview);
  fireEvent.click(apply());
  expect(await screen.findByText(/Waiting for the previous mat/)).toBeInTheDocument();
  expect(select).toBeDisabled();
  expect(onSaved).not.toHaveBeenCalled();
  expect(assignHostCategory).toHaveBeenCalledWith(7, 2, false, 1, "r1", "file-and-assignment");
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  const moved = structuredClone(overview);
  moved.divisions[0].mat = 2;
  moved.divisions[0].assignmentRevision = "r2";
  moved.divisions[0].transfer = { seq: 1, atMs: 2000, requestedBy: 0, fromMat: 1, toMat: 2, previousRevision: "r1", revision: "r2" };
  vi.mocked(getHostCategoryOverview).mockResolvedValue(moved);
  await waitFor(() => expect(onSaved).toHaveBeenCalledOnce(), { timeout: 3500 });
  expect(assignHostCategory).toHaveBeenCalledOnce();
});

it("requires confirmation for an existing result and cancels its pending move on Escape", async () => {
  const plan = structuredClone(overview);
  plan.divisions[0].started = true;
  const { onClose, onSaved } = await open(plan);
  fireEvent.change(await screen.findByRole("combobox"), { target: { value: "0" } });
  expect(apply()).toBeDisabled();
  fireEvent.click(screen.getByRole("checkbox"));
  vi.mocked(assignHostCategory).mockRejectedValueOnce("operator.assignment.waiting");
  fireEvent.click(apply());
  await screen.findByText(/Waiting for the previous mat/);
  expect(assignHostCategory).toHaveBeenCalledWith(7, null, true, 1, "r1", "file-and-assignment");
  fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
  await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  expect(cancelHostCategoryAssignment).toHaveBeenCalledWith(7, "file-and-assignment");
  expect(onSaved).not.toHaveBeenCalled();
});

it.each(["client", "board", "wrong key", "changed assignment"])("blocks the move for %s", async reason => {
  const plan = structuredClone(overview);
  if (reason === "client") plan.client = true;
  if (reason === "board") plan.divisions[0].onBoard = true;
  if (reason === "wrong key") plan.divisions[0].secretary!.key = "different";
  if (reason === "changed assignment") plan.divisions[0].mat = 2;
  await open(plan);
  await screen.findByRole("alert");
  expect(apply()).toBeDisabled();
  expect(assignHostCategory).not.toHaveBeenCalled();
});

it("does not adopt a newer assignment version while waiting", async () => {
  const { onSaved, onClose } = await open();
  fireEvent.change(await screen.findByRole("combobox"), { target: { value: "2" } });
  const next = structuredClone(overview);
  next.divisions[0].secretary!.version = "another-file-or-assignment";
  vi.mocked(getHostCategoryOverview).mockResolvedValue(next);
  vi.mocked(assignHostCategory).mockRejectedValueOnce("operator.assignment.waiting");
  fireEvent.click(apply());
  expect(await screen.findByRole("alert")).toHaveTextContent("The assignment has changed");
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(onClose).toHaveBeenCalledOnce();
  expect(cancelHostCategoryAssignment).not.toHaveBeenCalled();
  expect(onSaved).not.toHaveBeenCalled();
});
