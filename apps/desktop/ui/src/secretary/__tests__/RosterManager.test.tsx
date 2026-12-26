import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { SecretarySignupRow, SecretarySummary } from "../../api";
import { RosterManager } from "../RosterManager";

beforeEach(async () => { await initI18n("en"); });

const baseRows: SecretarySignupRow[] = [
  {
    sourceFile: "ВИГОР.xlsx",
    rowNo: 1,
    fullName: "Токарева Зоя Денисовна",
    birthDate: "28.03.2017",
    sex: "ж",
    sportQual: "",
    techQual: "7 гуп",
    weight: "",
    disciplines: "Туль, Силомер",
    city: "",
    region: "Пензенская область",
    district: "ПФО",
    department: "СамФСО",
    club: "ВИГОР",
    coach: "Жуков Сергей Александрович",
    medical: "",
  },
  {
    sourceFile: "Мордовия.xlsx",
    rowNo: 2,
    fullName: "Овсянникова Арина Антоновна",
    birthDate: "27.08.2015",
    sex: "ж",
    sportQual: "",
    techQual: "10 гуп",
    weight: "",
    disciplines: "Туль, Силомер",
    city: "",
    region: "Республика Мордовия",
    district: "ПФО",
    department: "СамФСО",
    club: "РФСОО ФТ МФТ РМ",
    coach: "Маклаков Сергей Александрович",
    medical: "",
  },
];

const summary: SecretarySummary = {
  athleteCount: 2,
  clubCount: 2,
  divisionCount: 1,
  boutCount: 0,
  divisions: [
    {
      id: "34",
      name: "Туль, Девушки, 10-11 лет, 10 гуп",
      athleteCount: 1,
      boutCount: 0,
      mat: 1,
      discipline: "tul",
      entrants: [{ id: 1, name: "Овсянникова Арина Антоновна", participant: { Athlete: 1 } }],
    },
  ],
};

test("filters roster, opens athlete card modal, edits fields, adds and deletes", async () => {
  const onReplace = vi.fn().mockResolvedValue(true);
  render(<RosterManager rows={baseRows} summary={summary} busy={false} onReplaceRows={onReplace} />);

  // Shows category tag in table
  expect(screen.getByText("Туль, Девушки, 10-11 лет, 10 гуп (1)")).toBeInTheDocument();

  // Search filters rows (supports multi-word + category match)
  fireEvent.change(screen.getByLabelText("Search by name, club, coach, grade…"), { target: { value: "овсянникова 10" } });
  expect(screen.queryByText("Токарева Зоя Денисовна")).not.toBeInTheDocument();

  // Open card modal and save discipline edit
  fireEvent.click(screen.getByRole("button", { name: "Овсянникова Арина Антоновна" }));
  const dlg = screen.getByRole("dialog");
  expect(dlg).toHaveTextContent("Athlete card: Овсянникова Арина Антоновна");
  fireEvent.click(within(dlg).getByRole("checkbox", { name: "Спарринг" }));
  fireEvent.click(within(dlg).getByRole("button", { name: "Save and regroup" }));
  await waitFor(() => expect(onReplace).toHaveBeenCalledTimes(1));
  expect(onReplace.mock.calls[0][0][1].disciplines).toContain("Спарринг");

  // Delete with two-step confirmation inside modal
  fireEvent.click(screen.getByRole("button", { name: "Овсянникова Арина Антоновна" }));
  const dlg2 = screen.getByRole("dialog");
  fireEvent.click(within(dlg2).getByRole("button", { name: "Delete" }));
  fireEvent.click(within(dlg2).getByRole("button", { name: "Confirm delete" }));
  await waitFor(() => expect(onReplace).toHaveBeenCalledTimes(2));
  expect(onReplace.mock.calls[1][0]).toHaveLength(1);
});

test("quick discipline checkboxes use valid backend names and preserve distinct programmes", async () => {
  const onReplace = vi.fn().mockResolvedValue(true);
  const mixedRows: SecretarySignupRow[] = [
    {
      ...baseRows[0],
      disciplines: "Спецтехника, Традиционный спарринг, Детский силовой тест",
    },
  ];
  render(<RosterManager rows={mixedRows} summary={null} busy={false} onReplaceRows={onReplace} />);
  fireEvent.click(screen.getByRole("button", { name: mixedRows[0].fullName }));
  const dlg = screen.getByRole("dialog");
  fireEvent.click(within(dlg).getByRole("checkbox", { name: "Разбивание досок" }));
  fireEvent.click(within(dlg).getByRole("checkbox", { name: "Спарринг" }));
  fireEvent.click(within(dlg).getByRole("checkbox", { name: "Силомер" }));
  fireEvent.click(within(dlg).getByRole("button", { name: "Save and regroup" }));
  await waitFor(() => expect(onReplace).toHaveBeenCalledTimes(1));
  const updated: string = onReplace.mock.calls[0][0][0].disciplines;
  expect(updated).toContain("Спецтехника");
  expect(updated).toContain("Традиционный спарринг");
  expect(updated).toContain("Детский силовой тест");
  expect(updated).toContain("Разбивание досок");
  expect(updated).toContain("Спарринг");
  expect(updated).toContain("Силомер");
});


test("editing only the coach does not rewrite imported name or birth date", async () => {
  const onReplace = vi.fn().mockResolvedValue(true);
  const row = { ...baseRows[0], fullName: "  Example Athlete  ", birthDate: " 01.01.2010 " };
  render(<RosterManager rows={[row]} summary={null} busy={false} onReplaceRows={onReplace} />);
  fireEvent.click(screen.getByRole("button", { name: "Example Athlete" }));
  const dialog = within(screen.getByRole("dialog"));
  fireEvent.change(dialog.getByLabelText("Coach"), { target: { value: "Replacement Coach" } });
  fireEvent.click(dialog.getByRole("button", { name: "Save and regroup" }));
  await waitFor(() => expect(onReplace).toHaveBeenCalledWith([{ ...row, coach: "Replacement Coach" }]));
});
