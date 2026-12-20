import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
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
afterEach(() => { cleanup(); vi.useRealTimers(); vi.resetAllMocks(); });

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

it.each(["onBoard", "revision", "version"] as const)("rechecks a ready move while the dialog is open: %s", async change => {
  vi.useFakeTimers();
  const next = structuredClone(overview);
  if (change === "onBoard") next.divisions[0].onBoard = true;
  if (change === "revision") next.divisions[0].assignmentRevision = "new-revision";
  if (change === "version") next.divisions[0].secretary!.version = "another-file-or-assignment";
  vi.mocked(getHostCategoryOverview).mockResolvedValueOnce(overview).mockResolvedValue(next);

  await act(async () => { render(<TransferCategory division={division} onClose={vi.fn()} onSaved={vi.fn()} />); });
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "2" } });
  expect(apply()).toBeEnabled();

  await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
  expect(screen.getByRole("alert")).toBeInTheDocument();
  expect(apply()).toBeDisabled();
  fireEvent.click(apply());
  expect(assignHostCategory).not.toHaveBeenCalled();
  if (change === "onBoard") {
    vi.mocked(getHostCategoryOverview).mockResolvedValue(overview);
    await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
    expect(apply()).toBeEnabled();
  } else {
    expect(screen.getByRole("alert")).toHaveTextContent("The assignment has changed");
    await act(async () => { await vi.advanceTimersByTimeAsync(6000); });
    expect(getHostCategoryOverview).toHaveBeenCalledTimes(2);
  }
});

it("serializes reads across category changes and stops after unmount", async () => {
  vi.useFakeTimers();
  const other = { ...division, id: "manual-8", code: "10102" };
  const newer = structuredClone(overview);
  newer.divisions[0].id = 8;
  newer.divisions[0].secretary = { key: other.id, version: "second-version" };
  newer.divisions[0].label = "10102 · Tul";
  let finishOld!: (value: HostCategoryOverview) => void;
  const old = new Promise<HostCategoryOverview>(resolve => { finishOld = resolve; });
  vi.mocked(getHostCategoryOverview).mockResolvedValueOnce(overview)
    .mockReturnValueOnce(old).mockResolvedValue(newer);
  const onClose = vi.fn();
  const onSaved = vi.fn();
  const view = render(<TransferCategory division={division} onClose={onClose} onSaved={onSaved} />);
  await act(async () => {});
  await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
  expect(getHostCategoryOverview).toHaveBeenCalledTimes(2);

  view.rerender(<TransferCategory division={other} onClose={onClose} onSaved={onSaved} />);
  await act(async () => { await vi.advanceTimersByTimeAsync(6000); });
  expect(getHostCategoryOverview).toHaveBeenCalledTimes(2);
  await act(async () => { finishOld(overview); });
  expect(getHostCategoryOverview).toHaveBeenCalledTimes(3);
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "2" } });
  expect(apply()).toBeEnabled();

  view.unmount();
  await act(async () => { await vi.advanceTimersByTimeAsync(6000); });
  expect(getHostCategoryOverview).toHaveBeenCalledTimes(3);
  expect(onSaved).not.toHaveBeenCalled();
});

it.each(["foreign revision", "closed dialog"] as const)("does not announce a pending move saved: %s", async reason => {
  vi.useFakeTimers();
  const moved = structuredClone(overview);
  moved.divisions[0].mat = 2;
  moved.divisions[0].assignmentRevision = "r2";
  moved.divisions[0].secretary!.version = "next-version";
  moved.divisions[0].transfer = {
    seq: 1, atMs: 2000, requestedBy: 0, fromMat: 1, toMat: 2,
    previousRevision: reason === "foreign revision" ? "unrelated" : "r1", revision: "r2",
  };
  let finish!: (value: HostCategoryOverview) => void;
  const response = new Promise<HostCategoryOverview>(resolve => { finish = resolve; });
  vi.mocked(getHostCategoryOverview).mockResolvedValueOnce(overview).mockReturnValueOnce(response);
  vi.mocked(assignHostCategory).mockRejectedValueOnce("operator.assignment.waiting");
  const onSaved = vi.fn();
  const view = render(<TransferCategory division={division} onClose={vi.fn()} onSaved={onSaved} />);
  await act(async () => {});
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "2" } });
  await act(async () => { fireEvent.click(apply()); });
  expect(screen.getByRole("status")).toHaveTextContent(/Waiting for the previous mat/);
  expect(getHostCategoryOverview).toHaveBeenCalledTimes(2);
  if (reason === "closed dialog") view.unmount();
  await act(async () => { finish(moved); });
  expect(onSaved).not.toHaveBeenCalled();
  if (reason === "foreign revision") {
    expect(screen.getByRole("alert")).toHaveTextContent("The assignment has changed");
    expect(screen.queryByRole("button", { name: "Apply" })).toBeNull();
  }
});
