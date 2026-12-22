import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { initI18n } from "../../i18n";
import { CategorySchemeEditor, parseCategoryRules } from "../CategorySchemeEditor";
import { GroupSettings } from "../GroupSettings";
import { ApplicantEditor } from "../ApplicantEditor";
import { Mandate } from "../Mandate";
import { Workbooks } from "../Workbooks";
import type { SecretaryLdjRow, SecretarySignupRow } from "../../api";

beforeEach(async () => { await initI18n("en"); });

test("constructor preserves a category named Name and normalizes Russian input without hiding weights", () => {
  const row = "Name\tличные\tм\t6\t8\t10 гуп\t1 гуп\tспарринг\t25;30";
  const parsed = parseCategoryRules(row);
  expect(parsed).toHaveLength(1);
  expect(parsed?.[0].slice(0, 3)).toEqual(["Name", "individual", "M"]);
  render(<CategorySchemeEditor value={row} busy={false} onApply={vi.fn()} />);
  expect(screen.getByLabelText("Weight limits, kg (separate with ;) 1")).toHaveValue("25;30");
});

test("constructor accumulates edits until Apply and serializes backend fields", async () => {
  const user = userEvent.setup(); const onApply = vi.fn(); const onDirtyChange = vi.fn();
  render(<CategorySchemeEditor value="" busy={false} onApply={onApply} onDirtyChange={onDirtyChange} />);
  await user.click(screen.getByRole("button", { name: "Add category rule" }));
  await user.type(screen.getByLabelText("Category name 1"), "Young boys");
  await user.type(screen.getByLabelText("Weight limits, kg (separate with ;) 1"), "25;30");
  expect(onApply).not.toHaveBeenCalled(); expect(onDirtyChange).toHaveBeenLastCalledWith(true);
  await user.click(screen.getByRole("button", { name: "Apply category rules" }));
  expect(onApply).toHaveBeenCalledWith("Young boys\tindividual\tM\t6\t\t\t\tСпарринг\t25;30\tstandard\t1\t");
});

test("constructor Undo restores the applied rule and clears editor dirty state", async () => {
  const user = userEvent.setup(); const onDirtyChange = vi.fn();
  render(<CategorySchemeEditor value={["Boys", "individual", "M", "6", "8", "", "", "Спарринг", "25"].join("\t")} busy={false} onApply={vi.fn()} onDirtyChange={onDirtyChange} />);
  await user.clear(screen.getByLabelText("Category name 1")); await user.type(screen.getByLabelText("Category name 1"), "Changed");
  await user.click(screen.getByRole("button", { name: "Undo editor changes" }));
  expect(screen.getByLabelText("Category name 1")).toHaveValue("Boys");
  expect(onDirtyChange).toHaveBeenLastCalledWith(false);
});

test("constructor shows tul options only for tul and attempts only for scored disciplines", async () => {
  const user = userEvent.setup();
  render(<CategorySchemeEditor value={["Boys", "individual", "M", "6", "8", "", "", "Спарринг", "25"].join("\t")} busy={false} onApply={vi.fn()} />);
  await user.selectOptions(screen.getByLabelText("Discipline 1"), "Туль");
  expect(screen.getByLabelText("Tuls per meeting 1")).toBeInTheDocument();
  expect(screen.queryByLabelText("Weight limits, kg (separate with ;) 1")).not.toBeInTheDocument();
  await user.selectOptions(screen.getByLabelText("Discipline 1"), "Традиционный спарринг");
  expect(screen.queryByLabelText("Scored attempts 1")).not.toBeInTheDocument();
  await user.selectOptions(screen.getByLabelText("Discipline 1"), "Силомер");
  expect(screen.getByLabelText("Scored attempts 1")).toBeInTheDocument();
  expect(screen.queryByLabelText("Tuls per meeting 1")).not.toBeInTheDocument();
});

test("changing a custom scheme to a template requires confirmation and cancel preserves it", async () => {
  const user = userEvent.setup(); const onChange = vi.fn();
  render(<GroupSettings input={{ name: "Cup", signups: "", categoryRules: "Boys\tindividual\tM\t6\t8\t\t\tСпарринг\t25", categoryCodes: { one: "10101" } }} busy={false} onChange={onChange} />);
  expect(screen.getByLabelText("Category template")).toHaveValue("custom");
  await user.selectOptions(screen.getByLabelText("Category template"), "20");
  expect(onChange).not.toHaveBeenCalled();
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
  expect(screen.getByLabelText("Category template")).toHaveValue("custom");
  await user.selectOptions(screen.getByLabelText("Category template"), "20");
  await user.click(screen.getByRole("button", { name: "Apply settings" }));
  expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ legacySchemeId: 20, categoryRules: "", categoryCodes: undefined }));
});

