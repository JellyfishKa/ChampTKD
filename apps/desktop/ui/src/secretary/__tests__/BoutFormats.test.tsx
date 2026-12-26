import { fireEvent, render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { SecretaryBoutFormat, SecretaryDivision } from "../../api";
import BoutFormats from "../BoutFormats";

beforeEach(async () => {
  await initI18n("en");
});

const tulOne: SecretaryBoutFormat = { kind: "tul", tuls: 1 };
const tulStaged: SecretaryBoutFormat = { kind: "tul", tuls: 1, later: { from: "lastRounds", count: 1, tuls: 2 } };
const sparringTwo: SecretaryBoutFormat = { kind: "sparring", rounds: 2, roundSeconds: 90 };

function makeDivisions(): SecretaryDivision[] {
  return [
    { id: "1", code: "10101", name: "Tul A", mat: 1, athleteCount: 4, boutCount: 3, boutFormat: tulOne },
    { id: "2", code: "10102", name: "Tul B", mat: 1, athleteCount: 4, boutCount: 3, boutFormat: tulOne },
    { id: "3", code: "10103", name: "Tul Staged", mat: 1, athleteCount: 4, boutCount: 3, boutFormat: tulStaged },
    { id: "4", code: "10104", name: "Sparring", mat: 1, athleteCount: 4, boutCount: 3, boutFormat: sparringTwo },
  ];
}

test("shows current format badges without altering checkbox accessible names", () => {
  render(<BoutFormats divisions={makeDivisions()} busy={false} onSave={vi.fn()} />);
  expect(screen.getByRole("checkbox", { name: "10101 · Tul A" })).toBeInTheDocument();
  expect(screen.getByText("1 tul · staged")).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Discipline"), { target: { value: "sparring" } });
  expect(screen.getByText("2 × 1:30")).toBeInTheDocument();
});

test.each([3, 4, 5])("preserves the original %i-strike format until an explicit choice", (strikes) => {
  const save = vi.fn();
  const old: SecretaryDivision = { ...makeDivisions()[0], boutFormat: { kind: "powerMeter", strikes } };
  render(<BoutFormats initial={old} divisions={[old]} busy={false} onSave={save} />);
  expect(screen.getAllByText(`${strikes} strikes`)).toHaveLength(2);
  expect(screen.getByRole("radio", { name: "2 strikes" })).not.toBeChecked();
  const submit = screen.getByRole("button", { name: "Save settings" });
  expect(submit).toBeDisabled();
  fireEvent.click(screen.getByRole("radio", { name: "1 strike" }));
  fireEvent.click(submit);
  expect(save).toHaveBeenCalledWith({ "1": { kind: "powerMeter", strikes: 1 } });
});

test("a draft for another division cannot silently replace a legacy strike count", () => {
  const [a, b] = makeDivisions();
  const current: SecretaryDivision = { ...a, boutFormat: { kind: "powerMeter", strikes: 2 } };
  const legacy: SecretaryDivision = { ...b, boutFormat: { kind: "powerMeter", strikes: 5 } };
  render(<BoutFormats initial={current} divisions={[current, legacy]} busy={false} onSave={vi.fn()} />);
  fireEvent.click(screen.getByRole("radio", { name: "1 strike" }));
  fireEvent.click(screen.getByRole("checkbox", { name: /10101/ }));
  fireEvent.click(screen.getByRole("checkbox", { name: /10102/ }));
  expect(screen.getByRole("button", { name: "Save settings" })).toBeDisabled();
  expect(screen.getByRole("radio", { name: "1 strike" })).not.toBeChecked();
});

test("a team-only draft must not turn a solo bout into five rounds", () => {
  const save = vi.fn();
  const solo = makeDivisions()[3];
  const team: SecretaryDivision = { ...solo, id: "5", name: "Team", code: "10105",
    boutFormat: { kind: "sparring", fixedRounds: true, rounds: 5, roundSeconds: 90 } };
  render(<BoutFormats divisions={[team, solo]} busy={false} onSave={save} />);
  fireEvent.change(screen.getByLabelText("Discipline"), { target: { value: "sparring" } });
  fireEvent.click(screen.getByRole("checkbox", { name: "10105 · Team" }));
  fireEvent.change(screen.getByLabelText("Round duration, seconds"), { target: { value: "120" } });
  fireEvent.click(screen.getByRole("checkbox", { name: "10104 · Sparring" }));
  expect(screen.getByLabelText("Number of rounds")).toHaveValue(2);
  expect(screen.getByLabelText("Round duration, seconds")).toHaveValue(120);
  fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
  expect(save).toHaveBeenCalledWith({
    "4": { kind: "sparring", rounds: 2, roundSeconds: 120 },
    "5": { kind: "sparring", rounds: 5, roundSeconds: 120 },
  });
});

test("a category locked while editing can be dropped without losing the remaining draft", () => {
  const save = vi.fn();
  const [a, b] = makeDivisions();
  const { rerender } = render(<BoutFormats divisions={[a, b]} busy={false} onSave={save} />);
  fireEvent.click(screen.getByRole("checkbox", { name: "10101 · Tul A" }));
  fireEvent.click(screen.getByRole("checkbox", { name: "10102 · Tul B" }));
  fireEvent.change(screen.getByLabelText("Tuls per meeting"), { target: { value: "2" } });
  rerender(<BoutFormats divisions={[a, { ...b, formatLock: "shared" }]} busy={false} onSave={save} />);
  const submit = screen.getByRole("button", { name: "Save settings" });
  expect(submit).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Remove unavailable categories" }));
  fireEvent.click(submit);
  expect(save).toHaveBeenCalledWith({ "1": { kind: "tul", tuls: 2 } });
});

test("preserves unsaved editor draft when adding or removing categories of the same discipline and resets on Reset", () => {
  const save = vi.fn();
  render(<BoutFormats divisions={makeDivisions()} busy={false} onSave={save} />);
  const reset = screen.getByRole("button", { name: "Reset" });
  expect(reset).toBeDisabled();

  fireEvent.click(screen.getByRole("checkbox", { name: "10101 · Tul A" }));
  fireEvent.change(screen.getByLabelText("Tuls per meeting"), { target: { value: "2" } });
  expect(reset).toBeEnabled();

  fireEvent.click(screen.getByRole("checkbox", { name: "10102 · Tul B" }));
  expect(screen.getByLabelText("Tuls per meeting")).toHaveValue("2");

  fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
  expect(save).toHaveBeenCalledWith({
    "1": { kind: "tul", tuls: 2 },
    "2": { kind: "tul", tuls: 2 },
  });

  fireEvent.click(reset);
  expect(screen.getByLabelText("Tuls per meeting")).toHaveValue("1");
  expect(reset).toBeDisabled();
});

test("UX-02: preserves unsaved rounds draft when unchecking and rechecking the sole category", () => {
  const save = vi.fn();
  const solo = makeDivisions()[3];
  render(<BoutFormats divisions={[solo]} busy={false} onSave={save} />);
  fireEvent.change(screen.getByLabelText("Discipline"), { target: { value: "sparring" } });
  const box = screen.getByRole("checkbox", { name: "10104 · Sparring" });
  fireEvent.click(box);
  fireEvent.change(screen.getByLabelText("Number of rounds"), { target: { value: "3" } });
  fireEvent.click(box);
  fireEvent.click(box);
  expect(screen.getByLabelText("Number of rounds")).toHaveValue(3);
  expect(screen.getByRole("button", { name: "Save settings" })).toBeEnabled();
});
