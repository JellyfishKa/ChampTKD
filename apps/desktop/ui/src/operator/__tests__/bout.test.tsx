import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { editMatBracket, loadMatBracketEditor, type SecretaryDivision } from "../../api";
import { initI18n } from "../../i18n";
import type { MatCommand, OperatorView, Prompt } from "../../lib/view";
import { OperatorPanels } from "../OperatorScreen";
import { namesOf } from "../BoutPanel";
import selectedJson from "../../fixtures/operator-selected.json";
import confirmJson from "../../fixtures/operator-confirm.json";
import nextBoutJson from "../../fixtures/operator-next-bout.json";
import afterConfirmJson from "../../fixtures/operator-after-confirm.json";
import runningJson from "../../fixtures/operator-running.json";
import linkLostJson from "../../fixtures/operator-link-lost.json";
import restartedJson from "../../fixtures/operator-restarted.json";
import doctorJson from "../../fixtures/operator-doctor.json";
import setUpJson from "../../fixtures/operator-set-up-the-box.json";
import journalBehindJson from "../../fixtures/operator-journal-behind.json";
import journalFailedJson from "../../fixtures/operator-journal-failed.json";
import traditionalJson from "../../fixtures/operator-traditional-ended.json";
import tulJson from "../../fixtures/operator-tul.json";

const fixture = (json: unknown) => json as OperatorView;
const selected = fixture(selectedJson);
const confirm = fixture(confirmJson);
const nextBout = fixture(nextBoutJson);
const afterConfirm = fixture(afterConfirmJson);
const running = fixture(runningJson);
const linkLost = fixture(linkLostJson);
const restarted = fixture(restartedJson);
const doctor = fixture(doctorJson);
const setUp = fixture(setUpJson);
const journalBehind = fixture(journalBehindJson);
const journalFailed = fixture(journalFailedJson);
const traditional = fixture(traditionalJson);
const tul = fixture(tulJson);

function openBoutActions() {
  const summary = within(panel()).getByText("Действия с боем");
  expect(summary.closest("details")).not.toHaveAttribute("open");
  fireEvent.click(summary);
  expect(summary.closest("details")).toHaveAttribute("open");
}

test("an operator can award victory before putting the bout on the board", () => {
  const { send } = renderPanels(selected);
  openBoutActions();
  fireEvent.click(screen.getByRole("button", { name: "Присудить победу" }));
  const dialog = screen.getByRole("dialog");
  fireEvent.change(within(dialog).getByRole("combobox"), { target: { value: "NoShow" } });
  fireEvent.click(within(dialog).getAllByRole("button", { name: /^Победа:/ })[1]);
  expect(send).toHaveBeenCalledExactlyOnceWith({ AwardVictory: expect.objectContaining({ winner: "Blue", by: "NoShow", target: { revision: selected.resultRevision, division: selected.bout!.division, key: selected.bout!.key } }) });
});

vi.mock("../../api", async (importActual) => {
  const actual = await importActual<typeof import("../../api")>();
  return { ...actual, logUiError: vi.fn(), loadMatBracketEditor: vi.fn(), editMatBracket: vi.fn() };
});

beforeAll(async () => {
  await initI18n("ru");
});

afterEach(() => {
  vi.restoreAllMocks();
});

type SendMock = ReturnType<typeof vi.fn<(cmd: MatCommand) => Promise<void>>>;

function renderPanels(view: OperatorView, send: SendMock = vi.fn<(cmd: MatCommand) => Promise<void>>().mockResolvedValue()) {
  const utils = render(<OperatorPanels view={view} send={send} />);
  return { send, ...utils };
}

const panel = () => screen.getByTestId("bout-actions");
const primary = () => screen.getByTestId("primary-action");
const withPrompt = (view: OperatorView, prompt: Prompt, id = 7): OperatorView => ({
  ...view,
  prompts: [...view.prompts, { id, prompt }],
});
const before = (a: Node, b: Node) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
const enter = (init: KeyboardEventInit = {}) => fireEvent.keyDown(window, { key: "Enter", ...init });

test.each(["Manual", "Emulator", "Hardware"] as const)("ready bout directs the operator to the available clock: %s", kind => {
  const view: OperatorView = {
    ...running,
    primaryAction: { action: "none" },
    device: { ...running.device, kind },
    bout: { ...running.bout!, onBoard: true, phase: "ready" },
  };
  const { send } = renderPanels(view);
  expect(primary()).toHaveAttribute("role", "status");
  expect(primary()).not.toBeInstanceOf(HTMLButtonElement);
  if (kind === "Hardware") {
    expect(primary()).toHaveTextContent("Начните бой на внешней панели");
    expect(screen.queryByRole("button", { name: "Пуск" })).not.toBeInTheDocument();
  } else {
    expect(primary()).toHaveTextContent("Нажмите «Пуск» на экране");
    fireEvent.click(screen.getByRole("button", { name: "Пуск" }));
    expect(send).toHaveBeenCalledExactlyOnceWith({ Press: { Timekeeper: "Start" } });
  }
});