test("replacing unapplied scratch rules confirms discard even when applied rules were empty", async () => {
  const user = userEvent.setup(); const onChange = vi.fn(); const onDirtyChange = vi.fn();
  render(<GroupSettings input={{ name: "Cup", signups: "" }} busy={false} onChange={onChange} onDirtyChange={onDirtyChange} />);
  await user.selectOptions(screen.getByLabelText("Category template"), "custom");
  await user.click(screen.getByRole("button", { name: "Add category rule" }));
  await user.type(screen.getByLabelText("Category name 1"), "Scratch");
  await user.selectOptions(screen.getByLabelText("Category template"), "20");
  expect(onChange).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.getByLabelText("Category name 1")).toHaveValue("Scratch");
  await user.selectOptions(screen.getByLabelText("Category template"), "20");
  await user.click(screen.getByRole("button", { name: "Apply settings" }));
  expect(onDirtyChange).toHaveBeenLastCalledWith(false);
  expect(screen.queryByLabelText("Category name 1")).not.toBeInTheDocument();
});

test("removing an earlier LDJ keeps the selected workbook and subsequent edits target its stable identity", async () => {
  const user = userEvent.setup(); const onChange = vi.fn();
  const row: SecretaryLdjRow = { row_no: 1, document: "", full_name: "Athlete", birth_date: "2010-01-01", sex: "M", sport_qual: "", tech_qual: "", weight: "50", disciplines: [], department: "", club: "", coach: "" };
  const files = [1, 2].map((id) => ({ id, source_name: `${id}.xlsx`, region: `Region ${id}`, rows: [row] }));
  const { rerender } = render(<ApplicantEditor input={{ name: "Cup", signups: "", ldjFiles: files }} busy={false} onChange={onChange} />);
  await user.selectOptions(screen.getByLabelText("Apply to workbook"), "1");
  rerender(<ApplicantEditor input={{ name: "Cup", signups: "", ldjFiles: [files[1]] }} busy={false} onChange={onChange} />);
  expect(screen.getByRole("option", { name: "2.xlsx (1)" })).toHaveProperty("selected", true);
  await user.type(screen.getAllByLabelText("Club")[0], "Chosen club");
  await user.click(screen.getByRole("button", { name: "Apply to 1 rows" }));
  expect(onChange).toHaveBeenCalledWith({ ldjFiles: [{ ...files[1], rows: [{ ...row, club: "Chosen club" }] }] });
});

test("mandate output is blocked while corrections are unsaved, with an explanation", async () => {
  const user = userEvent.setup(); const onExport = vi.fn();
  render(<Mandate athletes={[{ id: 1, name: "Alex", club: "North", admitted: true, weightGrams: 50000 }]} busy={false} onApply={vi.fn()} onExport={onExport} />);
  await user.clear(screen.getByLabelText("Weight for Alex")); await user.type(screen.getByLabelText("Weight for Alex"), "51");
  expect(screen.getByRole("button", { name: /Print/ })).toBeDisabled();
  expect(screen.getByRole("button", { name: /Export/ })).toBeDisabled();
  expect(screen.getByRole("status")).toHaveTextContent("Save corrections before printing or exporting");
  expect(onExport).not.toHaveBeenCalled();
});

test("removing an imported workbook supports cancellation before removing its rows", async () => {
  const user = userEvent.setup(); const remove = vi.fn();
  render(<Workbooks busy={false} signups={[]} ldjFiles={[{ id: 1, source_name: "north.xlsx", region: "North", rows: [] }]} onImport={vi.fn()} onExport={vi.fn()} onClearSignups={vi.fn()} onRemoveLdj={remove} onReplaceSignup={vi.fn()} onRemoveSignup={vi.fn()} />);
  await user.click(screen.getByRole("button", { name: "Remove federation roster" }));
  expect(remove).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.getByText(/north.xlsx/)).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Remove federation roster" }));
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Remove" }));
  expect(remove).toHaveBeenCalledWith(0);
});

