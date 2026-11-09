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
  expect(screen.queryByRole("group", { name: "Пульт секундометриста" })).not.toBeInTheDocument();
  expect(screen.queryByText("Учебный режим")).not.toBeInTheDocument();
  expect(screen.queryByText("Ручной режим")).not.toBeInTheDocument();
});

test("panel_on_in_training", () => {
  render(<OperatorPanels view={viewOf("Emulator")} send={sendCommand()} />);
  expect(screen.getByRole("group", { name: "Пульт секундометриста" })).toBeInTheDocument();
  expect(screen.getAllByRole("group", { name: /^Пульт судьи/ })).toHaveLength(4);
});

test("press_sends_input", async () => {
  const send = sendCommand();
  render(<OperatorPanels view={viewOf("Emulator")} send={send} />);
  const timekeeper = screen.getByRole("group", { name: "Пульт секундометриста" });
  await act(async () => { fireEvent.click(within(timekeeper).getByRole("button", { name: "Пуск" })); });
  expect(send).toHaveBeenCalledExactlyOnceWith({ Press: { Timekeeper: "Start" } });
});

test("strip_names_the_mode", () => {
  const send = sendCommand();
  const { rerender } = render(<OperatorPanels view={viewOf("Emulator")} send={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("Учебный режим");
  rerender(<OperatorPanels view={viewOf("Manual")} send={send} />);
  expect(screen.getByRole("status")).toHaveTextContent("Ручной режим");
});

test("manual_edit_refusal_is_in_words", async () => {
  const send = sendCommand().mockRejectedValue({ kind: "TimerIsTheStage", message: "internal" });
  render(<OperatorPanels view={viewOf("Manual")} send={send} />);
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
  expect(screen.getAllByRole("group", { name: /^Пульт судьи/ })).toHaveLength(5);
  expect(screen.getAllByRole("button", { name: /Туль, красный, кнопка 1/ })).toHaveLength(5);
});
