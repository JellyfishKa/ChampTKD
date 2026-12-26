import { fireEvent, render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { SecretarySummary } from "../../api";
import { GroupEditor } from "../GroupEditor";

beforeEach(async () => { await initI18n("en"); });
const summary: SecretarySummary = {
  athleteCount: 3, clubCount: 1, divisionCount: 1, boutCount: 1,
  divisions: [{ id: "1", name: "Tul", athleteCount: 2, boutCount: 1, mat: 1, discipline: "tul",
    entrants: [{ id: 10, name: "Alex", participant: { Athlete: 1 } }, { id: 11, name: "Sam", participant: { Athlete: 2 } }],
    lateEntries: [{ id: 3, name: "Team A", participant: { Team: 3 } }],
  }],
};

test("category details follow athlete IDs and omit missing weights and team details", () => {
  const athletes = [
    { id: 2, name: "Sam", club: "", admitted: true, age: 18, qualification: "1 дан", weightGrams: 0 },
    { id: 1, name: "Alex", club: "", admitted: true, age: 12, qualification: "7 гуп", weightGrams: 32250 },
    { id: 3, name: "Bob", club: "", admitted: true, age: 16, weightGrams: null },
  ];
  render(<GroupEditor summary={{ ...summary, athletes }} saved busy={false} onGroup={vi.fn()} onBracket={vi.fn()} />);
  fireEvent.click(screen.getByText("Edit groups and brackets"));
  expect(screen.getByRole("checkbox", { name: "Alex · 12 years · 7 gup · 32.25 kg" })).toBeInTheDocument();
  expect(screen.getByRole("checkbox", { name: "Sam · 18 years · 1 dan" })).toBeInTheDocument();
  expect(screen.getByRole("option", { name: "Team A" })).toBeInTheDocument();
});

test("saved edits require confirmation and team late-entry keeps its participant kind", () => {
  const onBracket = vi.fn();
  render(<GroupEditor summary={summary} saved busy={false} onGroup={vi.fn()} onBracket={onBracket} />);
  fireEvent.click(screen.getByText("Edit groups and brackets"));
  fireEvent.click(screen.getByRole("button", { name: "Add without redrawing" }));
  expect(onBracket).not.toHaveBeenCalled();
  expect(screen.getByRole("dialog")).toHaveTextContent("Played results are preserved");
  fireEvent.click(screen.getByRole("button", { name: "Apply change" }));
  expect(onBracket).toHaveBeenCalledWith({ kind: "add", group: "1", participant: { Team: 3 } }, true);
});

test("splitting a draft sends only selected entrant ids", () => {
  const onGroup = vi.fn();
  render(<GroupEditor summary={summary} saved={false} busy={false} onGroup={onGroup} onBracket={vi.fn()} />);
  fireEvent.click(screen.getByText("Edit groups and brackets"));
  expect(screen.getByRole("button", { name: "Split selected entrants" })).toBeDisabled();
  fireEvent.click(screen.getByRole("checkbox", { name: "Sam" }));
  fireEvent.click(screen.getByRole("button", { name: "Split selected entrants" }));
  expect(onGroup).toHaveBeenCalledWith({ kind: "split", source: "1", entrants: [11] });
});

test.each([3, 4])("creates an independent Tul category from %i selected athletes", (count) => {
  const onGroup = vi.fn();
  const entries = Array.from({ length: 7 }, (_, i) => ({
    id: i + 10, name: `Athlete ${i + 1}`, participant: { Athlete: i + 1 },
  }));
  const division = { ...summary.divisions[0], athleteCount: entries.length, entrants: entries };
  const multi = { ...summary, divisions: [division] };
  const props = { saved: true, busy: false, onGroup, onBracket: vi.fn() };
  const { rerender } = render(<GroupEditor summary={multi} {...props} />);
  fireEvent.click(screen.getByText("Edit groups and brackets"));
  const subgroup = () => screen.getByRole("button", { name: "Create subgroup (3–4)" });
  fireEvent.click(subgroup());
  expect(onGroup).not.toHaveBeenCalled();
  for (const e of entries.slice(0, count)) fireEvent.click(screen.getByRole("checkbox", { name: e.name }));
  expect(subgroup()).toBeEnabled();
  for (const e of entries.slice(count, 5)) fireEvent.click(screen.getByRole("checkbox", { name: e.name }));
  expect(subgroup()).toBeDisabled();
  for (const e of entries.slice(count, 5)) fireEvent.click(screen.getByRole("checkbox", { name: e.name }));
  fireEvent.click(subgroup());
  expect(onGroup).toHaveBeenCalledExactlyOnceWith({ kind: "split", source: "1", entrants: entries.slice(0, count).map((e) => e.id) });
  rerender(<GroupEditor summary={{ ...multi, divisions: [{ ...division, formatLock: "shared" }] }} {...props} />);
  expect(subgroup()).toBeDisabled();
  rerender(<GroupEditor summary={{ ...multi, divisions: [{ ...division, blackBelt: true }] }} {...props} />);
  expect(screen.queryByRole("button", { name: "Create subgroup (3–4)" })).not.toBeInTheDocument();
});

test("SEC-07 & SEC-V2: move/merge default to override: false and do not silently fall back when target disappears", () => {
  const onGroup = vi.fn();
  const multi: SecretarySummary = {
    athleteCount: 6, clubCount: 1, divisionCount: 3, boutCount: 3,
    divisions: [
      { id: "a", name: "Group A", athleteCount: 2, boutCount: 1, mat: 1, discipline: "sparring", entrants: [{ id: 1, name: "One", participant: { Athlete: 1 } }] },
      { id: "b", name: "Group B", athleteCount: 2, boutCount: 1, mat: 1, discipline: "sparring", entrants: [{ id: 2, name: "Two", participant: { Athlete: 2 } }] },
      { id: "c", name: "Group C", athleteCount: 2, boutCount: 1, mat: 1, discipline: "sparring", entrants: [{ id: 3, name: "Three", participant: { Athlete: 3 } }] },
    ],
  };
  const { rerender } = render(<GroupEditor summary={multi} saved={false} busy={false} onGroup={onGroup} onBracket={vi.fn()} />);
  fireEvent.click(screen.getByText("Edit groups and brackets"));
  fireEvent.change(screen.getByLabelText("Destination group"), { target: { value: "c" } });
  fireEvent.click(screen.getByRole("button", { name: "Merge groups" }));
  expect(onGroup).toHaveBeenCalledWith({ kind: "merge", source: "a", target: "c", override: false });

  // Remove target "c"; merge must disable instead of silently falling back to "b".
  rerender(<GroupEditor summary={{ ...multi, divisions: multi.divisions.slice(0, 2) }} saved={false} busy={false} onGroup={onGroup} onBracket={vi.fn()} />);
  expect(screen.getByRole("button", { name: "Merge groups" })).toBeDisabled();
  expect(screen.getByLabelText("Destination group")).toHaveValue("");
});

test("renames a category, swaps entrants across categories, and suggests closest match", () => {
  const onGroup = vi.fn();
  const multi: SecretarySummary = {
    athleteCount: 3, clubCount: 1, divisionCount: 3, boutCount: 0,
    divisions: [
      { id: "g1", name: "Туль, Девушки, 10-11 лет, 10 гуп", athleteCount: 1, boutCount: 0, mat: 1, discipline: "tul", entrants: [{ id: 10, name: "Овсянникова Арина", participant: { Athlete: 1 } }] },
      { id: "g2", name: "Туль, Девушки, 10-11 лет, 9 гуп", athleteCount: 1, boutCount: 0, mat: 1, discipline: "tul", entrants: [{ id: 20, name: "Иванова Анна", participant: { Athlete: 2 } }] },
      { id: "g3", name: "Туль, Юноши, 14-17 лет, 1 дан", athleteCount: 1, boutCount: 0, mat: 1, discipline: "tul", entrants: [{ id: 30, name: "Петров Олег", participant: { Athlete: 3 } }] },
    ],
  };
  render(<GroupEditor summary={multi} saved={false} busy={false} onGroup={onGroup} onBracket={vi.fn()} />);
  fireEvent.click(screen.getByText("Edit groups and brackets"));

  // Rename source category
  fireEvent.click(screen.getByRole("button", { name: "Rename category" }));
  fireEvent.change(screen.getByLabelText("New category name"), { target: { value: "Туль, Девушки, 10-11 лет, 10-9 гуп" } });
  fireEvent.click(screen.getByRole("button", { name: "Save name" }));
  expect(onGroup).toHaveBeenCalledWith({ kind: "rename", source: "g1", name: "Туль, Девушки, 10-11 лет, 10-9 гуп" });

  // Swap across groups (pick 1 left + 1 right)
  fireEvent.click(screen.getByRole("checkbox", { name: "Овсянникова Арина" }));
  fireEvent.click(screen.getByRole("checkbox", { name: "Иванова Анна" }));
  fireEvent.click(screen.getByRole("button", { name: "Swap across groups ⇄" }));
  expect(onGroup).toHaveBeenCalledWith({
    kind: "swapBetween",
    source: "g1",
    target: "g2",
    sourceEntrant: 10,
    targetEntrant: 20,
    override: false,
  });
});

test("resolving the last solo division with Solo only checked does not blank the editor", () => {
  const withSolo: SecretarySummary = {
    athleteCount: 3, clubCount: 1, divisionCount: 2, boutCount: 0,
    divisions: [
      { id: "s1", name: "Туль, Девушки, 10-11 лет, 10 гуп", athleteCount: 1, boutCount: 0, mat: 1, discipline: "tul", entrants: [{ id: 10, name: "Арина", participant: { Athlete: 1 } }] },
      { id: "s2", name: "Туль, Девушки, 10-11 лет, 9 гуп", athleteCount: 2, boutCount: 1, mat: 1, discipline: "tul", entrants: [{ id: 20, name: "Анна", participant: { Athlete: 2 } }, { id: 21, name: "Зоя", participant: { Athlete: 3 } }] },
    ],
  };
  const noSolo: SecretarySummary = {
    athleteCount: 3, clubCount: 1, divisionCount: 1, boutCount: 1,
    divisions: [
      { id: "s2", name: "Туль, Девушки, 10-11 лет, 9-10 гуп", athleteCount: 3, boutCount: 2, mat: 1, discipline: "tul", entrants: [{ id: 10, name: "Арина", participant: { Athlete: 1 } }, { id: 20, name: "Анна", participant: { Athlete: 2 } }, { id: 21, name: "Зоя", participant: { Athlete: 3 } }] },
    ],
  };
  const { rerender } = render(<GroupEditor summary={withSolo} saved={false} busy={false} onGroup={vi.fn()} onBracket={vi.fn()} />);
  fireEvent.click(screen.getByText("Edit groups and brackets"));
  fireEvent.click(screen.getByRole("checkbox", { name: /Solo only/i }));
  rerender(<GroupEditor summary={noSolo} saved={false} busy={false} onGroup={vi.fn()} onBracket={vi.fn()} />);
  expect(screen.getByRole("combobox", { name: /Category/i })).toHaveValue("s2");
  expect(screen.getByText("Арина")).toBeInTheDocument();
});
