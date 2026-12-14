import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { getPhoneAttendance, onPhoneAttendance, setPhoneAttendance, type MatAttendance } from "../../api";
import { initI18n } from "../../i18n";
import { AttendanceBadge, AttendanceContext, AttendanceControl, useMatAttendance } from "../Attendance";

vi.mock("../../api", () => ({
  getPhoneAttendance: vi.fn(),
  setPhoneAttendance: vi.fn(),
  onPhoneAttendance: vi.fn(),
}));

beforeAll(() => initI18n("ru"));

const athlete = { key: "3:7", name: "Участник", team: false, drawNumber: 3, club: "Клуб" };
function Mat({ division = 3 }: { division?: number }) {
  const source = useMatAttendance(division);
  return (
    <AttendanceContext.Provider value={source.view}>
      <AttendanceBadge person={{ ...athlete, number: 3 }} />
      <AttendanceControl key={division} source={source} label="Туль" onClose={() => undefined} />
    </AttendanceContext.Provider>
  );
}

test("live badge and roll call follow the phone; edits, stale responses and resets stay scoped to the roster", async () => {
  let notify!: () => void;
  const remove = vi.fn();
  vi.mocked(onPhoneAttendance).mockImplementation(async callback => { notify = callback; return remove; });
  let view: MatAttendance = {
    division: "3", athletes: [athlete], attendance: {}, revisions: {}, scope: 87,
  };
  vi.mocked(getPhoneAttendance).mockImplementation(async () => view);
  const { rerender } = render(<Mat />);
  await waitFor(() => expect(notify).toBeDefined());
  view = { ...view, attendance: { "3:7": "called" }, revisions: { "3:7": 9 } };
  await act(async () => notify());
  expect(screen.getByText("Вызван")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Явка" }));
  const picker = await screen.findByRole("combobox", { name: /Участник/ });
  expect(picker).toHaveValue("called");
  vi.mocked(setPhoneAttendance).mockImplementationOnce(async () => {
    view = { ...view, attendance: { "3:7": "present" }, revisions: { "3:7": 10 } };
    return view;
  });
  fireEvent.change(picker, { target: { value: "present" } });
  await waitFor(() => expect(picker).toHaveValue("present"));
  expect(setPhoneAttendance).toHaveBeenCalledWith(87, "3:7", "present", 9);
  vi.mocked(setPhoneAttendance).mockImplementationOnce(async () => {
    view = { ...view, attendance: { "3:7": "absent" }, revisions: { "3:7": 11 } };
    throw "phones.attendanceChanged";
  });
  fireEvent.change(picker, { target: { value: "" } });
  expect(await screen.findByRole("alert")).toHaveTextContent("Явка изменилась");
  await waitFor(() => expect(picker).toHaveValue("absent"));
  expect(setPhoneAttendance).toHaveBeenCalledWith(87, "3:7", null, 10);
  view = { ...view, attendance: {}, revisions: { "3:7": 12 } };
  await act(async () => notify());
  expect(picker).toHaveValue("");
  expect(screen.getByRole("status")).toHaveTextContent("Отмечено 0 из 1");
  rerender(<Mat division={4} />);
  await waitFor(() => expect(remove).toHaveBeenCalled());
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByText("Вызван")).toBeNull();
});
