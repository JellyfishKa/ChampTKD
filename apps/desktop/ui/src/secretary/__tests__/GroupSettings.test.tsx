import { fireEvent, render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { GroupSettings } from "../GroupSettings";

beforeEach(async () => { await initI18n("en"); });

test("changing draw policy preserves category assignments and codes", () => {
  const onChange = vi.fn();
  render(<GroupSettings input={{ name: "Cup", signups: "", matByDivision: { "1": 3 }, categoryCodes: { "1": "10301" } }} busy={false} onChange={onChange} />);
  fireEvent.change(screen.getByLabelText("Separate entrants by"), { target: { value: "Region" } });
  expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ separation: "Region", matByDivision: { "1": 3 }, categoryCodes: { "1": "10301" } }));
  fireEvent.change(screen.getByLabelText("Byes"), { target: { value: "Legacy" } });
  expect(onChange).toHaveBeenLastCalledWith(expect.objectContaining({ drawMode: "Legacy" }));
});
