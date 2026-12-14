import { fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { EquipmentStatus, HandsetCheck } from "../equipment";
import { EquipmentPanel } from "../EquipmentScreen";

const base: EquipmentStatus = {
  link: "Searching",
  driverMissing: false,
  sound: true,
  monitors: [],
  boardOn: "DISPLAY2",
  boardMonitor: null,
  previewOn: false,
  portOverride: null,
  ports: ["COM3"],
  activeJudges: [],
  testPicture: false,
  simulationAllowed: true,
};

const actions = {
  onSound: vi.fn(),
  onMonitor: vi.fn(),
  onPreview: vi.fn(),
  onTestPicture: vi.fn(),
  onPress: vi.fn(),
  onPort: vi.fn(),
};

beforeAll(async () => {
  await initI18n("ru");
});

beforeEach(() => {
  vi.clearAllMocks();
});

test("each_link_state_has_its_own_words", () => {
  const { rerender } = render(<EquipmentPanel status={base} {...actions} />);
  expect(screen.getByText("Внешняя панель не подключена")).toBeInTheDocument();
  rerender(<EquipmentPanel status={{ ...base, link: { PortOpenSilent: { port: "COM3" } } }} {...actions} />);
  expect(screen.getByText(/порт найден, но данные не поступают/i)).toHaveTextContent(/нажмите кнопку Ф/i);
  rerender(<EquipmentPanel status={{ ...base, link: { Connected: { port: "COM3" } } }} {...actions} />);
  expect(screen.getByText("Внешняя панель найдена")).toBeInTheDocument();
});

test("driver_missing_is_not_not_connected", () => {
  render(<EquipmentPanel status={{ ...base, driverMissing: true }} {...actions} />);
  expect(screen.getByText("Нет драйвера")).toBeInTheDocument();
  expect(screen.queryByText("Внешняя панель не подключена")).not.toBeInTheDocument();
});

test("lamp_lights_on_a_judges_change", () => {
  const { rerender } = render(<EquipmentPanel status={base} {...actions} />);
  const lamps = screen.getAllByTestId("judge-lamp");
  expect(lamps.every((lamp) => lamp.dataset.active === "false")).toBe(true);
  rerender(<EquipmentPanel status={{ ...base, activeJudges: [3] }} {...actions} />);
  expect(lamps.filter((lamp) => lamp.dataset.active === "true")).toEqual([lamps[2]]);
});

test("hardware test waits for scores and keeps confirmed, skipped and missing handsets separate", () => {
  const onCheck = vi.fn();
  const initial: HandsetCheck = {
    total: 0, phase: "ready", expected: null, actual: null, confirmed: [], skipped: [],
  };
  const panel = (check: Partial<HandsetCheck>) => (
    <EquipmentPanel
      {...actions}
      onCheck={onCheck}
      status={{ ...base, boardOn: null, activeJudges: [1], handsetCheck: { ...initial, ...check } }}
    />
  );
  const { rerender } = render(panel({}));
  expect(screen.queryByRole("button", { name: "Проверить пульты" })).toBeNull();
  rerender(panel({ total: 5 }));
  expect(screen.getByText("Без подтверждения · 1, 2, 3, 4, 5")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Проверить пульты" }));
  expect(onCheck).toHaveBeenLastCalledWith("start", null);
  rerender(panel({ total: 5, phase: "waiting", expected: 1 }));
  expect(screen.getByText(/Пульт №1.*Снимите оценку за красного.*15 секунд/)).toBeInTheDocument();
  rerender(panel({ total: 5, phase: "matched", expected: 1, actual: 1, confirmed: [1] }));
  fireEvent.click(screen.getByRole("button", { name: "К пульту №2" }));
  expect(onCheck).toHaveBeenLastCalledWith("next", 1);
  rerender(panel({ total: 5, phase: "mismatch", expected: 2, actual: 4, confirmed: [1] }));
  expect(screen.getByText(/Ждали пульт №2, изменилась оценка судьи №4/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Повторить №2" }));
  expect(onCheck).toHaveBeenLastCalledWith("retry", 2);
  rerender(panel({ total: 5, phase: "timeout", expected: 2, confirmed: [1] }));
  fireEvent.click(screen.getByRole("button", { name: "Пропустить №2" }));
  expect(onCheck).toHaveBeenLastCalledWith("skip", 2);
  rerender(panel({ total: 5, phase: "done", confirmed: [1, 3, 5], skipped: [2, 4] }));
  expect(screen.getByText("Отклик 3 из 5 · 1, 3, 5")).toBeInTheDocument();
  expect(screen.getByText("Без подтверждения · 2, 4")).toBeInTheDocument();
  expect(screen.getByText("Пропущены · 2, 4")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Проверить заново" }));
  expect(onCheck).toHaveBeenLastCalledWith("start", null);
  rerender(panel({ total: 4, phase: "waiting", expected: 1 }));
  expect(screen.getAllByTestId("judge-lamp")).toHaveLength(4);
  expect(screen.getByText(/Пульт №1.*балл/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Остановить проверку" }));
  expect(onCheck).toHaveBeenLastCalledWith("stop", 1);
});

test("simulation_off_during_a_bout", () => {
  const { rerender } = render(<EquipmentPanel status={{ ...base, simulationAllowed: false }} {...actions} />);
  const press = screen.getByRole("button", { name: "Имитировать нажатие судьи 3" });
  expect(press).toBeDisabled();
  fireEvent.click(press);
  expect(actions.onPress).not.toHaveBeenCalled();
  rerender(<EquipmentPanel status={base} {...actions} />);
  fireEvent.click(press);
  expect(actions.onPress).toHaveBeenCalledWith(3);
});

test("port_choice_is_under_more", () => {
  const { rerender } = render(<EquipmentPanel status={base} {...actions} />);
  const more = screen.getByText("Дополнительно").closest("details")!;
  expect(more).not.toHaveAttribute("open");
  fireEvent.click(within(more).getByText("Дополнительно"));
  fireEvent.change(within(more).getByLabelText("Порт внешней панели"), { target: { value: "COM3" } });
  expect(actions.onPort).toHaveBeenCalledWith("COM3");
  rerender(<EquipmentPanel status={{ ...base, portOverride: "COM3" }} {...actions} />);
  fireEvent.click(within(more).getByRole("button", { name: "Переподключить панель" }));
  expect(actions.onPort.mock.calls).toEqual([["COM3"], ["COM3"]]);
});

test("a_hidden_board_needs_an_explicit_preview_for_simulation", () => {
  render(
    <EquipmentPanel
      status={{
        ...base,
        boardOn: null,
        monitors: [{ name: "DISPLAY1", primary: true, width: 1920, height: 1080 }],
      }}
      {...actions}
    />,
  );
  expect(screen.getByRole("button", { name: "Имитировать нажатие судьи 1" })).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Показать табло в окне" }));
  expect(actions.onPreview).toHaveBeenCalledWith(true);
});

test("a refused equipment command is told by its kind", async () => {
  const api = await import("../../api");
  vi.spyOn(api, "getEquipmentStatus").mockResolvedValue(base);
  vi.spyOn(api, "finishEquipmentCheck").mockResolvedValue();
  vi.spyOn(api, "logUiError").mockImplementation(() => {});
  const testSound = vi.spyOn(api, "testSound");
  const { default: EquipmentScreen } = await import("../EquipmentScreen");
  render(<EquipmentScreen />);
  const button = await screen.findByRole("button", { name: "Проверить звук" });

  testSound.mockRejectedValueOnce({ kind: "BoutRunning", message: "the mat is not ready" });
  fireEvent.click(button);
  expect(await screen.findByRole("alert")).toHaveTextContent("Пока бой на табло");

  testSound.mockRejectedValueOnce({ kind: "SettingsNotSaved", message: "disk" });
  fireEvent.click(await screen.findByRole("button", { name: "Проверить звук" }));
  expect(await screen.findByText(/Не удалось сохранить настройку/)).toHaveAttribute("role", "alert");

  testSound.mockRejectedValueOnce({ kind: "Unheard", message: "?" });
  fireEvent.click(await screen.findByRole("button", { name: "Проверить звук" }));
  expect(await screen.findByText("Не удалось выполнить команду проверки.")).toHaveAttribute("role", "alert");
  vi.restoreAllMocks();
});
