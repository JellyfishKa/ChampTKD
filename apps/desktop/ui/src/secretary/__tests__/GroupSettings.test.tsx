import { fireEvent, render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { GroupSettings } from "../GroupSettings";

beforeEach(async () => { await initI18n("en"); });

test("the draw defaults to hierarchy and respects an explicit saved policy", () => {
  const props = { busy: false, onChange: vi.fn() };
  const input = { name: "Cup", signups: "" };
  const { rerender } = render(<GroupSettings input={input} {...props} />);
  const select = screen.getByLabelText("Separate entrants by");
  expect(select).toHaveValue("Hierarchy");
  expect(screen.getByRole("option", { name: "Coach → club → federation or region" })).toBeVisible();

  rerender(<GroupSettings input={{ ...input, separation: "Club" }} {...props} />);
  expect(select).toHaveValue("Club");
  fireEvent.change(select, { target: { value: "Hierarchy" } });
  expect(props.onChange).toHaveBeenCalledWith(expect.objectContaining({ separation: "Hierarchy" }));
});

test("changing draw policy preserves category assignments and codes", () => {
  const onChange = vi.fn();
  render(<GroupSettings input={{ name: "Cup", signups: "", matByDivision: { "1": 3 }, categoryCodes: { "1": "10301" } }} busy={false} onChange={onChange} />);
  fireEvent.change(screen.getByLabelText("Separate entrants by"), { target: { value: "Region" } });
  expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ separation: "Region", matByDivision: { "1": 3 }, categoryCodes: { "1": "10301" } }));
  fireEvent.change(screen.getByLabelText("Byes"), { target: { value: "Legacy" } });
  expect(onChange).toHaveBeenLastCalledWith(expect.objectContaining({ drawMode: "Legacy" }));
});