test("final recovery blocks both Enter and the primary button for exactly two minutes", () => {
  vi.useFakeTimers();
  try {
    const { send, unmount } = renderPanels({ ...selected, finalRecovery: {
      division: selected.bout!.division, interlude: null, untilMs: Date.now() + 120000,
    } });
    expect(primary()).toHaveTextContent("2:00");
    act(() => vi.advanceTimersByTime(119000));
    expect(primary()).toBeDisabled();
    expect(primary()).toHaveTextContent("0:01");
    enter();
    fireEvent.click(primary());
    expect(send).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(1000));
    expect(primary()).toBeEnabled();
    expect(send).not.toHaveBeenCalled();
    unmount();
  } finally { vi.useRealTimers(); }
});

test("a short interlude offers the next pair without postponing or starting the final", () => {
  vi.useFakeTimers();
  try {
    const key = { Main: { round: 2, pair: 1 } };
    const { send, unmount } = renderPanels({ ...selected, extraPair: {
      division: 2, key, untilMs: Date.now() + 85000,
    } });
    expect(primary()).toBeEnabled();
    expect(send).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /Вызвать ещё одну пару/ }));
    expect(send).toHaveBeenCalledWith({ SelectBout: { division: 2, key, confirmed: false } });
    act(() => vi.advanceTimersByTime(85000));
    expect(screen.queryByRole("button", { name: /Вызвать ещё одну пару/ })).toBeNull();
    expect(send).toHaveBeenCalledTimes(1);
    unmount();
  } finally { vi.useRealTimers(); }
});

test("the interlude hint expires without a refresh or an automatic start", () => {
  vi.useFakeTimers();
  try {
    const { send, unmount } = renderPanels({ ...selected, finalRecovery: {
      division: selected.divisions[0].id, interlude: selected.bout!.division, untilMs: Date.now() + 2000,
    } });
    expect(screen.getByText(/Пока финалисты отдыхают/)).toBeVisible();
    act(() => vi.advanceTimersByTime(2000));
    expect(screen.queryByText(/Пока финалисты отдыхают/)).toBeNull();
    expect(send).not.toHaveBeenCalled();
    unmount();
  } finally { vi.useRealTimers(); }
});

test("operator_red_is_left", () => {
  renderPanels(running);
  // The officials' timers: red's column first, as the operator sits.
  const sides = within(panel())
    .getAllByTestId("timer-side")
    .map((e) => e.getAttribute("data-side"));
  expect(sides).toEqual(["Red", "Blue"]);
  // The small board too: red's name before blue's.
  const board = screen.getByTestId("mini-board");
  const text = board.textContent ?? "";
  const red = running.bout!.board.screen === "sparring" ? running.bout!.board.red.name : "";
  const blue = running.bout!.board.screen === "sparring" ? running.bout!.board.blue.name : "";
  expect(text.indexOf(red)).toBeGreaterThanOrEqual(0);
  expect(text.indexOf(red)).toBeLessThan(text.indexOf(blue));
});

test("primary_button_matches_action", () => {
  const { send, unmount } = renderPanels(selected);
  expect(primary()).toHaveTextContent("Вывести на табло");
  expect(primary()).toHaveTextContent("Бой 1");
  fireEvent.click(primary());
  expect(send).toHaveBeenLastCalledWith("ShowOnBoard");
  unmount();

  const second = renderPanels(confirm);
  expect(primary()).toHaveTextContent("Подтвердить победителя");
  fireEvent.click(primary());
  expect(second.send).toHaveBeenLastCalledWith({ ConfirmResult: { winner: "Red", by: "Votes", target: { revision: confirm.resultRevision, division: confirm.bout!.division, key: confirm.bout!.key } } });
  second.unmount();

  const third = renderPanels(nextBout);
  expect(primary()).toHaveTextContent("Выбрать следующий бой");
  fireEvent.click(primary());
  expect(third.send).toHaveBeenLastCalledWith({
    SelectBout: { division: 2, key: { Main: { round: 2, pair: 0 } }, confirmed: false },
  });
  third.unmount();

  // A running bout is information, not an apparently disabled action.
  const fourth = renderPanels(running);
  const status = primary();
  expect(status).toHaveAttribute("role", "status");
  expect(status).not.toBeInstanceOf(HTMLButtonElement);
  expect(status).toHaveTextContent("Идёт бой");
  enter();
  fireEvent.click(status);
  expect(fourth.send).not.toHaveBeenCalled();
});

test("held_enter_sends_one_command", async () => {
  let resolve: () => void = () => {};
  const send = vi.fn<(cmd: MatCommand) => Promise<void>>().mockImplementation(
    () =>
      new Promise<void>((r) => {
        resolve = r;
      }),
  );
  renderPanels(confirm, send);
  enter();
  enter({ repeat: true });
  enter({ repeat: true });
  expect(send).toHaveBeenCalledTimes(1);
  await act(async () => resolve());
  // The key is still held: its repeats do nothing, even once the first command is done.
  enter({ repeat: true });
  expect(send).toHaveBeenCalledTimes(1);
  expect(screen.getByTestId("primary-action")).toHaveTextContent("Enter");
});

