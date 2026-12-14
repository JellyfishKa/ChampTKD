import { act, fireEvent, render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { clearPhoneAttendance, getPhoneServerStatus, type PhoneServerStatus } from "../../api";
import { PhoneRemotesPanel } from "../PhoneRemotesPanel";

vi.mock("../../api", async (importActual) => ({
  ...await importActual<typeof import("../../api")>(),
  getPhoneServerStatus: vi.fn(),
  clearPhoneAttendance: vi.fn(),
}));

beforeAll(() => initI18n("ru"));

test("offline override requires the exact live score comparison and allows keeping the current card", async () => {
  vi.mocked(getPhoneServerStatus).mockResolvedValue(null);
  const onConfirmSource = vi.fn();
  const onClearHybrid = vi.fn();
  const change = {
    judge: 5 as const, attempt: 44, source: "Default" as const, tul: true,
    before: [24, 48] as [number, number], after: [28, 52] as [number, number],
  };
  const panel = (attempt: number) => (
    <PhoneRemotesPanel deviceKind="Hardware" hybridJudges={["Default", "Default", "Default", "Default", "Phone"]}
      sourceChanges={[{ ...change, attempt }]} onConfirmSource={onConfirmSource} onClearHybrid={onClearHybrid} />
  );
  const { rerender } = render(panel(44));
  const review = screen.getByRole("button", { name: /Сверить оценки судьи №5/ });
  fireEvent.click(review);
  expect(screen.getByRole("button", { name: /Вернуть всем/ })).toBeDisabled();
  expect(screen.getByRole("status")).toHaveTextContent("2.4 / 4.8");
  expect(screen.getByRole("status")).toHaveTextContent("2.8 / 5.2");
  fireEvent.click(screen.getByText("Оставить как есть"));
  expect(onClearHybrid).not.toHaveBeenCalled();
  expect(onConfirmSource).not.toHaveBeenCalled();
  fireEvent.click(review);
  rerender(panel(45));
  expect(screen.queryByText("Сменить источник и заменить оценки")).toBeNull();
  fireEvent.click(review);
  await act(async () => { fireEvent.click(screen.getByText("Сменить источник и заменить оценки")); });
  expect(onConfirmSource).toHaveBeenCalledExactlyOnceWith({ ...change, attempt: 45 });
});

test("alternate addresses require manual entry and a returning phone needs a new disconnect confirmation", async () => {
  const snapshot: PhoneServerStatus = {
    running: true, port: 7878, url: "http://localhost:7878/", addresses: ["localhost", "127.0.0.1"],
    qrSvg: "<svg/>", pin: "5555", locked: false, allowTimekeeper: true, autoHybrid: true, callSheetViewers: 0,
    seats: [{ role: { kind: "judge", judge: 1 }, label: "Phone A", online: true, lastSeenMs: 0,
      rttMs: null, batteryPct: null, lastPressMs: null }],
  };
  vi.mocked(getPhoneServerStatus).mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce({ ...snapshot, seats: [] }).mockResolvedValue(snapshot);
  vi.useFakeTimers();
  try {
    await act(async () => { render(<PhoneRemotesPanel />); });
    expect(screen.getByRole("img")).toBeVisible();
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "127.0.0.1" } });
    expect(screen.queryByRole("img")).toBeNull();
    expect(screen.getByText(/нет QR-кода/)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Отключить" }));
    expect(screen.getByText("Подтвердить отключение")).toBeVisible();
    await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
    expect(screen.queryByText(/Phone A/)).toBeNull();
    await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
    expect(screen.getByText(/Phone A/)).toBeVisible();
    expect(screen.queryByText("Подтвердить отключение")).toBeNull();
  } finally { vi.useRealTimers(); }
});

test("operator shares a viewer-only address and cannot erase an updated mark from an old row", async () => {
  const snapshot: PhoneServerStatus = {
    running: true, port: 7878, url: "http://localhost:7878/?pin=5555", addresses: ["localhost"],
    qrSvg: "", pin: "5555", viewerPin: "0123", locked: false, allowTimekeeper: true,
    autoHybrid: true, seats: [], callSheetViewers: 2,
    attendance: { "3:1": "present" },
    attendanceDetails: [{
      key: "3:1", category: "10103", name: "Иван Примеров", status: "present",
      changedMs: 1800000000000, revision: 42,
    }],
  };
  vi.mocked(getPhoneServerStatus).mockResolvedValue(snapshot);
  vi.mocked(clearPhoneAttendance).mockRejectedValueOnce("phones.attendanceChanged");
  render(<PhoneRemotesPanel />);
  const hint = await screen.findByText(/Тренеру дайте/);
  expect(hint).toHaveTextContent("http://localhost:7878/");
  expect(hint).toHaveTextContent("0123");
  expect(hint).not.toHaveTextContent("5555");
  fireEvent.click(screen.getByText(/Явка по листу вызова/));
  fireEvent.click(screen.getByRole("button", { name: /Снять отметку · Иван Примеров/ }));
  expect(clearPhoneAttendance).toHaveBeenCalledWith("3:1", 42);
  expect(await screen.findByRole("alert")).toHaveTextContent("Явка изменилась");
  expect(screen.getByText("Иван Примеров")).toBeVisible();
});
