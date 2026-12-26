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

test("chooses only visible groups of a discipline and shows the load of all mats", () => {
  const onAssign = vi.fn();
  render(<MatPlanner {...props} visibleIds={["a", "c"]} divisions={[
    { ...divisions[0], discipline: "tul", boutCount: 5 },
    { ...divisions[1], discipline: "tul", boutCount: 3, mat: 1 },
    { ...divisions[2], discipline: "scored", performanceCount: 6, mat: 2 },
  ]} onAssign={onAssign} />);
  expect(screen.getByText("Mat 1 · 2 groups · 8 bouts and attempts")).toBeVisible();
  expect(screen.getByText("Mat 2 · 1 groups · 6 bouts and attempts")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Choose groups · 2" }));
  fireEvent.click(screen.getByRole("button", { name: /Select Tul · 1/i }));
  expect(screen.getByRole("checkbox", { name: "Select all shown" })).toBePartiallyChecked();
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "2" } });
  fireEvent.click(screen.getByRole("button", { name: "Assign to mat 2 · 1" }));
  expect(onAssign).toHaveBeenCalledExactlyOnceWith(["a"], 2);
});

test("previews the complete day, reserves a scoring-only mat and allows editing the junior preset", () => {
  const onAutoPlan = vi.fn();
  const groups = [
    { ...divisions[0], name: "Спарринг, Юниоры, 14-17 лет, от 1 дан", discipline: "sparring" as const },
    { ...divisions[1], name: "Туль, Юниорки, 14–17 лет, 4 гуп - 1 гуп", discipline: "tul" as const },
    { ...divisions[2], name: "Tul girls", discipline: "tul" as const },
    { ...divisions[2], id: "p", name: "Сила удара", mat: 3, discipline: "scored" as const },
  ];
  render(<MatPlanner {...props} divisions={groups} created={[2, 3]} seniorIds={["b", "p"]}
    visibleIds={["a"]} onAssign={vi.fn()} onAutoPlan={onAutoPlan} />);
  fireEvent.click(screen.getByRole("button", { name: "Automatic assignment" }));
  expect(screen.getByRole("checkbox", { name: /Mat №3/ })).not.toBeChecked();
  fireEvent.click(screen.getByRole("checkbox", { name: "Mat №1" }));
  fireEvent.click(screen.getByRole("checkbox", { name: "Mat №2" }));
  expect(screen.getByRole("button", { name: "Apply plan" })).toBeDisabled();
  fireEvent.click(screen.getByRole("checkbox", { name: "Mat №1" }));
  fireEvent.click(screen.getByRole("checkbox", { name: "Mat №2" }));
  fireEvent.change(screen.getByLabelText("Priority mat"), { target: { value: "2" } });
  fireEvent.click(screen.getByRole("button", { name: /Select juniors/ }));
  expect(screen.getByRole("checkbox", { name: /Спарринг/ })).toBeChecked();
  expect(screen.getByRole("checkbox", { name: /Юниорки/ })).toBeChecked();
  expect(screen.queryByRole("checkbox", { name: /Сила удара/ })).toBeNull();
  const optional = screen.getByRole("checkbox", { name: /Tul girls/ });
  fireEvent.click(optional);
  expect(optional).toBeChecked();
  fireEvent.click(optional);
  expect(screen.getByText(/Day 1 · mat 2 · 2 groups/)).toBeVisible();
  expect(onAutoPlan).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Apply plan" }));
  expect(onAutoPlan).toHaveBeenCalledExactlyOnceWith([
    { id: "b", mat: 2 }, { id: "a", mat: 2 }, { id: "c", mat: 1 }, { id: "p", mat: 3 },
  ]);
});
