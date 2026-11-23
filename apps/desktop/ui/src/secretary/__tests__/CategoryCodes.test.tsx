import { useState } from "react";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { CategoryCodes, numberCategoryCodes, validateCategoryCodes, type CategoryCodeDivision } from "../CategoryCodes";

const divisions: CategoryCodeDivision[] = [
  { id: "a", name: "Junior boys", mat: 1 },
  { id: "b", name: "Junior girls", mat: 2 },
  { id: "c", name: "Senior boys", mat: 1 },
  { id: "d", name: "Senior girls", mat: 1 },
];

beforeEach(async () => { await initI18n("en"); });

test("numbering resets per day and mat, preserves visible order and leading zeroes", () => {
  const original = { a: "10167", b: "10282", c: "20156", d: "10198" };
  expect(numberCategoryCodes(divisions, original)).toEqual({
    codes: { a: "10101", b: "10201", c: "20101", d: "10102" }, issues: [],
  });
  expect(original.a).toBe("10167");
  expect(numberCategoryCodes([...divisions].reverse(), {})).toEqual({
    codes: { d: "10101", c: "10102", b: "10201", a: "10103" }, issues: [],
  });
});

test("99 categories fit but the 100th refuses the entire operation", () => {
  const rows = Array.from({ length: 100 }, (_, index) => ({ id: String(index), name: `Category ${index}`, mat: 1 }));
  expect(numberCategoryCodes(rows.slice(0, 99), {}).codes["98"]).toBe("10199");
  const original = { "0": "10142" };
  expect(numberCategoryCodes(rows, original)).toEqual({ codes: original, issues: [{ id: "99", kind: "overflow" }] });
  rows[99].mat = 2;
  expect(numberCategoryCodes(rows, {}).codes["99"]).toBe("10201");
});

test("validation catches duplicate codes, malformed fields and mat mismatches", () => {
  expect(validateCategoryCodes(divisions, { a: "10101", b: "10102", c: "10101", d: "00100" })).toEqual([
    { id: "b", kind: "mat" }, { id: "a", kind: "duplicate" }, { id: "c", kind: "duplicate" }, { id: "d", kind: "format" },
  ]);
  for (const invalid of ["10001", "10100", "101001", "1a101", " 10101", "1010"]) {
    expect(validateCategoryCodes([divisions[0]], { a: invalid })).toEqual([{ id: "a", kind: "format" }]);
  }
  expect(validateCategoryCodes([{ ...divisions[0], code: "10101" }], { a: "" })).toEqual([]);
});

function Editor({ initial = {} }: { initial?: Record<string, string> }) {
  const [codes, setCodes] = useState(initial);
  return <CategoryCodes divisions={divisions} codes={codes} onChange={setCodes} busy={false} />;
}

test("changing day and manually editing codes stay visible, including errors", () => {
  render(<Editor />);
  fireEvent.change(screen.getByLabelText("Day for Junior boys"), { target: { value: "2" } });
  expect(screen.getByLabelText("Code for Junior boys")).toHaveValue("20101");
  fireEvent.change(screen.getByLabelText("Code for Senior boys"), { target: { value: "20101" } });
  expect(screen.getByRole("alert")).toHaveTextContent("Correct the category codes");
  expect(screen.getByLabelText("Code for Junior boys")).toHaveAttribute("aria-invalid", "true");
  expect(screen.getByLabelText("Code for Senior boys")).toHaveAttribute("aria-invalid", "true");
  fireEvent.change(screen.getByLabelText("Code for Senior boys"), { target: { value: "20102" } });
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

test("assigning two categories to the same day and mat chooses distinct codes", () => {
  render(<Editor />);
  fireEvent.change(screen.getByLabelText("Day for Junior boys"), { target: { value: "2" } });
  fireEvent.change(screen.getByLabelText("Day for Senior boys"), { target: { value: "2" } });
  expect(screen.getByLabelText("Code for Junior boys")).toHaveValue("20101");
  expect(screen.getByLabelText("Code for Senior boys")).toHaveValue("20102");
});

test("numbering existing codes requires explicit replacement and cancellation preserves them", () => {
  render(<Editor initial={{ a: "20142" }} />);
  fireEvent.click(screen.getByRole("button", { name: "Assign codes in plan order" }));
  const dialog = screen.getByRole("dialog");
  expect(screen.getByLabelText("Code for Junior boys")).toHaveValue("20142");
  fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.getByLabelText("Code for Junior boys")).toHaveValue("20142");
  fireEvent.click(screen.getByRole("button", { name: "Assign codes in plan order" }));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Replace codes" }));
  expect(screen.getByLabelText("Code for Junior boys")).toHaveValue("20101");
  expect(screen.getByLabelText("Code for Senior boys")).toHaveValue("10101");
  expect(screen.getByLabelText("Code for Senior girls")).toHaveValue("10102");
});

test("preserves historical code only for unchanged persisted assignment and code", () => {
  const persisted = [{ id: "a", name: "Moved", mat: 2, code: "10101" }];
  expect(validateCategoryCodes(persisted, {}, persisted)).toEqual([]);
  expect(validateCategoryCodes([{ ...persisted[0], mat: 0 }], {}, [{ ...persisted[0], mat: 0 }])).toEqual([]);
  expect(validateCategoryCodes(persisted, { a: "10301" }, persisted)).toContainEqual({ id: "a", kind: "mat" });
  expect(validateCategoryCodes([{ ...persisted[0], mat: 3 }], {}, persisted)).toContainEqual({ id: "a", kind: "mat" });
  expect(validateCategoryCodes(persisted)).toContainEqual({ id: "a", kind: "mat" });
});
