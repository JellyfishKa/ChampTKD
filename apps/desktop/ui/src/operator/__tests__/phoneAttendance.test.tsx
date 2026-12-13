import { fireEvent, render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { clearPhoneAttendance, getPhoneServerStatus, type PhoneServerStatus } from "../../api";
import { PhoneRemotesPanel } from "../PhoneRemotesPanel";

vi.mock("../../api", async (importActual) => ({
  ...await importActual<typeof import("../../api")>(),
  getPhoneServerStatus: vi.fn(),
  clearPhoneAttendance: vi.fn(),
}));

beforeAll(() => initI18n("ru"));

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