test("enter_in_a_field_does_nothing", () => {
  const { send } = renderPanels(afterConfirm);
  const field = document.createElement("input");
  document.body.appendChild(field);
  field.focus();
  fireEvent.keyDown(field, { key: "Enter" });
  expect(send).not.toHaveBeenCalled();
  field.remove();

  // With a dialog open, Enter is the dialog's, never the main button's.
  openBoutActions();
  fireEvent.click(within(panel()).getByRole("button", { name: /Отменить/ }));
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  enter();
  expect(send).not.toHaveBeenCalledWith("ShowOnBoard");
});

test("confirm_shows_name_and_method", () => {
  renderPanels(confirm);
  expect(primary()).toHaveTextContent("Подтвердить победителя");
  expect(primary()).toHaveTextContent("Небывалов Илья");
  expect(primary()).toHaveTextContent("по голосам судей");
  expect(screen.queryByTestId("stored-as")).toBeNull();
});

test("the_stored_ground_shows_beside_the_confirm_button", () => {
  const view: OperatorView = {
    ...confirm,
    primaryAction: { action: "confirmWinner", winner: "Red", by: "ExtraRound", name: "Небывалов Илья", storedAs: "Votes" },
  };
  const { send } = renderPanels(view);
  expect(primary()).toHaveTextContent("в дополнительном раунде");
  expect(screen.getByTestId("stored-as")).toHaveTextContent("В сетку запишется: по голосам судей");
  fireEvent.click(primary());
  expect(send).toHaveBeenCalledWith({ ConfirmResult: { winner: "Red", by: "ExtraRound", target: { revision: confirm.resultRevision, division: confirm.bout!.division, key: confirm.bout!.key } } });
});

test("differs_prompt_shows_both_votes_and_leaves_the_choice", async () => {
  const view = withPrompt(confirm, {
    ResultDiffersFromDevice: { device: { red: 3, draw: 0, blue: 1 }, computed: { red: 4, draw: 0, blue: 0 } },
  });
  const { send } = renderPanels(view);
  const prompt = screen.getByTestId("prompt");
  expect(prompt).toHaveTextContent("Число голосов на внешней панели не совпадает с журналом");
  expect(prompt).toHaveTextContent("3 : 1");
  expect(prompt).toHaveTextContent("4 : 0");
  expect(prompt).toHaveTextContent("Победитель тот же");
  // The prompt sits above the button and decides nothing: the operator confirms.
  expect(before(prompt, primary())).toBe(true);
  expect(primary()).toBeEnabled();
  await act(async () => { fireEvent.click(primary()); });
  expect(send).toHaveBeenCalledWith({ ConfirmResult: { winner: "Red", by: "Votes", target: { revision: confirm.resultRevision, division: confirm.bout!.division, key: confirm.bout!.key } } });
  await act(async () => { fireEvent.click(within(prompt).getByRole("button", { name: "Понятно" })); });
  expect(send).toHaveBeenLastCalledWith({ DismissPrompt: 7 });
});

test("three_warnings_prompt_shows", () => {
  const view = withPrompt(running, { DisqualifyNow: { side: "Blue", remarks: 0, warnings: 3 } });
  const { send } = renderPanels(view);
  const prompt = screen.getByTestId("prompt");
  const board = running.bout!.board;
  if (board.screen !== "sparring") throw new Error("a sparring fixture");
  expect(prompt).toHaveTextContent("Решает председатель");
  expect(prompt).toHaveTextContent("три предупреждения");
  expect(prompt).toHaveTextContent(board.blue.name);
  // The chair's word is entered by the operator: red's name first.
  const choices = within(prompt).getAllByRole("button");
  expect(choices.map((c) => c.textContent)).toEqual([board.red.name, board.blue.name]);
  expect(primary()).toBeDisabled();
  expect(primary()).toHaveTextContent("решение председателя");
  fireEvent.click(choices[0]);
  expect(choices[0]).toHaveAttribute("aria-pressed", "true");
  expect(primary()).toBeEnabled();
  expect(primary()).toHaveTextContent(board.red.name);
  fireEvent.click(primary());
  expect(send).toHaveBeenCalledWith({ ConfirmResult: { winner: "Red", by: "Warnings", target: { revision: view.resultRevision, division: view.bout!.division, key: view.bout!.key } } });
});

test("a_traditional_winner_held_is_chosen_by_hand", async () => {
  const view: OperatorView = {
    ...withPrompt(traditional, { TraditionalWinnerHeld: { winner: "Red" } }),
    primaryAction: { action: "none" },
  };
  const { send } = renderPanels(view);
  const prompt = screen.getByTestId("prompt");
  expect(prompt).toHaveTextContent("Отметьте победителя вручную");
  expect(prompt).toHaveTextContent("Примеров Глеб");
  expect(primary()).toBeDisabled();
  const [red, blue] = within(prompt).getAllByRole("button");
  fireEvent.click(blue);
  await act(async () => { fireEvent.click(primary()); });
  expect(send).toHaveBeenLastCalledWith({ ConfirmResult: { winner: "Blue", by: "Operator", target: expect.anything() } });
  fireEvent.click(red);
  await act(async () => { fireEvent.click(primary()); });
  expect(send).toHaveBeenLastCalledWith({ ConfirmResult: { winner: "Red", by: "Votes", target: expect.anything() } });
});

