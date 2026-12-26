import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { DeviceKind, MatCommand, OperatorView } from "../../lib/view";
import runningJson from "../../fixtures/operator-running.json";
import tulJson from "../../fixtures/operator-tul.json";
import { OperatorPanels } from "../OperatorScreen";

vi.mock("../../api", async (importActual) => {
  const actual = await importActual<typeof import("../../api")>();
  return { ...actual, logUiError: vi.fn() };
});

beforeAll(async () => {
  await initI18n("ru");
});

function viewOf(kind: DeviceKind, json: unknown = runningJson): OperatorView {
  return { ...(json as OperatorView), device: { kind, link: null } };
}

function sendCommand() {
  return vi.fn<(command: MatCommand) => Promise<void>>().mockResolvedValue();
}

test("panel_hidden_on_real_tournament", () => {
  render(<OperatorPanels view={viewOf("Hardware")} send={sendCommand()} />);
  expect(screen.queryByRole("group", { name: "Пульт арбитра" })).not.toBeInTheDocument();
  expect(screen.queryByText("Учебный режим")).not.toBeInTheDocument();
  expect(screen.queryByText("Ручной режим")).not.toBeInTheDocument();
});

test("panel_on_in_training", () => {
  render(<OperatorPanels view={viewOf("Emulator")} send={sendCommand()} />);
  expect(screen.getByRole("group", { name: "Пульт арбитра" })).toBeInTheDocument();
  fireEvent.click(screen.getByText("Пульты судей и нарушения"));
  expect(screen.getAllByRole("group", { name: /^Пульт судьи/ })).toHaveLength(4);
});

test("press_sends_input", async () => {
  const send = sendCommand();
  render(<OperatorPanels view={viewOf("Emulator")} send={send} />);
  const timekeeper = screen.getByRole("group", { name: "Пульт арбитра" });
  await act(async () => { fireEvent.click(within(timekeeper).getByRole("button", { name: "Пуск" })); });
  expect(send).toHaveBeenCalledExactlyOnceWith({ Press: { Timekeeper: "Start" } });
});

test("strip_names_the_mode", () => {
  const send = sendCommand();
  const { rerender } = render(<OperatorPanels view={viewOf("Emulator")} send={send} />);
  expect(screen.getByText("Учебный режим", { selector: '[role="status"]', exact: false })).toBeInTheDocument();
  rerender(<OperatorPanels view={viewOf("Manual")} send={send} />);
  expect(screen.getByText("Ручной режим", { selector: '[role="status"]', exact: false })).toBeInTheDocument();
});

test("manual_edit_refusal_is_in_words", async () => {
  const send = sendCommand().mockRejectedValue({ kind: "TimerIsTheStage", message: "internal" });
  render(<OperatorPanels view={viewOf("Manual")} send={send} />);
  fireEvent.click(screen.getByText("Ручной ввод", { selector: "summary" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Время боя" }), { target: { value: "1:20" } });
  fireEvent.click(screen.getByRole("button", { name: "Установить время боя" }));
  expect(send).toHaveBeenCalledExactlyOnceWith({ ManualEdit: { Timer: { minutes: 1, seconds: 20 } } });
  expect(await screen.findByTestId("handsets-notice")).toHaveTextContent("В туле часы показывают этап");
  expect(screen.getByTestId("handsets-notice")).not.toHaveTextContent("internal");
});

test("tul_buttons_only_in_tul_modes", () => {
  const send = sendCommand();
  const { rerender } = render(<OperatorPanels view={viewOf("Emulator")} send={send} />);
  expect(screen.queryByRole("button", { name: /Туль, красный, кнопка 1/ })).not.toBeInTheDocument();
  rerender(<OperatorPanels view={viewOf("Emulator", tulJson)} send={send} />);
  fireEvent.click(screen.getByText("Пульты судей и нарушения"));
  expect(screen.getAllByRole("group", { name: /^Пульт судьи/ })).toHaveLength(5);
  expect(screen.getAllByRole("button", { name: /Туль, красный, кнопка 1/ })).toHaveLength(5);
});

test("device_line_switches_to_no_rachok_mode_and_back", async () => {
  const onSwitch = vi.fn().mockResolvedValue(undefined);
  const { rerender } = render(
    <OperatorPanels view={{ ...(runningJson as OperatorView), bout: null, device: { kind: "Hardware", link: "Searching" } }} send={sendCommand()} onSwitchDevice={onSwitch} />,
  );
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Без внешней панели" })); });
  expect(onSwitch).toHaveBeenCalledWith("Manual");

  rerender(
    <OperatorPanels view={{ ...(runningJson as OperatorView), bout: null, device: { kind: "Manual", link: null } }} send={sendCommand()} onSwitchDevice={onSwitch} />,
  );
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Включить внешнюю панель" })); });
  expect(onSwitch).toHaveBeenLastCalledWith("Hardware");
});

test("manual_tul_accepts_decimal_points", async () => {
  const send = sendCommand();
  render(<OperatorPanels view={viewOf("Manual", tulJson)} send={send} />);
  fireEvent.click(screen.getByText("Ручной ввод", { selector: "summary" }));
  const valueInput = screen.getByLabelText("Значение");
  fireEvent.change(valueInput, { target: { value: "9.5" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Записать" })); });
  expect(send).toHaveBeenCalledWith({ ManualEdit: { Points: { side: "Red", judge: 1, value: 95 } } });
});

test.each(["Manual", "Emulator"] as const)("reject held Space and duplicate stop on %s", async (kind) => {
  const send = sendCommand();
  const view = viewOf(kind);
  const { rerender } = render(<OperatorPanels view={{ ...view, resultRevision: 10 }} send={send} />);
  const button = screen.getByRole("button", { name: "Стоп" });
  fireEvent.keyDown(button, { key: " " });
  rerender(<OperatorPanels view={{ ...view, resultRevision: 11 }} send={send} />);
  fireEvent.keyUp(button, { key: " " });
  fireEvent.click(button, { detail: 0 });
  expect(send).not.toHaveBeenCalled();
  for (const detail of [1, 2]) {
    await act(async () => {
      fireEvent.pointerDown(button);
      fireEvent.pointerUp(button);
      fireEvent.click(button, { detail });
    });
  }
  expect(send).toHaveBeenCalledTimes(1);
});
