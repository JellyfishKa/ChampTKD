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
