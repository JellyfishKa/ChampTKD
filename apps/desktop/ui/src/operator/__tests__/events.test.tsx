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

test("scored athlete names open the coach and region details without changing scores", () => {
  const division = {
    ...scored.selectedDivision,
    scored: {
      ...scored.selectedDivision.scored,
      rounds: [{ roundNo: 1, contestedPlace: null, strikeLabels: [{ number: 1, name: null }], entries: [{
        entrant: 801, name: "Full Athlete Name", withdrawn: false, strikes: [null],
        details: { name: "Full Athlete Name", club: "North club", region: "North region", coach: "Full Coach Name", number: null, team: false },
      }] }],
    },
  };
  const send = panels({ ...scored, selectedDivision: division });
  fireEvent.click(screen.getByRole("button", { name: "Full Athlete Name" }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText("Coach · Full Coach Name")).toBeInTheDocument();
  expect(dialog.getByText("North club")).toBeInTheDocument();
  expect(dialog.getByText("North region")).toBeInTheDocument();
  expect(send).not.toHaveBeenCalled();
});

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
  fireEvent.click(screen.getByRole("button", { name: /Competitor, re-round for place 1, round 2.*Strike 3/i }));
  const dialog = screen.getByRole("dialog");
  fireEvent.change(within(dialog).getByLabelText("Points"), { target: { value: "12" } });
  await act(async () => { fireEvent.click(within(dialog).getByRole("button", { name: "Save points" })); });
  expect(send).toHaveBeenCalledWith({
    SetStrike: { division: division.id, entrant: 801, round_no: 2, strike_no: 1, result: { Points: 12 }, expected_revision: 0 },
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

test("power category shows the current leading places including shared bronze", () => {
  const ranked = [1, 2, 3, 3, 5].map((rank, index) => ({
    ...scored.selectedDivision.scored.rows[0], rank, name: "Competitor " + (index + 1), total: 10 - rank,
  }));
  panels({
    ...scored,
    selectedDivision: { ...scored.selectedDivision, scored: { ...scored.selectedDivision.scored, rows: ranked } },
  });

  expect(screen.getByText("Enter scores manually. No external scoring panel is required.")).toBeVisible();
  expect(screen.queryByTestId("device-line")).not.toBeInTheDocument();
  const leaders = within(screen.getByRole("region", { name: "Top three places" }));
  for (const name of ["Competitor 1", "Competitor 2", "Competitor 3", "Competitor 4"]) {
    expect(leaders.getByRole("rowheader", { name })).toBeVisible();
  }
  expect(leaders.queryByText("Competitor 5")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Finish category" })).not.toBeInTheDocument();
});

test("an operator finishes the category and can reopen the saved results", async () => {
  const send = vi.fn<(command: MatCommand) => Promise<void>>().mockResolvedValue();
  const view = (state: { canClose?: boolean; closed?: boolean }) => ({
    ...scored,
    selectedDivision: { ...scored.selectedDivision, scored: { ...scored.selectedDivision.scored, ...state } },
  } as OperatorView);
  const { rerender } = render(<OperatorPanels view={view({ canClose: true })} send={send} />);
  const division = scored.selectedDivision.id;
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Finish category" })); });
  expect(send).toHaveBeenLastCalledWith({ SetScoredClosed: { division, closed: true } });

  rerender(<OperatorPanels view={view({ closed: true })} send={send} />);
  expect(screen.getByText("Category finished")).toBeVisible();
  expect(screen.getAllByRole("button", { name: /strike 1/i })[0]).toBeDisabled();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Reopen for editing" })); });
  expect(send).toHaveBeenLastCalledWith({ SetScoredClosed: { division, closed: false } });
});

test("single-strike power opens a dedicated re-round straight away", async () => {
  const original = scored.selectedDivision;
  const send = panels({
    ...scored,
    selectedDivision: {
      ...original,
      scored: {
        ...original.scored,
        powerMeter: true, rerounds: [3],
        rounds: [{ ...original.scored.rounds[0], strikeLabels: [{ number: 1, name: null }], entries: [] }],
      },
    },
  });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: /re-round for place 3/i })); });
  expect(send).toHaveBeenLastCalledWith({
    OpenReround: { division: original.id, contested_place: 3, basis: { DrawnStrike: 1 }, target_boards: null },
  });
});