test("weighing batches multiple athletes and rejects an invalid weight", async () => {
  const user = userEvent.setup();
  const save = vi.fn();
  const rows = ["First", "Second"].map((fullName, index): SecretarySignupRow => ({
    rowNo: index + 7, fullName, birthDate: "2010-01-01", sex: "M", sportQual: "",
    techQual: "4 gup", weight: "", weightCategory: "до 60 кг", disciplines: "sparring",
    city: "", region: "", district: "", department: "", club: "", coach: "", medical: "",
  }));
  render(<Workbooks busy={false} signups={rows} ldjFiles={[]} onImport={vi.fn()} onExport={vi.fn()}
    onClearSignups={vi.fn()} onRemoveLdj={vi.fn()} onSaveWeights={save} onReplaceSignup={vi.fn()} onRemoveSignup={vi.fn()} />);
  const first = screen.getByLabelText("Measured weight, kg — First");
  const second = screen.getByLabelText("Measured weight, kg — Second");
  const submit = screen.getByRole("button", { name: "Save measured weights" });
  await user.type(first, "300,001");
  await user.type(second, "59.8");
  expect(first).toHaveAttribute("aria-invalid", "true");
  expect(submit).toBeDisabled();
  await user.clear(first);
  await user.type(first, "60,1");
  await user.click(submit);
  expect(save).toHaveBeenCalledWith({ 0: "60,1", 1: "59.8" });
});

test("SEC-08: pending weight edit in file B survives deleting file A", async () => {
  const user = userEvent.setup();
  const save = vi.fn();
  const rowA: SecretarySignupRow = {
    sourceFile: "A.xlsx", rowNo: 2, fullName: "Alpha", birthDate: "2010-01-01", sex: "M", sportQual: "",
    techQual: "4 gup", weight: "", weightCategory: "", disciplines: "sparring",
    city: "", region: "", district: "", department: "", club: "North", coach: "", medical: "",
  };
  const rowB: SecretarySignupRow = {
    sourceFile: "B.xlsx", rowNo: 2, fullName: "Beta", birthDate: "2010-02-02", sex: "M", sportQual: "",
    techQual: "4 gup", weight: "", weightCategory: "", disciplines: "sparring",
    city: "", region: "", district: "", department: "", club: "South", coach: "", medical: "",
  };
  const { rerender } = render(
    <Workbooks busy={false} signups={[rowA, rowB]} ldjFiles={[]} onImport={vi.fn()} onExport={vi.fn()}
      onClearSignups={vi.fn()} onRemoveLdj={vi.fn()} onSaveWeights={save} onReplaceSignup={vi.fn()} onRemoveSignup={vi.fn()} />,
  );
  await user.type(screen.getByLabelText("Measured weight, kg — Beta"), "61.5");
  rerender(
    <Workbooks busy={false} signups={[rowB]} ldjFiles={[]} onImport={vi.fn()} onExport={vi.fn()}
      onClearSignups={vi.fn()} onRemoveLdj={vi.fn()} onSaveWeights={save} onReplaceSignup={vi.fn()} onRemoveSignup={vi.fn()} />,
  );
  expect(screen.getByLabelText("Measured weight, kg — Beta")).toHaveValue("61.5");
  await user.click(screen.getByRole("button", { name: "Save measured weights" }));
  expect(save).toHaveBeenCalledWith({ 0: "61.5" });
});

test("SEC-V1 & SEC-V3: Mandate captures source/paid per edited row and clears reverted edits", async () => {
  const user = userEvent.setup();
  const onApply = vi.fn().mockResolvedValue(true);
  render(
    <Mandate
      athletes={[
        { id: 1, name: "Alex", club: "North", admitted: true, weightGrams: 50000 },
        { id: 2, name: "Sam", club: "South", admitted: true, weightGrams: 60000 },
      ]}
      busy={false}
      onApply={onApply}
      onExport={vi.fn()}
    />,
  );
  // Edit Alex under default mandate/paid.
  const alexWeight = screen.getByLabelText("Weight for Alex");
  await user.clear(alexWeight);
  await user.type(alexWeight, "51");

  // Switch toolbar to email (which unchecks paid) and edit Sam.
  await user.selectOptions(screen.getByLabelText("Correction source"), "email");
  const samWeight = screen.getByLabelText("Weight for Sam");
  await user.clear(samWeight);
  await user.type(samWeight, "62");

  // SEC-V3: revert Sam back to 60 -> dirty count drops to 1 (Alex only).
  await user.clear(samWeight);
  await user.type(samWeight, "60");
  expect(screen.getByRole("button", { name: "Save corrections (1)" })).toBeEnabled();

  // Edit Sam again under email/unpaid and save.
  await user.clear(samWeight);
  await user.type(samWeight, "62");
  await user.click(screen.getByRole("button", { name: "Save corrections (2)" }));
  expect(onApply).toHaveBeenCalledWith(
    "1\t51\tyes\t\t\tmandate\tyes\n2\t62\tyes\t\t\temail\tno",
  );
});
