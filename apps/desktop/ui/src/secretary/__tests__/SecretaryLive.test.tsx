import { act, render, screen, within } from "@testing-library/react";
import * as api from "../../api";
import { initI18n } from "../../i18n";
import { useOperatorView } from "../../lib/useView";
import type { OperatorView } from "../../lib/view";
import running from "../../fixtures/operator-running.json";
import SecretaryScreen from "../SecretaryScreen";

vi.mock("../../api");
vi.mock("../../lib/useView");

test("the secretary keeps the current bout visible and follows its clock without issuing commands", async () => {
  await initI18n("en");
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(null);
  vi.mocked(api.registeredSecretaryWorkbooks).mockResolvedValue([]);
  const view = running as OperatorView;
  vi.mocked(useOperatorView).mockReturnValue({ view, error: false });
  const onOpened = vi.fn();
  const component = render(<SecretaryScreen matOpen onOpened={onOpened} />);
  const live = await screen.findByRole("complementary", { name: "Live mat" });
  const board = view.bout!.board;
  expect("time" in board).toBe(true);
  if (!("time" in board)) throw new Error("a timed sparring fixture");
  expect(within(live).getByText(board.time)).toBeInTheDocument();
  expect(within(live).getByText(`${board.red.name} · ${board.blue.name}`)).toBeInTheDocument();
  const changed = { ...view, bout: { ...view.bout!, board: { ...board, time: "0:17" } } } as OperatorView;
  vi.mocked(useOperatorView).mockReturnValue({ view: changed, error: false });
  await act(async () => { component.rerender(<SecretaryScreen matOpen onOpened={onOpened} />); });
  expect(within(live).getByText("0:17")).toBeInTheDocument();
  expect(api.sendCommand).not.toHaveBeenCalled();
  expect(onOpened).not.toHaveBeenCalled();
});