test("a_tul_total_prompt_names_the_judge_and_the_side", () => {
  const names = namesOf(tul.bout!.board)!;
  const sideName = (side: "Red" | "Blue") => names[side];
  for (const side of ["Red", "Blue"] as const) {
    const { unmount } = render(
      <OperatorPanels
        view={withPrompt(tul, { TulTotalDiffersFromDevice: { side, judge: 2, device: 64, computed: 63 } })}
        send={vi.fn()}
      />,
    );
    const prompt = screen.getByTestId("prompt");
    expect(prompt).toHaveTextContent("Судья II");
    expect(prompt).toHaveTextContent(sideName(side));
    expect(prompt).not.toHaveTextContent(sideName(side === "Red" ? "Blue" : "Red"));
    expect(prompt).toHaveTextContent("6.4");
    expect(prompt).toHaveTextContent("6.3");
    unmount();
  }
});

test("a_missing_journal_on_resume_is_told_as_not_found", () => {
  const resumed = (damaged: { kept: string; lost_from: number | null } | null): OperatorView => ({
    ...restarted,
    banner: { Resumed: { damaged } },
  });
  const { unmount } = render(<OperatorPanels view={resumed({ kept: "C:/j/1.journal", lost_from: 0 })} send={vi.fn()} />);
  const banner = screen.getByTestId("banner");
  expect(banner).toHaveTextContent("Журнал боя не найден");
  expect(banner).toHaveTextContent("сверьте его с записями судей");
  expect(banner).not.toHaveTextContent("сохранена отдельно");
  unmount();
  // A journal whose end did not read is kept apart, as before.
  render(<OperatorPanels view={resumed({ kept: "C:/j/1.damaged", lost_from: 12 })} send={vi.fn()} />);
  expect(screen.getByTestId("banner")).toHaveTextContent("сохранена отдельно (C:/j/1.damaged)");
});

test("link_lost_banner_keeps_the_bout_visible", () => {
  renderPanels(linkLost);
  const banner = screen.getByTestId("banner");
  expect(banner).toHaveTextContent("Потеряна связь с внешней панелью");
  expect(banner).toHaveTextContent("Бой продолжается");
  // The bout stays on the small board and in the bracket.
  expect(screen.getByTestId("mini-board")).not.toHaveTextContent("Бой не выбран");
  expect(screen.getByTestId("bracket")).toBeInTheDocument();
  expect(primary()).toHaveTextContent("Ожидание внешней панели");
  expect(screen.getByTestId("device-line")).toHaveTextContent("Внешняя панель не подключена");
});

test("restart_banner_offers_takeover", () => {
  const { send } = renderPanels(restarted);
  const banner = screen.getByTestId("banner");
  expect(banner).toHaveTextContent("После перезапуска внешней панели данные боя на ней сброшены");
  expect(banner).toHaveTextContent("1:12");
  fireEvent.click(within(banner).getByRole("button", { name: "Продолжить бой вручную" }));
  expect(send).toHaveBeenCalledWith("TakeOverManually");
});

test("the referee confirms a stopped panel for this attempt only", () => {
  const { send, unmount } = renderPanels({ ...restarted,
    panelResume: { attempt: 44, timer: { minutes: 1, seconds: 8 }, round: 1 },
  });
  const banner = screen.getByTestId("banner");
  expect(banner).toHaveTextContent("1:12");
  expect(banner).toHaveTextContent("1:08");
  expect(send).not.toHaveBeenCalled();
  fireEvent.click(within(banner).getByRole("button", { name: "Продолжить с пультами" }));
  expect(send).toHaveBeenCalledWith({ ResumePanel: { attempt: 44 } });
  unmount();
  const pending = { ...restarted };
  delete pending.panelResume;
  renderPanels(pending);
  expect(screen.queryByRole("button", { name: "Продолжить с пультами" })).toBeNull();
});

test("time_dialog_starts_from_last_time", async () => {
  const view: OperatorView = { ...running, hints: [{ SetTheTime: { from: { minutes: 1, seconds: 12 } } }] };
  const { send } = renderPanels(view);
  const dialog = screen.getByRole("dialog");
  const field = within(dialog).getByLabelText("Время на часах");
  expect(field).toHaveValue("1:12");
  expect(field).toHaveFocus();
  fireEvent.change(field, { target: { value: "1:7" } });
  fireEvent.click(within(dialog).getByRole("button", { name: /Продолжить бой/ }));
  expect(within(dialog).getByRole("alert")).toHaveTextContent("Проверьте время");
  expect(send).not.toHaveBeenCalled();
  fireEvent.change(field, { target: { value: "1:05" } });
  await act(async () => {
    fireEvent.submit(field.closest("form")!);
  });
  expect(send).toHaveBeenCalledWith({ SetTime: { minutes: 1, seconds: 5 } });
});

test("the_time_hint_reopens_its_dialog", () => {
  const view: OperatorView = { ...running, hints: [{ SetTheTime: { from: { minutes: 0, seconds: 40 } } }] };
  renderPanels(view);
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  const opener = within(panel()).getByRole("button", { name: "Выставить время" });
  opener.focus();
  fireEvent.click(opener);
  const field = within(screen.getByRole("dialog")).getByLabelText("Время на часах");
  expect(field).toHaveValue("0:40");
  expect(field).toHaveFocus();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(opener).toHaveFocus();
});

