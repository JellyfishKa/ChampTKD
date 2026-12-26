import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "../../api";
import { initI18n } from "../../i18n";
import SecretaryScreen from "../SecretaryScreen";
import { RegulationImportDialog } from "../RegulationImportDialog";
import { changedRoster } from "../roster";
import { defaultDayPlan } from "../DayEstimate";

vi.mock("../../api");

beforeEach(async () => {
  window.localStorage.clear();
  window.location.hash = "#/secretary";
  vi.resetAllMocks();
  vi.mocked(api.isCommandError).mockImplementation(
    (err: unknown): err is api.CommandError =>
      typeof err === "object" && err !== null && "kind" in err && "message" in err,
  );
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(null);
  await initI18n("en");
});

describe("Stage 2 audit regressions (SEC-01..07, REG-01..03)", () => {
  it("SEC-02: localStorage QuotaExceededError preserves previous draft and shows persistent alert", async () => {
    const user = userEvent.setup();
    render(<SecretaryScreen onOpened={vi.fn()} />);
    await waitFor(() => expect(screen.getByLabelText("Tournament name")).toBeInTheDocument());
    await user.type(screen.getByLabelText("Tournament name"), "Good");
    const savedBefore = window.localStorage.getItem("champtkd.secretaryDraft");
    expect(savedBefore).toContain("Good");

    const setSpy = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("Quota exceeded", "QuotaExceededError");
    });
    const removeSpy = vi.spyOn(Storage.prototype, "removeItem");
    try {
      await user.type(screen.getByLabelText("Tournament name"), "X");
      expect(await screen.findByRole("alert")).toHaveTextContent(/Could not save draft/i);
      expect(removeSpy).not.toHaveBeenCalledWith("champtkd.secretaryDraft");
      expect(window.localStorage.getItem("champtkd.secretaryDraft")).toBe(savedBefore);
    } finally {
      setSpy.mockRestore();
      removeSpy.mockRestore();
    }
  });

  it("SEC-03: trailing newline or whitespace in signups preserves mat, group, bracket and code edits", () => {
    const input: api.SecretaryInput = {
      name: "Cup",
      signups: "Alex\tNorth\t2010\tM\t55",
      matByDivision: { d1: 2 },
      categoryCodes: { d1: "10101" },
      groupEdits: [{ kind: "split", source: "d1", entrants: [1] }],
      bracketEdits: [{ kind: "thirdPlace", group: "d1", enabled: true }],
    };
    const next = changedRoster(input, { signups: "  Alex\tNorth\t2010\tM\t55  \n\n" });
    expect(next.matByDivision).toEqual({ d1: 2 });
    expect(next.categoryCodes).toEqual({ d1: "10101" });
    expect(next.groupEdits).toEqual(input.groupEdits);
    expect(next.bracketEdits).toEqual(input.bracketEdits);
  });

  it("SEC-04: group edit on division A preserves bracketEdits and categoryCodes on unrelated division B", async () => {
    const user = userEvent.setup();
    const preview: api.SecretarySummary = {
      athleteCount: 4, clubCount: 1, divisionCount: 2, boutCount: 2,
      divisions: [
        { id: "a", name: "Group A", athleteCount: 2, boutCount: 1, mat: 1, discipline: "sparring", entrants: [{ id: 1, name: "P1", participant: { Athlete: 1 } }, { id: 2, name: "P2", participant: { Athlete: 2 } }] },
        { id: "b", name: "Group B", athleteCount: 2, boutCount: 1, mat: 2, discipline: "sparring", entrants: [{ id: 3, name: "P3", participant: { Athlete: 3 } }, { id: 4, name: "P4", participant: { Athlete: 4 } }] },
      ],
    };
    window.localStorage.setItem("champtkd.secretaryDraft", JSON.stringify({
      name: "Cup",
      signups: "P1\tC\t2010\tM\t50",
      categoryCodes: { a: "10101", b: "10102" },
      bracketEdits: [
        { kind: "thirdPlace", group: "a", enabled: true },
        { kind: "thirdPlace", group: "b", enabled: true },
      ],
    }));
    vi.mocked(api.previewSecretaryTournament).mockResolvedValue(preview);

    render(<SecretaryScreen onOpened={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Create groups" }));
    await screen.findByRole("rowheader", { name: "Group A" });
    await user.click(screen.getByText("Edit groups and brackets", { selector: "summary" }));
    await user.click(screen.getByRole("checkbox", { name: "P1" }));
    await user.click(screen.getByRole("button", { name: "Split selected entrants" }));

    await waitFor(() => expect(api.previewSecretaryTournament).toHaveBeenCalledTimes(2));
    const edited = vi.mocked(api.previewSecretaryTournament).mock.calls[1][0];
    expect(edited.categoryCodes).toEqual({ b: "10102" });
    expect(edited.bracketEdits).toEqual([{ kind: "thirdPlace", group: "b", enabled: true }]);
  });

  it("SEC-05 & SEC-06: date-only draft enables Save draft and explicit save keeps draft on leaving", async () => {
    const user = userEvent.setup();
    vi.mocked(api.saveSecretaryDraftFile).mockResolvedValue("backup.champ");
    render(<SecretaryScreen onOpened={vi.fn()} />);
    const dateField = await screen.findByLabelText<HTMLInputElement>("Tournament date");
    // The form starts on today's date. Always trigger a real change, even on the fixture date.
    const day = dateField.value === "2026-12-25" ? 26 : 25;
    fireEvent.change(dateField, { target: { value: `2026-12-${day}` } });
    const saveBtn = await screen.findByRole("button", { name: "Save draft .champ…" });
    await user.click(saveBtn);
    await screen.findByText("Draft saved to backup.champ");
    await user.click(screen.getByRole("button", { name: "Home" }));
    expect(window.location.hash).toBe("#/home");
    const draft = JSON.parse(window.localStorage.getItem("champtkd.secretaryDraft") ?? "null");
    expect(draft).toMatchObject({ date: { year: 2026, month: 12, day } });
  });

  it("cancelling Save draft and leave does not leave or mark the draft saved", async () => {
    const user = userEvent.setup();
    vi.mocked(api.saveSecretaryDraftFile).mockResolvedValue(null);
    render(<SecretaryScreen onOpened={vi.fn()} />);
    await user.type(await screen.findByLabelText("Tournament name"), "Unsaved Cup");
    await user.click(screen.getByRole("button", { name: "Home" }));
    await user.click(screen.getByRole("button", { name: "Save draft and leave" }));
    expect(api.saveSecretaryDraftFile).toHaveBeenCalledOnce();
    expect(window.location.hash).toBe("#/secretary");
    expect(screen.queryByText(/Draft saved to/)).not.toBeInTheDocument();
    expect(screen.getByLabelText("Tournament name")).toHaveValue("Unsaved Cup");
    await user.click(screen.getByRole("button", { name: "Home" }));
    expect(screen.getByRole("button", { name: "Save draft and leave" })).toBeInTheDocument();
  });

  it("SEC-07: groupEligibility rejection prompts Chief Secretary override before sending override: true", async () => {
    const user = userEvent.setup();
    const preview: api.SecretarySummary = {
      athleteCount: 4, clubCount: 1, divisionCount: 2, boutCount: 2,
      divisions: [
        { id: "a", name: "Light", athleteCount: 2, boutCount: 1, mat: 1, discipline: "sparring", entrants: [{ id: 1, name: "P1", participant: { Athlete: 1 } }] },
        { id: "b", name: "Heavy", athleteCount: 2, boutCount: 1, mat: 1, discipline: "sparring", entrants: [{ id: 2, name: "P2", participant: { Athlete: 2 } }] },
      ],
    };
    window.localStorage.setItem("champtkd.secretaryDraft", JSON.stringify({
      name: "Cup",
      signups: "P1\tC\t2010\tM\t50",
    }));
    vi.mocked(api.previewSecretaryTournament)
      .mockResolvedValueOnce(preview)
      .mockRejectedValueOnce({ kind: "SecretaryError", message: "secretary.errors.groupEligibility" })
      .mockResolvedValueOnce({ ...preview, divisionCount: 1, divisions: [preview.divisions[1]] });

    render(<SecretaryScreen onOpened={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Create groups" }));
    await screen.findByRole("rowheader", { name: "Light" });
    await user.click(screen.getByText("Edit groups and brackets", { selector: "summary" }));
    await user.click(screen.getByRole("button", { name: "Merge groups" }));

    const dialog = await screen.findByRole("dialog", { name: "Override category criteria?" });
    expect(dialog).toHaveTextContent("Light");
    expect(dialog).toHaveTextContent("Heavy");
    await user.click(within(dialog).getByRole("button", { name: "Confirm override" }));
    await waitFor(() => expect(api.previewSecretaryTournament).toHaveBeenCalledTimes(3));
    expect(vi.mocked(api.previewSecretaryTournament).mock.calls[2][0].groupEdits).toEqual([
      { kind: "merge", source: "a", target: "b", override: true },
    ]);
  });

  it("REG-01, REG-02 & REG-03: editing text invalidates stale parse, re-parsing doc B clears doc A, and dayPlanPatch preserves existing fields", async () => {
    const user = userEvent.setup();
    const onApply = vi.fn();
    const current: api.SecretaryInput = {
      name: "Original Cup",
      signups: "",
      dayPlan: { ...defaultDayPlan, start: "08:00", end: "19:30", breakMinutes: 15 },
    };
    render(<RegulationImportDialog current={current} onClose={vi.fn()} onApply={onApply} />);
    const textarea = screen.getByPlaceholderText(/Paste regulation text/i);
    await user.type(textarea, "Tournament A\n10.11.2026\nStart 09:30");
    await user.click(screen.getByRole("button", { name: "Parse pasted text" }));
    expect(screen.getByRole("button", { name: "Apply to tournament" })).toBeEnabled();

    // REG-01: editing text immediately disables Apply until re-parsed.
    await user.clear(textarea);
    expect(screen.queryByRole("button", { name: "Apply to tournament" })).toBeNull();

    // REG-02 & REG-03: doc B without title/date resets back to original current values, not doc A.
    fireEvent.change(textarea, {
      target: { value: "ПОЛОЖЕНИЕ\n\nНачало соревнований в 10:15." },
    });
    await user.click(screen.getByRole("button", { name: "Parse pasted text" }));
    await user.click(screen.getByRole("button", { name: "Apply to tournament" }));
    expect(onApply).toHaveBeenCalledTimes(1);
    const patch = onApply.mock.calls[0][0] as Partial<api.SecretaryInput>;
    expect(patch.name).toBe("Original Cup");
    expect(patch.dayPlan?.start).toBe("10:15");
    expect(patch.dayPlan?.end).toBe("19:30");
    expect(patch.dayPlan?.breakMinutes).toBe(15);
  });
});
