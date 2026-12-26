import { fireEvent, render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { MatPlanner } from "../MatPlanner";

beforeEach(async () => { await initI18n("en"); });
const divisions = [
  { id: "a", mat: 1, name: "Tul A", athleteCount: 6 },
  { id: "b", mat: 0, name: "Tul B", athleteCount: 4 },
  { id: "c", mat: 0, name: "Tul C", athleteCount: 3 },
];
const props = { divisions, visibleIds: ["a", "b", "c"], busy: false };

test("creates the first free mat and assigns a chosen subset without changing other groups", () => {
  const onAssign = vi.fn();
  render(<MatPlanner {...props} onAssign={onAssign} />);
  fireEvent.click(screen.getByRole("button", { name: "Create mat 2" }));
  expect(screen.getByRole("combobox")).toHaveValue("2");
  expect(screen.getByRole("button", { name: "Assign to mat 2 · 0" })).toBeDisabled();
  fireEvent.click(screen.getByRole("checkbox", { name: /Tul B/ }));
  fireEvent.click(screen.getByRole("button", { name: "Assign to mat 2 · 1" }));
  expect(onAssign).toHaveBeenCalledExactlyOnceWith(["b"], 2);
  expect(screen.getByRole("checkbox", { name: /Tul B/ })).not.toBeChecked();
});

test("respects the active filter even if groups were checked before the filter changed", () => {
  const onAssign = vi.fn();
  const { rerender } = render(<MatPlanner {...props} onAssign={onAssign} created={[3]} />);
  fireEvent.click(screen.getByRole("button", { name: "Choose groups · 3" }));
  fireEvent.click(screen.getByRole("button", { name: "Unassigned only" }));
  expect(screen.getByRole("checkbox", { name: /Tul A/ })).not.toBeChecked();
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "3" } });
  rerender(<MatPlanner {...props} visibleIds={["a", "c"]} onAssign={onAssign} created={[3]} />);
  fireEvent.click(screen.getByRole("button", { name: "Assign to mat 3 · 1" }));
  expect(onAssign).toHaveBeenCalledExactlyOnceWith(["c"], 3);
  fireEvent.click(screen.getByRole("checkbox", { name: "Select all shown" }));
  fireEvent.click(screen.getByRole("button", { name: "Assign to mat 3 · 2" }));
  expect(onAssign).toHaveBeenLastCalledWith(["a", "c"], 3);
});

test("keeps a created mat available before it has groups and caps the list at 50", () => {
  const onCreate = vi.fn();
  const common = { ...props, onCreate, onAssign: vi.fn() };
  const { rerender } = render(<MatPlanner {...common} created={[3]} />);
  fireEvent.click(screen.getByRole("button", { name: "Create mat 2" }));
  expect(onCreate).toHaveBeenCalledExactlyOnceWith(2);
  rerender(<MatPlanner {...common} created={[2, 3]} />);
  expect(screen.getByRole("combobox")).toHaveValue("2");
  rerender(<MatPlanner {...common} created={Array.from({ length: 50 }, (_, i) => i + 1)} busy />);
  expect(screen.getByText("All 50 mats created")).toBeVisible();
  expect(screen.queryByRole("button", { name: /Create mat/ })).toBeNull();
  expect(screen.getByRole("combobox")).toBeDisabled();
});