test("a_new_time_hint_reopens_at_the_same_clock_value", () => {
  const view: OperatorView = { ...running, hints: [{ SetTheTime: { from: { minutes: 0, seconds: 40 } } }] };
  const { rerender, send } = renderPanels(view);
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();

  rerender(<OperatorPanels view={{ ...running, hints: [] }} send={send} />);
  rerender(<OperatorPanels view={view} send={send} />);

  expect(within(screen.getByRole("dialog")).getByLabelText("Время на часах")).toHaveValue("0:40");
});

test("doctor_timer_is_visible_here", () => {
  const { send } = renderPanels(doctor);
  const red = within(panel()).getAllByTestId("timer-side")[0];
  expect(red).toHaveTextContent("Врач идёт");
  expect(red).toHaveTextContent("3:00");
  // The hall's board never says why it paused.
  expect(screen.getByTestId("mini-board")).not.toHaveTextContent("Врач");
  // One timer at a time.
  const blueDoctor = within(within(panel()).getAllByTestId("timer-side")[1]).getByRole("button", { name: /Врач/ });
  expect(blueDoctor).toBeDisabled();
  fireEvent.click(blueDoctor);
  expect(send).not.toHaveBeenCalled();
});

test("the_active_rule_timer_can_pause_resume_and_end", async () => {
  const runningTimer = renderPanels(doctor);
  await act(async () => { fireEvent.click(within(panel()).getByRole("button", { name: /Врач идёт.*Приостановить/ })); });
  expect(runningTimer.send).toHaveBeenLastCalledWith({ SetRuleTimerPaused: { paused: true } });
  await act(async () => { fireEvent.click(within(panel()).getByRole("button", { name: "Завершить таймер" })); });
  expect(runningTimer.send).toHaveBeenLastCalledWith("StopRuleTimer");
  runningTimer.unmount();
  const paused: OperatorView = { ...doctor, ruleTimers: {
    ...doctor.ruleTimers, active: { ...doctor.ruleTimers.active!, paused: true },
  } };
  const pausedTimer = renderPanels(paused);
  await act(async () => { fireEvent.click(within(panel()).getByRole("button", { name: /Врач — пауза.*Продолжить/ })); });
  expect(pausedTimer.send).toHaveBeenLastCalledWith({ SetRuleTimerPaused: { paused: false } });
});

test("a_rule_timer_starts_for_its_side", () => {
  const view: OperatorView = { ...running, ruleTimers: { active: null, medicalLeft: { red: 133, blue: 0 } } };
  const { send } = renderPanels(view);
  const [red, blue] = within(panel()).getAllByTestId("timer-side");
  expect(red).toHaveTextContent("осталось 2:13");
  expect(within(blue).getByRole("button", { name: /Врач/ })).toBeDisabled();
  expect(blue).toHaveTextContent("время вышло");
  fireEvent.click(within(red).getByRole("button", { name: /Врач/ }));
  expect(send).toHaveBeenLastCalledWith({ RuleTimer: { kind: "Medical", side: "Red" } });
});

test("the_equipment_timer_counts_up", () => {
  const view: OperatorView = {
    ...running,
    ruleTimers: { active: { kind: "Equipment", side: "Blue", seconds: 155 }, medicalLeft: { red: 180, blue: 180 } },
  };
  renderPanels(view);
  const blue = within(panel()).getAllByTestId("timer-side")[1];
  expect(blue).toHaveTextContent("Экипировка идёт");
  expect(blue).toHaveTextContent("0:25");
});

test("undo_asks_first", () => {
  const { send } = renderPanels(afterConfirm);
  openBoutActions();
  const undo = within(panel()).getByRole("button", { name: /Отменить/ });
  expect(undo).toHaveTextContent("Ctrl+Z");
  fireEvent.click(undo);
  const dialog = screen.getByRole("dialog");
  expect(dialog).toHaveTextContent("Отменить последнее подтверждение?");
  expect(send).not.toHaveBeenCalled();
  fireEvent.click(within(dialog).getByRole("button", { name: "Отменить подтверждение" }));
  expect(send).toHaveBeenCalledWith({ UndoResult: { confirmed: true, scope: "LastConfirmed", target: afterConfirm.lastResultTarget } });
});

