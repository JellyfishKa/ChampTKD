import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { MatCommand, TeamMatchView } from "../../lib/view";
import { TeamMatchPanel } from "../TeamMatchPanel";

beforeAll(async () => { await initI18n("ru"); });

const match: TeamMatchView = {
  started: true, redAbsent: 0, blueAbsent: 0, absentPenalty: 5, regularFights: 5,
  tally: { red: 3, blue: 1, draws: 0 }, extraDue: false,
  fights: [{ fight: 1, votes: { red: 3, draw: 0, blue: 1 }, winner: "Red", differences: [2, 1, -1, 3] }],
  redRoster: [{ id: 11, name: "Иванов Илья" }, { id: 12, name: "Иванов Илья" }],
  blueRoster: [{ id: 22, name: "Петров Пётр" }],
  lineup: [{ fight: 1, red: 11, blue: 22 }],
  redFighters: [], blueFighters: [], extraFighters: null,
};

function panel(onBoard = true) {
  const run = vi.fn<(cmd: MatCommand) => Promise<boolean>>().mockResolvedValue(true);
  const commands = { run, busy: false, ready: () => true, dialogClosed: vi.fn() };
  const view = (data: TeamMatchView) => <TeamMatchPanel match={data} onBoard={onBoard} commands={commands} />;
  const { rerender } = render(view(match));
  return { run, refresh: (data: TeamMatchView) => rerender(view(data)) };
}

test("the selected fight and both roster IDs survive a scoreboard update", async () => {
  const { run, refresh } = panel();
  expect(screen.getAllByRole("button", { name: /Участники боя/ })).toHaveLength(5);
  fireEvent.click(screen.getByRole("button", { name: /Участники боя №5/ }));
  const form = within(screen.getByRole("dialog", { name: "Участники боя №5" }));
  expect(form.getByRole("option", { name: "Иванов Илья #11 · бои 1" })).toBeEnabled();
  fireEvent.change(form.getByLabelText("Красный участник"), { target: { value: "12" } });
  const save = form.getByRole("button", { name: "Сохранить участников" });
  expect(save).toBeDisabled();
  fireEvent.change(form.getByLabelText("Синий участник"), { target: { value: "22" } });
  refresh({ ...match, extraDue: true, fights: [...match.fights, { ...match.fights[0], fight: 2 }] });
  await act(async () => fireEvent.click(save));
  expect(run).toHaveBeenCalledExactlyOnceWith({ TeamBoutFighters: { fight: 5, red: 12, blue: 22 } });
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("a completed fight stays editable and a failed save keeps the correction", async () => {
  const { run } = panel();
  run.mockResolvedValueOnce(false);
  fireEvent.click(screen.getByRole("button", { name: /Участники боя №1/ }));
  const form = within(screen.getByRole("dialog"));
  const red = form.getByLabelText("Красный участник");
  expect(red).toHaveValue("11");
  expect(form.getByLabelText("Синий участник")).toHaveValue("22");
  fireEvent.change(red, { target: { value: "12" } });
  await act(async () => fireEvent.click(form.getByRole("button", { name: "Сохранить участников" })));
  expect(run).toHaveBeenCalledExactlyOnceWith({ TeamBoutFighters: { fight: 1, red: 12, blue: 22 } });
  expect(form.getByRole("alert")).toBeVisible();
  expect(red).toHaveValue("12");
  expect(screen.getByText("3 / 0 / 1")).toBeVisible();
});

test("the lineup is read only off the board and absent from legacy snapshots", () => {
  const { refresh } = panel(false);
  expect(screen.getByText("Иванов Илья #11 / Петров Пётр")).toBeVisible();
  expect(screen.queryByRole("button")).toBeNull();
  refresh({ ...match, lineup: undefined, redRoster: undefined, blueRoster: undefined });
  expect(screen.queryByText("Пара · К / С")).toBeNull();
  expect(screen.getByText("3 / 0 / 1")).toBeVisible();
});
