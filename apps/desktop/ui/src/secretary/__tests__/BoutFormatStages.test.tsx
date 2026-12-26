import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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

const stage = (number: number) => within(screen.getByRole("group", { name: new RegExp("^Stage " + number + " ·") }));

test("saves quarterfinals and the final together and keeps team rounds fixed in every stage", () => {
  const first = { ...sparring, rounds: 1, roundSeconds: 60 };
  const save = bulk([first, { ...first, fixedRounds: true, rounds: 5 }]);
  toggle("Change format at a later stage");
  change("When to change format", "quarter");
  change("Bout rounds from this stage", "2");
  click("Add stage");
  expect(stage(2).getByLabelText("When to change format")).toHaveValue("final");
  fireEvent.change(stage(2).getByLabelText("Round duration from this stage, seconds"), { target: { value: "120" } });
  expect(screen.getByText(/From the final · 2 × 2:00 · teams 5 × 2:00/)).toBeVisible();
  expect(screen.queryByText("Counting back from the final")).not.toBeInTheDocument();
  click("Save settings");
  const later = [
    { from: "lastRounds", count: 3, rounds: 2, roundSeconds: 60 },
    { from: "lastRounds", count: 1, rounds: 2, roundSeconds: 120 },
  ];
  expect(save).toHaveBeenCalledExactlyOnceWith({
    1: { ...first, later },
    2: { ...first, rounds: 5, later: later.map(rule => ({ ...rule, rounds: 5 })) },
  });
});

test("mixed boundaries are legal and removing them restores the old single-rule and no-rule payloads", () => {
  const first = { from: "afterRounds", count: 1, tuls: 2 } as const;
  const final = { from: "lastRounds", count: 1, tuls: 1 } as const;
  const save = bulk([{ ...tul, later: [first, final] }, { ...tul, later: [final, first] }]);
  expect(screen.getByText("Counting from the start of the bracket").nextElementSibling).toHaveTextContent("From bracket round 2 · 2 tuls");
  expect(screen.getByText("Counting back from the final").nextElementSibling).toHaveTextContent("From the final · 1 tul");
  click("From the final · 1 tul");
  expect(stage(2).getByLabelText("When to change format")).toHaveFocus();
  expect(save).not.toHaveBeenCalled();
  expect(screen.queryByText(/different formats/)).not.toBeInTheDocument();
  expect(stage(1).getByLabelText("Tuls per meeting from this stage")).toHaveValue("2");
  expect(stage(2).getByLabelText("Tuls per meeting from this stage")).toHaveValue("1");
  click("Save settings");
  expect(save).toHaveBeenLastCalledWith({ 1: { ...tul, later: [first, final] }, 2: { ...tul, later: [first, final] } });
  click("Remove stage 2");
  click("Save settings");
  expect(save).toHaveBeenLastCalledWith({ 1: { ...tul, later: first }, 2: { ...tul, later: first } });
  click("Remove stage 1");
  click("Save settings");
  expect(save).toHaveBeenLastCalledWith({ 1: tul, 2: tul });
});

test("a named phase and its numeric equivalent cannot silently overwrite one another", () => {
  const save = bulk([staged]);
  click("Add stage");
  fireEvent.change(stage(2).getByLabelText("When to change format"), { target: { value: "last" } });
  change("Number of final bracket rounds", "2");
  expect(stage(2).getByRole("alert")).toHaveTextContent("already set");
  expect(screen.getByRole("button", { name: "Save settings" })).toBeDisabled();
  click("Save settings");
  expect(save).not.toHaveBeenCalled();
  change("Number of final bracket rounds", "31");
  expect(screen.getByRole("button", { name: "Save settings" })).toBeEnabled();
  change("Number of final bracket rounds", "0");
  expect(screen.getByRole("button", { name: "Save settings" })).toBeDisabled();
});

test("the host can edit 2 → 1 → 2 in Russian and keep both transitions when toggling stages", async () => {
  await initI18n("ru");
  const category: HostCategory = {
    id: 8, label: "Туль", participants: 32, mat: 1, started: false, onBoard: false,
    formatLocked: false, state: "Drawn", boutFormat: { kind: "tul", tuls: 2 },
  };
  render(<HostCategoryFormat category={category} onSaved={vi.fn()} onClose={vi.fn()} />);
  toggle("Другой формат на поздних этапах");
  change("Тулей на встречу с этого этапа", "1");
  change("Когда менять формат", "quarter");
  click("Добавить этап");
  const second = within(screen.getByRole("group", { name: /Этап 2 · С финала/ }));
  fireEvent.change(second.getByLabelText("Тулей на встречу с этого этапа"), { target: { value: "2" } });
  toggle("Другой формат на поздних этапах");
  toggle("Другой формат на поздних этапах");
  click("Сохранить настройки");
  await waitFor(() => expect(saveHostCategoryFormat).toHaveBeenCalledExactlyOnceWith(8, {
    kind: "tul", tuls: 2, later: [{ from: "lastRounds", count: 3, tuls: 1 }, { from: "lastRounds", count: 1, tuls: 2 }],
  }));
});

test("keyboard users keep focus on the new or adjacent stage and then the format toggle", async () => {
  const user = userEvent.setup();
  bulk([staged]);
  screen.getByRole("button", { name: "Add stage" }).focus();
  await user.keyboard("{Enter}");
  expect(stage(2).getByLabelText("When to change format")).toHaveFocus();
  const final = stage(2).getByLabelText("When to change format");
  await user.click(screen.getByRole("button", { name: "Remove stage 1" }));
  expect(final).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Add stage" }));
  await user.tab({ shift: true });
  expect(screen.getByRole("button", { name: "Remove stage 2" })).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(final).toHaveFocus();
  await user.tab({ shift: true });
  await user.keyboard("{Enter}");
  expect(screen.getByLabelText("Change format at a later stage")).toHaveFocus();
});

const power = (id: string, strikes: number) => ({
  id, name: "Power " + id, mat: 1, athleteCount: 4, boutCount: 0,
  discipline: "scored" as const, boutFormat: { kind: "powerMeter" as const, strikes },
});

test("power meter opens with its own strike count and no bracket stages", () => {
  const save = vi.fn();
  const initial = power("17", 2);
  render(<BoutFormats initial={initial} divisions={[initial, power("18", 1)]} busy={false} onSave={save} />);
  expect(screen.getByLabelText("Discipline")).toHaveValue("powerMeter");
  expect(screen.getByRole("radio", { name: "2 strikes" })).toBeChecked();
  expect(screen.queryByLabelText("Change format at a later stage")).toBeNull();
  fireEvent.click(screen.getByRole("radio", { name: "1 strike" }));
  click("Save settings");
  expect(save).toHaveBeenCalledExactlyOnceWith({ 17: { kind: "powerMeter", strikes: 1 } });
});

test("power meter bulk updates require mixed-format approval and skip locked groups", () => {
  const save = vi.fn();
  render(<BoutFormats busy={false} onSave={save} divisions={[
    power("1", 1), power("2", 2), { ...power("3", 1), formatLock: "started" },
    { ...power("4", 1), discipline: "tul", boutFormat: tul },
  ]} />);
  change("Discipline", "powerMeter");
  click("Select all shown");
  fireEvent.click(screen.getByRole("radio", { name: "2 strikes" }));
  expect(screen.getByRole("button", { name: "Save settings" })).toBeDisabled();
  toggle("Apply the same strike count to all selected categories");
  click("Save settings");
  expect(save).toHaveBeenCalledExactlyOnceWith({
    1: { kind: "powerMeter", strikes: 2 }, 2: { kind: "powerMeter", strikes: 2 },
  });
});
