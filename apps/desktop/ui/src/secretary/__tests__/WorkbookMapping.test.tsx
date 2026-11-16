import { fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import * as api from "../../api";
import { WorkbookMapping } from "../WorkbookMapping";
import { changedRoster } from "../roster";

vi.mock("../../api");
beforeEach(async () => { vi.resetAllMocks(); await initI18n("en"); });

test("maps a nonstandard sheet and keeps sports qualification", async () => {
  const workbook = { sourceName: "sample.xlsx", sheets: [{ name: "Entries", rows: {
    "3": { "0": "ФИО", "1": "Дата рождения", "2": "Дисциплины", "3": "Разряд или звание" },
    "4": { "0": "Иванов Иван", "1": "01.01.2010", "2": "Туль", "3": "КМС" },
  } }] };
  render(<WorkbookMapping workbook={workbook} kind="signup" busy={false} error={null} onClose={vi.fn()} onImport={(action) => void action()} />);
  expect(screen.getByLabelText("Разряд или звание")).toHaveValue("3");
  fireEvent.click(screen.getByRole("button", { name: "Validate and add" }));
  expect(api.importMappedSecretaryWorkbook).toHaveBeenCalledWith(workbook, 0, 3, expect.objectContaining({ "Разряд или звание": 3 }), "", "signup");
  fireEvent.change(screen.getByLabelText("ФИО *"), { target: { value: "" } });
  expect(screen.getByRole("button", { name: "Validate and add" })).toBeDisabled();
  expect(within(screen.getByRole("dialog")).getAllByText("Иванов Иван").length).toBeGreaterThan(0);
});

test("shows the invalid original row while keeping the dialog open", () => {
  const workbook = { sourceName: "sample.xlsx", sheets: [{ name: "Sheet", rows: { "0": { "0": "ФИО" }, "7": { "0": "Ошибочная строка", "1": "bad weight" } } }] };
  render(<WorkbookMapping workbook={workbook} kind="signup" busy={false} error="Check the weight in row 8." onClose={vi.fn()} onImport={vi.fn()} />);
  expect(screen.getByRole("alert")).toHaveTextContent("row 8");
  expect(screen.getByText("8: Ошибочная строка · bad weight", { selector: "p" })).toBeInTheDocument();
});

test("changing roster retains source athletes but discards corrections keyed to shifted entry IDs", () => {
  const input: api.SecretaryInput = { name: "Draft", signups: "existing athlete", groupEdits: [{ kind: "merge", source: "1", target: "2" }], bracketEdits: [{ kind: "remove", group: "1", entrant: 3 }], entryOverrides: { "3": { fullName: "Corrected person" } }, correctionLog: [{ athleteId: 3, name: "Old person", at: 1, source: "mandate", paid: false, before: [], after: [], checkCategory: true }] };
  const result = changedRoster(input, { signupRows: [] });
  expect(result.signups).toBe("existing athlete");
  expect(result.groupEdits).toEqual([]);
  expect(result.bracketEdits).toEqual([]);
  expect(result.entryOverrides).toEqual({});
  expect(result.correctionLog).toEqual([]);
  expect(input.entryOverrides).toEqual({ "3": { fullName: "Corrected person" } });
});
