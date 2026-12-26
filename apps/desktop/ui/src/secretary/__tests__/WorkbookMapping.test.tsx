import { fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import * as api from "../../api";
import { WorkbookMapping } from "../WorkbookMapping";
import { changedRoster, replaceSignupFile } from "../roster";

vi.mock("../../api");
beforeEach(async () => { vi.resetAllMocks(); await initI18n("en"); });

test("maps a nonstandard sheet and keeps sports qualification and declared weight category", async () => {
  const workbook = { sourceName: "sample.xlsx", sheets: [{ name: "Entries", rows: {
    "3": { "0": "ФИО", "1": "Дата рождения", "2": "Дисциплины", "3": "Разряд или звание", "4": "Весовая категория" },
    "4": { "0": "Иванов Иван", "1": "01.01.2010", "2": "Спарринг", "3": "КМС", "4": "до 45 кг" },
  } }] };
  render(<WorkbookMapping workbook={workbook} kind="signup" busy={false} error={null} onClose={vi.fn()} onReload={vi.fn()} onImport={(action) => void action()} />);
  expect(screen.getByLabelText("Разряд или звание")).toHaveValue("3");
  expect(screen.getByLabelText("Весовая категория")).toHaveValue("4");
  fireEvent.click(screen.getByRole("button", { name: "Validate and add" }));
  expect(api.importMappedSecretaryWorkbook).toHaveBeenCalledWith(workbook, 0, 3, expect.objectContaining({ "Разряд или звание": 3, "Весовая категория": 4 }), "", "signup");
  fireEvent.change(screen.getByLabelText("ФИО *"), { target: { value: "" } });
  expect(screen.getByRole("button", { name: "Validate and add" })).toBeDisabled();
  expect(within(screen.getByRole("dialog")).getAllByText("Иванов Иван").length).toBeGreaterThan(0);
});

test("finds the full athlete name header below a club title and ignores coach and first name fields", () => {
  const workbook = { sourceName: "club.xlsx", sheets: [{ name: "Entries", rows: {
    "0": { "0": "Заявка клуба", "1": "ФИО тренера" },
    "1": { "0": "Имя", "1": "Фамилия Имя Отчество", "2": "Дата рождения", "3": "Спарринг" },
    "2": { "0": "Иван", "1": "Тестов Иван", "2": "01.01.2014", "3": "+" },
  } }] };
  render(<WorkbookMapping workbook={workbook} kind="signup" busy={false} error={null} onClose={vi.fn()} onReload={vi.fn()} onImport={(action) => void action()} />);
  fireEvent.click(screen.getByRole("button", { name: "Validate and add" }));
  expect(api.importMappedSecretaryWorkbook).toHaveBeenCalledWith(workbook, 0, 1, expect.objectContaining({ "ФИО": 1, "Дата рождения": 2, "Спарринг": 3 }), "", "signup");
});

test("shows the invalid original row while keeping the dialog open", () => {
  const workbook = { sourceName: "sample.xlsx", sheets: [{ name: "Sheet", rows: { "0": { "0": "ФИО" }, "7": { "0": "Ошибочная строка", "1": "bad weight" } } }] };
  const reload = vi.fn();
  render(<WorkbookMapping workbook={workbook} kind="signup" busy={false} error="Check the weight in row 8." onClose={vi.fn()} onReload={reload} onImport={vi.fn()} />);
  expect(screen.getByRole("alert")).toHaveTextContent("row 8");
  expect(screen.getByText("8: Ошибочная строка · bad weight", { selector: "p" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Open corrected file" }));
  expect(reload).toHaveBeenCalledOnce();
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

test("replacing a signup preserves ordinal entries, measured weights and plan when only coaches change", () => {
  const first: api.SecretarySignupRow = {
    rowNo: 7, fullName: "First athlete", birthDate: "01.01.2010", sex: "M", sportQual: "", techQual: "1 dan",
    weight: "60", disciplines: "sparring", city: "", region: "", district: "", department: "", club: "Club",
    coach: "Old coach", medical: "", sourceFile: "north.xlsx",
  };
  const second = { ...first, fullName: "Second athlete", rowNo: 8 };
  const other = { ...first, fullName: "Other athlete", sourceFile: "south.xlsx" };
  const input: api.SecretaryInput = {
    name: "Draft", signups: "", signupRows: [first, second, other],
    groupEdits: [{ kind: "merge", source: "1", target: "2" }], matByDivision: { "1": 2 },
  };
  const replacement = replaceSignupFile(input.signupRows!, [{ ...second }, { ...first, weight: "", coach: "New coach" }], "corrected.xlsx", "north.xlsx");
  expect(replacement.rows?.map((row) => row.fullName)).toEqual(["First athlete", "Second athlete", "Other athlete"]);
  expect(replacement.rows?.[0]).toMatchObject({ weight: "60", coach: "New coach" });
  expect(changedRoster(input, { signupRows: replacement.rows }).groupEdits).toBe(input.groupEdits);
  const replaceFirst = (patch: Partial<api.SecretarySignupRow>) =>
    changedRoster(input, { signupRows: [{ ...first, ...patch }, second, other] });
  expect(replaceFirst({ coach: "New", fullName: "  First   athlete  " }).matByDivision).toBe(input.matByDivision);
  expect(replaceFirst({ fullName: "Other name" }).matByDivision).toBeUndefined();
  expect(replaceFirst({ rowNo: 6 }).matByDivision).toBeUndefined();
  expect(replaceFirst({ weightCategory: "-65" }).matByDivision).toBeUndefined();
  expect(changedRoster(input, { signupRows: [second, other] }).matByDivision).toBeUndefined();
  expect(replaceSignupFile(input.signupRows!, [other], "third.xlsx").existing?.sourceFile).toBe("south.xlsx");
  const sameName = replaceSignupFile(input.signupRows!, [{ ...other, fullName: "New athlete" }], "north.xlsx");
  expect(sameName.rows?.map((row) => row.sourceFile)).toEqual(["north.xlsx", "north.xlsx", "south.xlsx", "north.xlsx (2)"]);
});

test("auto-maps legacy MFT LDJ headers and pre-fills region from preamble", () => {
  const workbook = {
    sourceName: "ВИГОР.xlsx",
    sheets: [{
      name: "список спортсменов",
      rows: {
        "8": { "3": "Список участников соревнований от региона :", "7": "Пензенская область" },
        "10": {
          "1": "№", "2": "№ паспорта", "3": "ФИО", "4": "пол", "5": "дата рождения",
          "6": "спорт квал", "7": "техн квал", "8": "весовая \nкатегория",
          "9": "масоги", "10": "туль", "11": "сила", "12": "спец техн",
          "13": "ведомство", "14": "клуб", "15": "тренер",
        },
        "11": {
          "2": "53895", "3": "Алексеев Иван Сергеевич", "4": "м", "5": "01.06.2013",
          "6": "1 Юн.", "7": "1 гуп", "8": "50",
          "9": "+", "10": "+", "11": "+", "12": "-",
          "13": "СамФСО", "14": "ВИГОР", "15": "Щербаков Артём Викторович",
        },
      },
    }],
  };
  render(<WorkbookMapping workbook={workbook} kind="ldj" busy={false} error={null} onClose={vi.fn()} onReload={vi.fn()} onImport={(action) => void action()} />);
  expect(screen.getByRole("button", { name: "Validate and add" })).toBeEnabled();
  fireEvent.click(screen.getByRole("button", { name: "Validate and add" }));
  expect(api.importMappedSecretaryWorkbook).toHaveBeenCalledWith(
    workbook,
    0,
    10,
    expect.objectContaining({
      "Паспорт спортсмена или дан-карта": 2,
      "ФИО": 3,
      "Пол": 4,
      "Дата рождения": 5,
      "Спортивная квалификация": 6,
      "Техническая квалификация": 7,
      "Вес, кг": 8,
      "Спарринг": 9,
      "Туль": 10,
      "Силомер": 11,
      "Спецтехника": 12,
      "СамФСО": 13,
      "ДЮСШ, клуб": 14,
      "ФИО тренера": 15,
    }),
    "Пензенская область",
    "ldj",
  );
});
