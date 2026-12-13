import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { saveHostCategoryFormat, type SecretaryBoutFormat, type HostCategory } from "../../api";
import { HostCategoryFormat } from "../../operator/HostCategoryFormat";
import BoutFormats from "../BoutFormats";

vi.mock("../../api", () => ({ saveHostCategoryFormat: vi.fn() }));
beforeEach(async () => { vi.clearAllMocks(); await initI18n("en"); });

const tul = { kind: "tul", tuls: 1 } as const;
const staged = { ...tul, later: { from: "lastRounds", count: 2, tuls: 2 } } as const;
const sparring = { kind: "sparring", rounds: 2, roundSeconds: 90 } as const;
const change = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const toggle = (name: string) => fireEvent.click(screen.getByRole("checkbox", { name }));
function bulk(formats: SecretaryBoutFormat[]) {
  const save = vi.fn();
  const divisions = formats.map((boutFormat, i) => ({
    id: String(i + 1), code: "C" + i, name: "Group", mat: i + 1, athleteCount: 4, boutCount: 3, boutFormat,
  }));
  render(<BoutFormats divisions={divisions} busy={false} onSave={save} />);
  if (formats[0].kind === "sparring") change("Discipline", "sparring");
  click("Select all shown");
  return save;
}

test("a uniform selection preserves the semifinal rule and can explicitly return to one format", () => {
  const save = bulk([staged, staged]);
  expect(screen.getByLabelText("When to change format")).toHaveValue("semi");
  click("Save settings");
  expect(save).toHaveBeenLastCalledWith({ 1: staged, 2: staged });
  toggle("Change format at a later stage");
  expect(screen.getByText(/Saving will apply one format/)).toBeVisible();
  click("Save settings");
  expect(save).toHaveBeenLastCalledWith({ 1: tul, 2: tul });
});

test("mixed rules need confirmation and changing the selection clears both edits and consent", () => {
  const save = bulk([tul, staged]);
  const button = screen.getByRole("button", { name: "Save settings" });
  expect(button).toBeDisabled();
  change("When to change format", "quarter");
  toggle("Replace all selected formats, including stage rules");
  expect(button).toBeEnabled();
  toggle("C0 · Group");
  expect(screen.getByLabelText("When to change format")).toHaveValue("semi");
  toggle("C0 · Group");
  expect(button).toBeDisabled();
  expect(save).not.toHaveBeenCalled();
});

test("sets a later round duration for individual and team bouts without changing team round counts", () => {
  const save = bulk([sparring, { ...sparring, fixedRounds: true, rounds: 5 }]);
  toggle("Change format at a later stage");
  change("When to change format", "after");
  change("Number of initial bracket rounds", "32");
  change("Bout rounds from this stage", "3");
  change("Round duration from this stage, seconds", "125");
  expect(screen.getByText("3 × 2:05 (min:sec)")).toBeVisible();
  click("Save settings");
  expect(save).not.toHaveBeenCalled();
  change("Number of initial bracket rounds", "2");
  click("Save settings");
  const later = { from: "afterRounds", count: 2, rounds: 3, roundSeconds: 125 };
  expect(save).toHaveBeenCalledExactlyOnceWith({
    1: { ...sparring, later },
    2: { ...sparring, rounds: 5, later: { ...later, rounds: 5 } },
  });
});

test("fixed team rounds are read from the category for both stages", () => {
  bulk([{ ...sparring, fixedRounds: true, rounds: 5 }]);
  toggle("Change format at a later stage");
  for (const field of ["Number of rounds", "Bout rounds from this stage"]) {
    expect(screen.getByLabelText(field)).toBeDisabled();
    expect(screen.getByLabelText(field)).toHaveValue(5);
  }
});

test("the host edits a single Tul rule, including arbitrary final bracket rounds", async () => {
  const category: HostCategory = {
    id: 8, label: "Tul", participants: 32, mat: 1, started: false, onBoard: false,
    formatLocked: false, state: "Drawn", boutFormat: staged,
  };
  render(<HostCategoryFormat category={category} onSaved={vi.fn()} onClose={vi.fn()} />);
  change("When to change format", "last");
  change("Number of final bracket rounds", "5");
  click("Save settings");
  await waitFor(() => expect(saveHostCategoryFormat).toHaveBeenCalledExactlyOnceWith(8, {
    ...tul, later: { from: "lastRounds", count: 5, tuls: 2 },
  }));
});

test("bulk changes skip assigned and active groups and explain why", () => {
  const save = vi.fn();
  const base = { mat: 1, athleteCount: 6, boutCount: 5, boutFormat: tul };
  render(<BoutFormats divisions={[
    { ...base, id: "1", name: "Open" },
    { ...base, id: "2", name: "Away", formatLock: "shared" },
    { ...base, id: "3", name: "Live", formatLock: "started" },
  ]} busy={false} onSave={save} />);
  click("Select all shown");
  expect(screen.getByRole("checkbox", { name: /Away.*on another laptop/ })).toBeDisabled();
  expect(screen.getByRole("checkbox", { name: /Live.*already started/ })).toBeDisabled();
  click("Save settings");
  expect(save).toHaveBeenCalledExactlyOnceWith({ 1: tul });
});

test("unsupported team timing warns even when a solo preset exists", () => {
  bulk([{ ...sparring, fixedRounds: true, rounds: 5 }]);
  expect(screen.queryByText(/Use manual mode/)).not.toBeInTheDocument();
  toggle("Change format at a later stage");
  change("Round duration from this stage, seconds", "180");
  expect(screen.getByText(/Use manual mode/)).toBeVisible();
});

test("a live assignment change cannot silently shorten a batch already being edited", () => {
  const save = vi.fn();
  const base = { mat: 1, athleteCount: 6, boutCount: 5, boutFormat: tul };
  const divisions = [{ ...base, id: "1", name: "Open" }, { ...base, id: "2", name: "Away" }];
  const { rerender } = render(<BoutFormats divisions={divisions} busy={false} onSave={save} />);
  click("Select all shown");
  toggle("Change format at a later stage");
  rerender(<BoutFormats divisions={[divisions[0], { ...divisions[1], formatLock: "shared" }]} busy={false} onSave={save} />);
  expect(screen.getByRole("alert")).toHaveTextContent("no longer available");
  expect(screen.getByRole("button", { name: "Save settings" })).toBeDisabled();
  click("Select all shown");
  click("Save settings");
  expect(save).toHaveBeenCalledExactlyOnceWith({ 1: tul });
});
