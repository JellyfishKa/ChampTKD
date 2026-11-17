import { render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { DayEstimate, defaultDayPlan } from "../DayEstimate";
import { changedRoster } from "../roster";

beforeEach(async () => { await initI18n("en"); });

test("different days on the same mat do not add together against one day's capacity", () => {
  render(<DayEstimate divisions={[
    { id: "1", name: "First", mat: 1, code: "10101", athleteCount: 3, boutCount: 5 },
    { id: "2", name: "Second", mat: 1, code: "20101", athleteCount: 3, boutCount: 6 },
  ]} assignments={undefined} plan={{ ...defaultDayPlan, start: "10:00", end: "10:40", breakMinutes: 0 }} busy={false} onChange={vi.fn()} />);
  expect(screen.getByText("Day 1, mat 1: 25 min")).toBeInTheDocument();
  expect(screen.getByText("Day 2, mat 1: 30 min")).toBeInTheDocument();
  expect(screen.queryByText("Runs over time.")).toBeNull();
  expect(screen.getByText(/Day 2, mat 1 needs 30 of 40/)).toBeInTheDocument();
});

test("edited codes override persisted days, and roster replacement drops obsolete codes", () => {
  render(<DayEstimate divisions={[
    { id: "1", name: "First", mat: 1, code: "10101", athleteCount: 3, boutCount: 5 },
  ]} assignments={undefined} codes={{ "1": "30101" }} plan={defaultDayPlan} busy={false} onChange={vi.fn()} />);
  expect(screen.getByText("Day 3, mat 1: 25 min")).toBeInTheDocument();
  expect(changedRoster({ name: "Cup", signups: "", categoryCodes: { "1": "30101" } }, { signupRows: [] }).categoryCodes).toBeUndefined();
});
