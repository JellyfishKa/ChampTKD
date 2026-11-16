import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { SecretarySignupRow } from "../../api";
import { ApplicantEditor } from "../ApplicantEditor";
import { Teams } from "../Teams";
import { SavedEntryEditor } from "../SavedEntryEditor";
import { registeredSecretaryWorkbooks } from "../../api";
vi.mock("../../api");
import { Mandate } from "../Mandate";

beforeEach(async () => { await initI18n("en"); });

const signup: SecretarySignupRow = {
  rowNo: 1, fullName: "Example Athlete", birthDate: "01.01.2010", sex: "M", sportQual: "", techQual: "1 dan",
  weight: "60", disciplines: "sparring", city: "", region: "", district: "", department: "", club: "Existing club", coach: "", medical: "yes",
};

test("switching athletes cannot silently discard a pending saved-entry correction", async () => {
  vi.mocked(registeredSecretaryWorkbooks).mockImplementation(async (kind) => kind === "signup"
    ? [{ kind: "signup", data: [signup, { ...signup, rowNo: 2, fullName: "Second Athlete" }] }] : []);
  const onDirtyChange = vi.fn();
  render(<SavedEntryEditor busy={false} onSave={vi.fn()} onDirtyChange={onDirtyChange} />);
  fireEvent.change(await screen.findByLabelText("Full name"), { target: { value: "Corrected Athlete" } });
  expect(onDirtyChange).toHaveBeenLastCalledWith(true);
  fireEvent.change(screen.getByLabelText("Athlete"), { target: { value: "2" } });
  fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  expect(screen.getByLabelText("Full name")).toHaveValue("Corrected Athlete");
  fireEvent.change(screen.getByLabelText("Athlete"), { target: { value: "2" } });
  fireEvent.click(screen.getByRole("button", { name: "Discard and continue" }));
  expect(screen.getByLabelText("Full name")).toHaveValue("Second Athlete");
  expect(onDirtyChange).toHaveBeenLastCalledWith(false);
});

test("shared applicant values fill blanks, normalize spaces, and preserve existing details unless requested", () => {
  const onChange = vi.fn();
  render(<ApplicantEditor input={{ name: "Cup", signups: "", signupRows: [signup] }} busy={false} onChange={onChange} />);
  fireEvent.change(screen.getAllByLabelText("Region")[0], { target: { value: "  Example   Region  " } });
  fireEvent.change(screen.getAllByLabelText("Club")[0], { target: { value: "New club" } });
  fireEvent.change(screen.getAllByLabelText("Federation")[0], { target: { value: "  Example  federation " } });
  fireEvent.click(screen.getByRole("button", { name: "Apply to 1 rows" }));
  expect(onChange).toHaveBeenLastCalledWith({ signupRows: [{ ...signup, region: "Example Region", federation: "Example federation" }] });
  fireEvent.click(screen.getByRole("checkbox", { name: "Also replace existing values" }));
  fireEvent.click(screen.getByRole("button", { name: "Apply to 1 rows" }));
  expect(onChange).toHaveBeenLastCalledWith({ signupRows: [{ ...signup, region: "Example Region", club: "New club", federation: "Example federation" }] });
});

test("World Cup accepts three members from different clubs", () => {
  const onChange = vi.fn();
  render(<Teams athletes={[1, 2, 3].map((id) => ({ id, name: `Athlete ${id}`, club: `Club ${id}`, weightGrams: 60000, admitted: true }))}
    teams={[]} busy={false} worldCup regionalQuota={false} onRulesChange={vi.fn()} onChange={onChange} />);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "Regional team" } });
  for (const id of [1, 2, 3]) fireEvent.click(screen.getByRole("checkbox", { name: new RegExp(`Athlete ${id}`) }));
  fireEvent.click(screen.getByRole("button", { name: /Add team/ }));
  expect(onChange).toHaveBeenCalledWith([{ name: "Regional team", discipline: "sparring", memberIds: [1, 2, 3] }]);
});

test("correction source defaults payment and is sent with the changed values", async () => {
  const onApply = vi.fn().mockResolvedValue(true);
  render(<Mandate athletes={[{ id: 1, name: "Example", club: "Club", weightGrams: 60000, admitted: true }]} busy={false} onApply={onApply} onExport={vi.fn()} />);
  fireEvent.change(screen.getByLabelText("Correction source"), { target: { value: "email" } });
  expect(screen.getByRole("checkbox", { name: "Paid" })).not.toBeChecked();
  fireEvent.change(screen.getByRole("spinbutton"), { target: { value: "61" } });
  fireEvent.submit(screen.getByRole("spinbutton").closest("form")!);
  expect(onApply).toHaveBeenCalledWith("1\t61\tyes\t\t\temail\tno");
  await waitFor(() => expect(screen.getByRole("spinbutton")).toHaveValue(60));
});

test("LDJ discipline edits preserve the actual enum and boolean JSON shape", () => {
  const onChange = vi.fn();
  const row = { row_no: 1, document: "на оформлении", full_name: "Example", birth_date: "01.01.2010", sex: "M", sport_qual: "", tech_qual: "1 дан", weight: "60", disciplines: [[{ Sparring: "Standard" }, true], ["Tul", false]], department: "", club: "Club", coach: "" } as import("../../api").SecretaryLdjRow;
  const file = { id: 1, source_name: "ldj.xlsx", region: "Region", rows: [row] };
  render(<ApplicantEditor input={{ name: "Cup", signups: "", ldjFiles: [file] }} busy={false} onChange={onChange} />);
  fireEvent.change(screen.getByLabelText("Apply to workbook"), { target: { value: "0" } });
  fireEvent.click(screen.getByText("Edit athlete details"));
  fireEvent.click(screen.getByRole("checkbox", { name: "Tul", hidden: true }));
  expect(onChange).toHaveBeenCalledWith({ ldjFiles: [{ ...file, rows: [{ ...row, disciplines: [[{ Sparring: "Standard" }, true], ["Tul", true]] }] }] });
});

test("saved entry correction submits stable entry id and preserves the document", async () => {
  const row = { ...signup, rowNo: 7 };
  vi.mocked(registeredSecretaryWorkbooks).mockImplementation(async (kind) => kind === "signup" ? [{ kind: "signup", data: [row] }] : [{ kind: "ldj", data: { id: 1, source_name: "Region", region: "Region", rows: [{ row_no: 1, full_name: row.fullName, birth_date: row.birthDate, sex: row.sex, document: "RU-00-000001", sport_qual: "", tech_qual: "1 дан", weight: "60", disciplines: [], department: "", club: "", coach: "" }] } }]);
  const onSave = vi.fn().mockResolvedValue(true);
  render(<SavedEntryEditor busy={false} onSave={onSave} />);
  const name = await screen.findByLabelText("Full name");
  fireEvent.change(name, { target: { value: "Corrected Name" } });
  fireEvent.click(screen.getByRole("button", { name: "Save corrections" }));
  expect(onSave).toHaveBeenCalledWith({ entryId: 7, row: { ...row, fullName: "Corrected Name" }, document: "RU-00-000001", source: "email", paid: false });
});