test("ctrl_z_asks_too_and_only_when_there_is_something_to_undo", () => {
  const { send, unmount } = renderPanels(afterConfirm);
  fireEvent.keyDown(window, { key: "z", ctrlKey: true });
  expect(screen.getByRole("dialog")).toHaveTextContent("Отменить последнее подтверждение?");
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(send).not.toHaveBeenCalled();
  unmount();

  renderPanels(selected);
  openBoutActions();
  expect(within(panel()).getByRole("button", { name: /Отменить/ })).toBeDisabled();
  fireEvent.keyDown(window, { key: "z", ctrlKey: true });
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("undo_of_a_running_bout_says_it_leaves_the_board", () => {
  renderPanels(running);
  openBoutActions();
  fireEvent.click(within(panel()).getByRole("button", { name: /Отменить/ }));
  expect(screen.getByRole("dialog")).toHaveTextContent("Снять бой 1 с табло?");
});

test("undo_of_an_unplayed_bout_preserves_previous_result", () => {
  renderPanels({ ...running, bout: { ...running.bout!, phase: "ready" } });
  openBoutActions();
  fireEvent.click(within(panel()).getByRole("button", { name: /Отменить/ }));
  const dialog = screen.getByRole("dialog");
  expect(dialog).toHaveTextContent("Предыдущий результат сохранится");
  expect(dialog).toHaveTextContent("Этот бой можно будет вывести на табло снова");
});

test("a failed panel write offers an explicit retry scoped to this attempt", () => {
  const { send, unmount } = renderPanels({
    ...setUp,
    hints: [{ PanelSetup: { status: "WriteFailed", retry: 47, category: { full: 10102, local: 2 } } }],
  });
  expect(screen.getByRole("status")).toHaveTextContent("Ошибка записи в порт");
  expect(screen.getByRole("status")).toHaveTextContent("Категория 10102 · Для панели 02");
  expect(send).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Отправить настройки текущего боя" }));
  expect(send).toHaveBeenCalledExactlyOnceWith({ RetryPanelSetup: { attempt: 47 } });
  unmount();
  renderPanels({ ...setUp, hints: [{ PanelSetup: { status: "Written", retry: null } }] });
  expect(screen.getByRole("status")).toHaveTextContent("Настройки отправлены в порт");
  expect(screen.getByRole("status")).not.toHaveTextContent("Для панели");
  expect(screen.queryByText("Отправить настройки текущего боя")).toBeNull();
});

test("setup_hint_names_the_mode", () => {
  const view: OperatorView = {
    ...setUp,
    hints: [{ SetupNotSent: "NotConnected" }],
    primaryAction: { action: "setUpBox", mode: "Tul", time: null },
  };
  const { send, unmount } = renderPanels(view);
  expect(primary()).toHaveTextContent("Установите на внешней панели туль, 717");
  expect(primary()).toHaveTextContent("Программа проверит настройки");
  expect(primary()).toBeDisabled();
  expect(panel()).toHaveTextContent("Внешняя панель не приняла настройки боя");
  fireEvent.click(primary());
  expect(send).not.toHaveBeenCalled();
  unmount();

  renderPanels(setUp);
  expect(primary()).toHaveTextContent("Установите на внешней панели спарринг, 000, раунд 2:00");
  expect(panel()).toHaveTextContent("Длительность раунда на внешней панели — 1:30, требуется 2:00");
});

test("journal_behind_is_a_warning_not_a_refusal", async () => {
  const send = vi.fn<(cmd: MatCommand) => Promise<void>>().mockRejectedValue({ kind: "JournalBehind", message: "behind" });
  renderPanels(confirm, send);
  await act(async () => {
    fireEvent.click(primary());
  });
  const notice = screen.getByTestId("bout-notice");
  expect(notice).toHaveTextContent("Результат сохранён, следующий бой выбран");
  expect(notice).toHaveAttribute("data-tone", "warning");
  expect(screen.queryByText(/Не получилось/)).toBeNull();
});

test("a_refused_confirmation_says_why", async () => {
  const send = vi.fn<(cmd: MatCommand) => Promise<void>>().mockRejectedValue({ kind: "JournalNotWriting", message: "no" });
  renderPanels(confirm, send);
  await act(async () => {
    fireEvent.click(primary());
  });
  const notice = screen.getByTestId("bout-notice");
  expect(notice).toHaveTextContent("Результат не сохранён");
  expect(notice).toHaveAttribute("data-tone", "error");
});

test("the_journal_banner_says_whether_the_next_bout_can_be_confirmed", () => {
  const { unmount } = renderPanels(journalBehind);
  expect(screen.getByTestId("banner")).toHaveTextContent("Результат следующего боя можно подтвердить");
  unmount();
  renderPanels(journalFailed);
  expect(screen.getByTestId("banner")).toHaveTextContent("Не удаётся записать журнал боя на диск");
  expect(screen.getByTestId("banner")).not.toHaveTextContent("Результат следующего боя можно подтвердить");
});


test("the bracket uses different right-click actions for an athlete and a played bout", async () => {
  const category: SecretaryDivision = {
    id: "spar", name: "Спарринг", mat: 1, athleteCount: 2, boutCount: 1,
    matches: [{ number: selected.bout!.number!, round: 1, red: "Иванов", blue: "Петров", redId: 4, blueId: 7, canSwap: true }],
  };
  vi.mocked(loadMatBracketEditor).mockResolvedValueOnce(category);
  const { send, unmount } = renderPanels(selected);
  const pair = screen.getByTestId("bracket").querySelector<HTMLElement>('[data-state="selected"]')!;
  const athlete = pair.querySelector<HTMLElement>('[data-side="Red"] .op-entrant-name')!;
  expect(fireEvent.contextMenu(athlete)).toBe(false);
  const athleteMenu = within(screen.getByRole("menu"));
  expect(athleteMenu.queryByRole("menuitem", { name: "Посмотреть результат" })).not.toBeInTheDocument();
  fireEvent.click(athleteMenu.getByRole("menuitem", { name: "Переставить спортсмена…" }));
  const editor = within(await screen.findByRole("dialog"));
  expect(await editor.findByRole("button", { name: /Иванов.*Красн/ })).toHaveAttribute("aria-pressed", "true");
  expect(send).not.toHaveBeenCalled();
  unmount();

  const finished = renderPanels(afterConfirm);
  const played = screen.getByTestId("bracket").querySelector<HTMLElement>('[data-state="played"]')!;
  played.focus();
  fireEvent.keyDown(played, { key: "F10", shiftKey: true });
  const resultMenu = within(screen.getByRole("menu"));
  expect(resultMenu.queryByRole("menuitem", { name: /правку пары/ })).not.toBeInTheDocument();
  expect(resultMenu.getByRole("menuitem", { name: "Открыть протокол боя" })).toBeVisible();
  fireEvent.click(resultMenu.getByRole("menuitem", { name: "Посмотреть результат" }));
  expect(screen.getByRole("dialog")).toBeVisible();
  expect(finished.send).not.toHaveBeenCalled();
});

test("replaying a finished bout from the bracket asks before removing its result", async () => {
  const { send } = renderPanels(afterConfirm);
  const played = screen.getByTestId("bracket").querySelector<HTMLElement>('[data-state="played"]')!;
  fireEvent.contextMenu(played);
  fireEvent.click(screen.getByRole("menuitem", { name: "Переиграть бой…" }));
  const confirmation = within(screen.getByRole("dialog"));
  expect(confirmation.getByRole("button", { name: /Оставить прежний результат/ })).toBeVisible();
  expect(send).not.toHaveBeenCalled();
  await act(async () => { fireEvent.click(confirmation.getByRole("button", { name: /Отменить результат/ })); });
  const cell = afterConfirm.selectedDivision!.bracket!.rounds.flat().find((bout) => bout.state === "played")!;
  expect(send).toHaveBeenCalledExactlyOnceWith({ ReopenBout: { key: cell.key, confirmed: true } });
});

test("F4 opens the selected category's bracket and saves a color swap in the window", async () => {
  const category: SecretaryDivision = {
    id: "tul", name: "Туль", mat: 1, athleteCount: 2, boutCount: 1,
    matches: [{ number: 2, round: 1, red: "Иванов", blue: "Петров", redId: 4, blueId: 7, canSwap: true }],
  };
  vi.mocked(loadMatBracketEditor).mockResolvedValueOnce(category);
  vi.mocked(editMatBracket).mockResolvedValueOnce({
    ...category,
    matches: [{ number: 2, round: 1, red: "Петров", blue: "Иванов", redId: 7, blueId: 4, canSwap: true }],
  });
  const { send } = renderPanels(selected);
  expect(screen.getByRole("button", { name: /Правка сетки/ })).toHaveTextContent("F4");
  fireEvent.keyDown(window, { key: "F4" });
  const dialog = within(screen.getByRole("dialog"));
  const colors = await dialog.findByRole("button", { name: /Сменить цвета/ });
  expect(loadMatBracketEditor).toHaveBeenLastCalledWith(selected.selectedDivision?.id);
  fireEvent.click(colors);
  expect(editMatBracket).toHaveBeenCalledExactlyOnceWith(selected.selectedDivision?.id, {
    kind: "swapColors", group: category.id, number: 2,
  });
  expect(await dialog.findByRole("button", { name: /Петров.*Красн/i })).toBeVisible();
  expect(send).not.toHaveBeenCalled();
  fireEvent.click(dialog.getByRole("button", { name: "Закрыть" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

test("undo button is directly visible when canUndo is true and F4 is locked while a bout runs", () => {
  const { rerender, send } = renderPanels(afterConfirm);
  const undo = within(panel()).getByRole("button", { name: /Отменить/ });
  expect(undo).toBeVisible();
  expect(undo.closest("details")).toBeNull();
  fireEvent.click(undo);
  expect(screen.getByRole("dialog")).toHaveTextContent("Отменить последнее подтверждение?");
  fireEvent.keyDown(window, { key: "Escape" });

  rerender(<OperatorPanels view={running} send={send} />);
  expect(screen.getByRole("button", { name: /Правка сетки/ })).toBeDisabled();
  fireEvent.keyDown(window, { key: "F4" });
  expect(loadMatBracketEditor).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).toBeNull();
});

function oneTulLead(red = 3, attempt = 1): OperatorView {
  const board = tul.bout!.board;
  if (board.screen !== "tul") throw new Error("Expected a tul fixture");
  return {
    ...tul,
    primaryAction: { action: "none" },
    bout: {
      ...tul.bout!,
      onBoard: true,
      board: {
        ...board,
        stage: { stage: "firstTul", attempt, tieBreak: attempt > 1, tuls: 1 },
        votes: { red, draw: 4 - red, blue: 1 },
      },
    },
  };
}

test("award-by-score in 1-tul asks for confirmation before ending the bout", async () => {
  const { send } = renderPanels(oneTulLead());
  fireEvent.click(screen.getByTestId("award-by-score"));
  expect(send).not.toHaveBeenCalled();
  const dialog = screen.getByRole("dialog");
  expect(dialog).toHaveTextContent("Присудить победу по баллам?");
  expect(within(dialog).getByRole("button", { name: /^Закрыть/ })).toHaveFocus();
  await act(async () => {
    fireEvent.click(within(dialog).getByRole("button", { name: /^Победа:/ }));
  });
  expect(send).toHaveBeenCalledWith({ ConfirmResult: expect.objectContaining({ winner: "Red", by: "Operator" }) });
});

test.each([oneTulLead(4), oneTulLead(3, 2), oneTulLead(1)])(
  "a different score or attempt dismisses the confirmation permanently %#", (next) => {
    const { send, rerender } = renderPanels(oneTulLead());
    fireEvent.click(screen.getByTestId("award-by-score"));
    expect(screen.getByRole("dialog")).toHaveTextContent("3–1");
    rerender(<OperatorPanels view={next} send={send} />);
    expect(screen.queryByRole("dialog")).toBeNull();
    rerender(<OperatorPanels view={oneTulLead()} send={send} />);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(send).not.toHaveBeenCalled();
  },
);

test("pane resizer separators support keyboard navigation", () => {
  window.localStorage.clear();
  renderPanels(selected);
  const left = screen.getByTestId("resizer-left");
  fireEvent.keyDown(left, { key: "ArrowRight" });
  expect(JSON.parse(window.localStorage.getItem("champtkd.opPaneSizes")!).left).toBeGreaterThanOrEqual(170);
  fireEvent.keyDown(left, { key: "Home" });
  expect(JSON.parse(window.localStorage.getItem("champtkd.opPaneSizes")!)).toMatchObject({ left: 170 });
  const board = screen.getByTestId("resizer-board");
  fireEvent.keyDown(board, { key: "End" });
  expect(JSON.parse(window.localStorage.getItem("champtkd.opPaneSizes")!)).toMatchObject({ board: 460 });
  window.localStorage.clear();
});

test("resizing on a small screen starts from the visible board, not the saved desktop height", () => {
  const storage = "champtkd.opPaneSizes";
  window.localStorage.setItem(storage, JSON.stringify({ left: 460, right: 620, board: 460 }));
  try {
    const { container } = renderPanels(selected);
    const board = container.querySelector<HTMLElement>(".op-mini-board")!;
    vi.spyOn(board, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 313, 233));
    fireEvent.keyDown(screen.getByTestId("resizer-board"), { key: "ArrowUp" });
    expect(JSON.parse(window.localStorage.getItem(storage)!)).toMatchObject({ board: 217 });
  } finally { window.localStorage.removeItem(storage); }
});

test("MAT-01 & MAT-05: switching bouts clears undo and award dialogs permanently across A -> B -> A", () => {
  const boutA = selected;
  const boutB: OperatorView = {
    ...selected,
    bout: selected.bout ? { ...selected.bout, key: { Main: { round: 1, pair: 1 } }, number: 2 } : null,
  };
  const { send, rerender } = renderPanels(boutA);
  openBoutActions();
  fireEvent.click(screen.getByRole("button", { name: "Присудить победу" }));
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  rerender(<OperatorPanels view={boutB} send={send} />);
  expect(screen.queryByRole("dialog")).toBeNull();
  rerender(<OperatorPanels view={boutA} send={send} />);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(send).not.toHaveBeenCalled();

  const onBoardA: OperatorView = {
    ...running,
    canUndo: true,
    bout: running.bout ? { ...running.bout, onBoard: true, number: 1 } : null,
  };
  const onBoardB: OperatorView = {
    ...onBoardA,
    bout: onBoardA.bout ? { ...onBoardA.bout, key: { Main: { round: 1, pair: 1 } }, number: 2 } : null,
  };
  rerender(<OperatorPanels view={onBoardA} send={send} />);
  fireEvent.keyDown(window, { key: "z", ctrlKey: true });
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  rerender(<OperatorPanels view={onBoardB} send={send} />);
  expect(screen.queryByRole("dialog")).toBeNull();
  rerender(<OperatorPanels view={onBoardA} send={send} />);
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.keyDown(window, { key: "z", ctrlKey: true });
  const undoDialog = screen.getByRole("dialog");
  fireEvent.click(within(undoDialog).getByRole("button", { name: /Снять|Отменить/ }));
  expect(send).toHaveBeenCalledWith({
    UndoResult: {
      confirmed: true,
      scope: "Board",
      target: { revision: onBoardA.resultRevision, division: onBoardA.bout!.division, key: onBoardA.bout!.key },
    },
  });
});

test("INPUT-02: repeated Enter keydown on a focused button is prevented on operator screen", () => {
  renderPanels(running);
  const btn = document.createElement("button");
  btn.textContent = "+1";
  document.querySelector(".op-screen")?.appendChild(btn);
  btn.focus();
  const repeatEvent = new KeyboardEvent("keydown", { key: "Enter", repeat: true, bubbles: true, cancelable: true });
  btn.dispatchEvent(repeatEvent);
  expect(repeatEvent.defaultPrevented).toBe(true);
  const freshEvent = new KeyboardEvent("keydown", { key: "Enter", repeat: false, bubbles: true, cancelable: true });
  btn.dispatchEvent(freshEvent);
  expect(freshEvent.defaultPrevented).toBe(false);
  btn.remove();
});
