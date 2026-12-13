import { fireEvent, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { EquipmentStatus } from "../equipment";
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
