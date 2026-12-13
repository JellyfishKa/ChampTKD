import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { loadSecretaryTournament } from "../../api";
import { initI18n } from "../../i18n";
import MatMonitor from "../MatMonitor";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("../../api", () => ({ loadSecretaryTournament: vi.fn() }));

test("all-mats host is labelled in cards, filters and events, stale scores survive transient outages only", async () => {
  await initI18n("ru");
  const workspace = {
    input: { name: "Cup", signups: "", categoryCodes: { "1": "10101" } },
    preview: {
      athleteCount: 2, clubCount: 1, divisionCount: 1, boutCount: 1,
      divisions: [{ id: "1", name: "Test A", mat: 1, athleteCount: 2, boutCount: 1 }],
    },
  };
  vi.mocked(loadSecretaryTournament).mockResolvedValue(workspace);
  const data = {
    mats: [
      { mat: 0, local: true, online: true, live: null },
      { mat: 1, local: false, online: true, live: {
        onBoard: true, round: { kind: "FirstTechnical", index: null }, category: "Test A", division: 1, number: 1,
      } },
    ],
    events: [
      { mat: 0, kind: "connected", atMs: 1000 },
      { mat: 1, kind: "offBoard", atMs: 2000, division: 1 },
    ],
    journalError: false,
  };
  vi.mocked(invoke).mockResolvedValueOnce(data).mockRejectedValueOnce("temporary")
    .mockRejectedValueOnce("operator.assignment.hostOnly").mockResolvedValue(data);
  vi.useFakeTimers();
  try {
    await act(async () => { render(<MatMonitor {...workspace} />); });
    expect(screen.getByRole("heading", { name: "Головной компьютер" })).toBeVisible();
    expect(screen.getByText("До первого действия")).toBeVisible();
    fireEvent.click(screen.getByText(/Журнал событий/));
    const history = screen.getByRole("list");
    expect(history).toHaveTextContent("10101 · Test A");
    expect(screen.getByRole("option", { name: "Головной компьютер" })).toHaveValue("0");
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "0" } });
    expect(within(history).getByRole("listitem")).toHaveTextContent("Головной компьютер");
    await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
    expect(history).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent("последние полученные данные");
    await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
    expect(screen.queryByRole("list")).toBeNull();
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(screen.getByRole("heading", { name: "Головной компьютер" })).toBeVisible();
  } finally { vi.useRealTimers(); }
});
