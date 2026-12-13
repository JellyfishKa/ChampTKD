import { act, fireEvent, render, screen, within } from "@testing-library/react";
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
  vi.mocked(api.getSecretaryLiveMatContext).mockResolvedValue({ tournamentName: "Cup on mat", sameWorkspace: null });
  const view = running as OperatorView;
  vi.mocked(useOperatorView).mockReturnValue({ view, error: false });
  const onOpened = vi.fn();
  const component = render(<SecretaryScreen matOpen onOpened={onOpened} />);
  const live = await screen.findByRole("complementary", { name: "Live mat" });
  expect(await within(live).findByText("Mat tournament · Cup on mat")).toBeInTheDocument();
  const board = view.bout!.board;
  expect("time" in board).toBe(true);
  if (!("time" in board)) throw new Error("a timed sparring fixture");
  expect(within(live).getByText(board.time)).toBeInTheDocument();
  expect(within(live).getByText(`${board.red.name} · ${board.blue.name}`)).toBeInTheDocument();
  const changed = { ...view, bout: { ...view.bout!, board: { ...board, time: "0:17" } } } as OperatorView;
  vi.mocked(useOperatorView).mockReturnValue({ view: changed, error: false });
  await act(async () => { component.rerender(<SecretaryScreen matOpen onOpened={onOpened} />); });
  expect(within(live).getByText("0:17")).toBeInTheDocument();
  expect(api.getSecretaryLiveMatContext).toHaveBeenCalledOnce();
  expect(api.sendCommand).not.toHaveBeenCalled();
  expect(onOpened).not.toHaveBeenCalled();
});

test("a different file is identified even when the two tournament titles match", async () => {
  await initI18n("en");
  const initial: api.SecretaryWorkspace = {
    input: { name: "Same cup", signups: "" },
    preview: { athleteCount: 0, clubCount: 0, divisionCount: 0, boutCount: 0, divisions: [] },
  };
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(initial);
  vi.mocked(api.openSecretaryTournament).mockResolvedValue({ ...initial });
  vi.mocked(api.getSecretaryLiveMatContext)
    .mockResolvedValueOnce({ tournamentName: "Same cup", sameWorkspace: true })
    .mockResolvedValueOnce({ tournamentName: "Same cup", sameWorkspace: false });
  vi.mocked(useOperatorView).mockReturnValue({ view: running as OperatorView, error: false });

  render(<SecretaryScreen matOpen onOpened={vi.fn()} />);
  const live = await screen.findByRole("complementary", { name: "Live mat" });
  expect(await within(live).findByText("Mat tournament · Same cup")).toBeInTheDocument();
  expect(within(live).queryByText(/different tournament file/)).not.toBeInTheDocument();

  fireEvent.click(screen.getByText("Tournament, backups and export"));
  fireEvent.click(screen.getByRole("button", { name: "Open tournament" }));
  expect(await within(live).findByText(/different tournament file/)).toBeInTheDocument();
  expect(within(live).getByText("Mat tournament · Same cup")).toBeInTheDocument();
});
