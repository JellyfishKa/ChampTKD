import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { MatCommand, OperatorView } from "../../lib/view";
import scored from "../../fixtures/operator-scored.json";
import team from "../../fixtures/operator-team.json";
import tul from "../../fixtures/operator-tul.json";
import { OperatorPanels } from "../OperatorScreen";

beforeAll(async () => {
  await initI18n("en");
});

function panels(view: unknown) {
  const send = vi.fn<(command: MatCommand) => Promise<void>>().mockResolvedValue();
  render(<OperatorPanels view={view as OperatorView} send={send} />);
  return send;
}

test("an operator chooses the tul manually from the eligible list", async () => {
  const send = panels({
    ...tul,
    tulPicker: [{ passNo: 2, tieBreak: false, chosen: null, available: ["Chon-Ji", "Dan-Gun"] }],
  });
  fireEvent.click(screen.getByRole("button", { name: /Choose tul 2/ }));
  const dialog = screen.getByRole("dialog");
  fireEvent.change(within(dialog).getByLabelText("Manual choice"), { target: { value: "Dan-Gun" } });
  await act(async () => { fireEvent.click(within(dialog).getByRole("button", { name: "Use tul" })); });
  expect(send).toHaveBeenCalledWith({ ChooseTul: { pass_no: 2, tul: "Dan-Gun", selection: "Manual" } });
});

test("drawing and confirming a tul are separate operator actions", async () => {
  const send = vi.fn<(command: MatCommand) => Promise<void>>().mockResolvedValue();
  const pick = { passNo: 1, tieBreak: false, chosen: null, available: ["Chon-Ji", "Dan-Gun"] };
  const view = { ...tul, tulPicker: [pick] } as OperatorView;
  const { rerender } = render(<OperatorPanels view={view} send={send} />);
  fireEvent.click(screen.getByRole("button", { name: /Choose tul 1/ }));
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Draw at random" })); });
  expect(send).toHaveBeenCalledExactlyOnceWith({ PreviewTulDraw: { pass_no: 1, seed: expect.any(Number) } });
  rerender(<OperatorPanels view={{ ...view, tulPicker: [{ ...pick, preview: "Dan-Gun" }] }} send={send} />);
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Confirm Dan-Gun and show on the board" })); });
  expect(send).toHaveBeenLastCalledWith({ ConfirmTulDraw: { pass_no: 1 } });
});

test("the extra tul dialog explains when every eligible pattern has been used", () => {
  panels({
    ...tul,
    tulPicker: [{ passNo: 2, tieBreak: true, chosen: null, available: [] }],
  });
  fireEvent.click(screen.getByRole("button", { name: /tie-break tul/i }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText("No patterns available")).toBeInTheDocument();
  expect(dialog.getByRole("button", { name: "Draw at random" })).toBeDisabled();
  expect(dialog.getByRole("button", { name: "Use tul" })).toBeDisabled();
});

test("the operator can save the next hardware tul performance", async () => {
  const send = panels({ ...tul, tulCapture: { captured: 1, required: 2, canCapture: true } });
  expect(screen.getByText("Saved performances: 1. Required by the meeting format: 2.")).toBeInTheDocument();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save tul scores" })); });
  expect(send).toHaveBeenCalledWith("CaptureTul");
});

test("an operator names the extra-bout fighters from their respective teams", async () => {
  const send = panels({
    ...team,
    teamMatch: {
      started: true, redAbsent: 1, blueAbsent: 0, absentPenalty: 5, regularFights: 5,
      tally: { red: 5, blue: 5, draws: 0 }, fights: [], extraDue: true,
      redFighters: ["Red fighter"], blueFighters: ["Blue fighter"], extraFighters: null,
    },
  });
  fireEvent.click(screen.getByRole("button", { name: "Choose extra-bout fighters" }));
  const dialog = screen.getByRole("dialog");
  fireEvent.change(within(dialog).getByLabelText("Red fighter"), { target: { value: "Red fighter" } });
  fireEvent.change(within(dialog).getByLabelText("Blue fighter"), { target: { value: "Blue fighter" } });
  await act(async () => { fireEvent.click(within(dialog).getByRole("button", { name: "Save fighters" })); });
  expect(send).toHaveBeenCalledWith({ ExtraBoutFighters: { red: "Red fighter", blue: "Blue fighter" } });
});

test("a strike cell sends the entrant, round and strike number", async () => {
  const division = {
    ...scored.selectedDivision,
    scored: {
      ...scored.selectedDivision.scored,
      rounds: [{
        roundNo: 2, contestedPlace: 1, strikeLabels: [{ number: 3, name: null }],
        entries: [{ entrant: 801, name: "Competitor", withdrawn: false, strikes: [null] }],
      }],
    },
  };
  const send = panels({ ...scored, selectedDivision: division });
  fireEvent.click(screen.getByRole("button", { name: "Competitor, strike 3" }));
  const dialog = screen.getByRole("dialog");
  fireEvent.change(within(dialog).getByLabelText("Points"), { target: { value: "12" } });
  await act(async () => { fireEvent.click(within(dialog).getByRole("button", { name: "Save points" })); });
  expect(send).toHaveBeenCalledWith({
    SetStrike: { division: division.id, entrant: 801, round_no: 2, strike_no: 1, result: { Points: 12 } },
  });
});

test("a saved hand re-round identifies the chosen limb and target", () => {
  const division = {
    ...scored.selectedDivision,
    scored: {
      ...scored.selectedDivision.scored,
      rounds: [{
        roundNo: 2, contestedPlace: 1, basis: { ChairChoice: "Hand" }, targetBoards: 4,
        strikeLabels: [{ number: 1, name: null }], entries: [],
      }],
    },
  };
  panels({ ...scored, selectedDivision: division });
  expect(screen.getByRole("columnheader", { name: /choice: hand/ })).toBeInTheDocument();
  expect(screen.getByText("Target boards: 4")).toBeInTheDocument();
});
