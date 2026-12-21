import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { loadSecretaryTournament } from "../../api";
import { initI18n } from "../../i18n";
import MatMonitor from "../MatMonitor";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("../../api", () => ({ loadSecretaryTournament: vi.fn() }));

const collected = { ready: [2], pending: [], failed: [], localError: false };

async function openMonitor(language: "ru" | "en" = "ru", collection?: unknown) {
  await initI18n(language);
  const workspace = {
    input: { name: "Cup", signups: "" },
    preview: { athleteCount: 0, clubCount: 0, divisionCount: 0, boutCount: 0, divisions: [] },
  };
  vi.mocked(loadSecretaryTournament).mockResolvedValue(workspace);
  vi.mocked(invoke).mockReset().mockResolvedValue({
    mats: [{ mat: 1, local: true, online: true }, { mat: 2, local: false, online: true }],
    events: [], journalError: false, collection,
  });
  render(<MatMonitor {...workspace} />);
  await screen.findByText(/Журнал событий|Event log/);
}

test("the host sees live collection issues and the ZIP reports its own snapshot even with a filter", async () => {
  await openMonitor("ru", { ready: [2, 3], pending: [4], failed: [5], localError: true });
  const zip = screen.getByRole("button", { name: "Собрать логи в ZIP" });
  expect(zip).toHaveAccessibleDescription(/автоматически.*участников/);
  expect(screen.getByText("Логи получены · №2, №3")).toBeVisible();
  expect(screen.getByText("Ожидаем логи · №4")).toBeVisible();
  expect(screen.getByText("Ошибка сбора · №5")).toBeVisible();
  expect(screen.getByText("Ошибка сбора на головном компьютере")).toBeVisible();
  fireEvent.click(screen.getByText(/Журнал событий/));
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "2" } });
  let finish!: (value: unknown) => void;
  vi.mocked(invoke).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  fireEvent.click(zip);
  expect(invoke).toHaveBeenLastCalledWith("export_competition_logs");
  expect(zip).toBeDisabled();
  expect(screen.getByRole("button", { name: /JSON/ })).toBeDisabled();
  await act(async () => finish({ ready: [2, 3, 4], pending: [6], failed: [5], localError: true }));
  const result = screen.getByText(/ZIP сохранён. Логи могут быть неполными/);
  expect(result).toHaveTextContent("№5");
  expect(result).toHaveTextContent("№6");
  expect(result).toHaveTextContent("Головной компьютер");
  expect(result).not.toHaveTextContent("№4");
  expect(zip).toBeEnabled();
  expect(screen.getByRole("combobox")).toHaveValue("2");
});

test("ZIP retries, cancelled saves and older host snapshots are handled in English", async () => {
  await openMonitor("en");
  const zip = screen.getByRole("button", { name: "Collect logs in a ZIP file" });
  vi.mocked(invoke).mockRejectedValueOnce("do not expose the path").mockResolvedValueOnce(collected)
    .mockResolvedValueOnce(null);
  fireEvent.click(zip);
  expect(await screen.findByRole("alert")).toHaveTextContent(/new file name.*disk space/);
  expect(screen.queryByText(/do not expose/)).toBeNull();
  fireEvent.click(zip);
  expect(await screen.findByText("ZIP saved.")).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
  await act(async () => fireEvent.click(zip));
  expect(screen.queryByText("ZIP saved.")).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(zip).toBeEnabled();
});

test("the full JSON event log still exports independently of the selected mat and ZIP", async () => {
  await openMonitor();
  fireEvent.click(screen.getByText(/Журнал событий/));
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "2" } });
  const save = screen.getByRole("button", { name: "Сохранить весь журнал JSON" });
  vi.mocked(invoke).mockRejectedValueOnce("disk").mockResolvedValueOnce(true).mockResolvedValueOnce(false);
  fireEvent.click(save);
  expect(await screen.findByText("Не удалось сохранить журнал")).toBeVisible();
  fireEvent.click(save);
  expect(await screen.findByText("Журнал сохранён")).toBeVisible();
  await act(async () => fireEvent.click(save));
  expect(screen.queryByText("Журнал сохранён")).toBeNull();
  expect(invoke).toHaveBeenLastCalledWith("export_mat_monitor");
});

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
      { mat: 2, kind: "transfer", atMs: 3000, division: 1, transfer: { requestedBy: 2, fromMat: 1, toMat: 2 } },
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
    for (const mat of ["1", "2"]) {
      fireEvent.change(screen.getByRole("combobox"), { target: { value: mat } });
      expect(history).toHaveTextContent("Перенос категории · Ковёр 1 → Ковёр 2");
    }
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

test("mat cards show concrete troubleshooting hints when a link or mat goes offline", async () => {
  await initI18n("ru");
  const workspace = {
    input: { name: "Cup", signups: "" },
    preview: { athleteCount: 0, clubCount: 0, divisionCount: 0, boutCount: 0, divisions: [] },
  };
  vi.mocked(loadSecretaryTournament).mockResolvedValue(workspace);
  vi.mocked(invoke).mockReset().mockResolvedValue({
    mats: [
      { mat: 1, local: false, online: true, live: { onBoard: false, link: "DriverMissing", problem: null, resultsBehind: 0, syncFailed: false, boardState: "missing" } },
      { mat: 2, local: false, online: false, lastSeenMs: 1000, live: null },
    ],
    events: [],
    journalError: false,
  });
  render(<MatMonitor {...workspace} />);
  expect(await screen.findByText(/Установите драйвер USB-COM/)).toBeVisible();
  expect(screen.getByText(/Экран табло отключён/)).toBeVisible();
  expect(screen.getByText(/Ноутбук ковра не на связи/)).toBeVisible();
});
