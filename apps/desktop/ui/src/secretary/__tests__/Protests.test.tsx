import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import * as api from "../../api";
import { initI18n } from "../../i18n";
import { Protests } from "../Protests";

vi.mock("../../api");

const candidate = { divisionId: 14, bout: "ThirdPlace", number: 3, category: "10201 Tul", red: "Ivan Coach", blue: "Oleg Student" } as const;
const pending: api.SecretaryProtest = {
  id: 1, divisionId: 14, bout: "ThirdPlace", category: "10201 Tul", boutNumber: 3,
  coach: "Sergei Example", club: "North", content: "Review the score",
  athletes: [candidate.red, candidate.blue],
  filedAt: 1795400000000, canChangeResult: true, ruling: null,
};
const view: api.SecretaryProtestsView = { workspace: "test-workspace", tournament: "Test cup", candidates: [candidate], protests: [] };

beforeEach(async () => {
  vi.resetAllMocks();
  await initI18n("en");
  vi.mocked(api.loadSecretaryProtests).mockResolvedValue(view);
});

test("finds a completed bout, registers the protest and records a confirmed rematch", async () => {
  vi.mocked(api.fileSecretaryProtest).mockResolvedValue({ ...view, candidates: [], protests: [pending] });
  vi.mocked(api.decideSecretaryProtest).mockResolvedValue({ ...view, candidates: [], protests: [{
    ...pending, ruling: { decision: "repeatBout", decidedBy: "Chief referee", decidedAt: 1795400000001, reason: "Incorrect tally", reverted: 1 },
  }] });
  const impact: api.SecretaryProtestImpact = { affectedBouts: [3, 6], winner: null };
  vi.mocked(api.previewSecretaryProtest).mockResolvedValue(impact);
  const onBracketChanged = vi.fn();
  render(<Protests onBracketChanged={onBracketChanged} />);
  fireEvent.change(await screen.findByLabelText("Find by category, bout or athlete"), { target: { value: "Student" } });
  const bout = screen.getByLabelText("Completed bout");
  const option = within(bout).getByRole<HTMLOptionElement>("option", { name: /Oleg Student/ });
  fireEvent.change(bout, { target: { value: option.value } });
  fireEvent.change(screen.getByLabelText("Coach filing the protest"), { target: { value: pending.coach } });
  fireEvent.change(screen.getByLabelText("Club or region"), { target: { value: pending.club } });
  fireEvent.change(screen.getByLabelText("Protest details"), { target: { value: pending.content } });
  fireEvent.click(screen.getByRole("button", { name: "Save protest" }));
  fireEvent.click(await screen.findByRole("button", { name: "Record ruling" }));
  const modal = within(screen.getByRole("dialog"));
  fireEvent.change(modal.getByLabelText("Ruling"), { target: { value: "repeatBout" } });
  fireEvent.change(modal.getByLabelText("Decided by"), { target: { value: "Chief referee" } });
  fireEvent.change(modal.getByLabelText("Reason for ruling"), { target: { value: "Incorrect tally" } });
  fireEvent.click(modal.getByRole("button", { name: "Review ruling" }));
  expect(api.decideSecretaryProtest).not.toHaveBeenCalled();
  expect(await modal.findByText("Previous results will be removed from bouts 3, 6.")).toBeInTheDocument();
  expect(api.previewSecretaryProtest).toHaveBeenCalledWith({
    workspace: "test-workspace", id: 1, decision: "repeatBout",
  });
  fireEvent.click(modal.getByRole("button", { name: "Confirm ruling" }));
  expect(await screen.findByText("Ruling added to the log.")).toBeInTheDocument();
  expect(api.decideSecretaryProtest).toHaveBeenCalledWith({
    workspace: "test-workspace", id: 1, decision: "repeatBout", decidedBy: "Chief referee", reason: "Incorrect tally", confirmed: true,
    expectedImpact: impact,
  });
  expect(screen.getByText(/Results reverted · 1/)).toBeInTheDocument();
  expect(onBracketChanged).toHaveBeenCalledOnce();
});

test("exports the log for the loaded tournament and only announces a completed save", async () => {
  vi.mocked(api.exportSecretaryProtests).mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  render(<Protests />);
  const button = await screen.findByRole("button", { name: "Save protest log to Excel" });
  fireEvent.click(button);
  await waitFor(() => expect(button).toBeEnabled());
  expect(screen.queryByText("Protest log saved.")).toBeNull();
  fireEvent.click(button);
  expect(await screen.findByText("Protest log saved.")).toBeInTheDocument();
  expect(vi.mocked(api.exportSecretaryProtests).mock.calls).toEqual([["test-workspace"], ["test-workspace"]]);
});

test("an unavailable result change only offers rejection", async () => {
  vi.mocked(api.loadSecretaryProtests).mockResolvedValue({ ...view, protests: [{ ...pending, canChangeResult: false }] });
  render(<Protests />);
  fireEvent.click(await screen.findByRole("button", { name: "Record ruling" }));
  const modal = within(screen.getByRole("dialog"));
  expect(modal.getByRole("option", { name: "Rejected" })).toBeInTheDocument();
  expect(modal.queryByRole("option", { name: "Rematch ordered" })).not.toBeInTheDocument();
  expect(modal.getByRole("button", { name: "Review ruling" })).toBeDisabled();
});
