import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import App from "../App";
import StartScreen from "../components/StartScreen";
import * as api from "../api";
import * as i18nModule from "../i18n";
import LanguageSwitch from "../components/LanguageSwitch";
import type { OperatorView } from "../lib/view";
import runningJson from "../fixtures/operator-running.json";

const running = runningJson as unknown as OperatorView;

vi.mock("../api");
vi.mock("../components/LanguageSwitch", () => ({ default: vi.fn(() => <div>Язык</div>) }));
vi.mock("../i18n", async (importActual) => {
  const actual = await importActual<typeof import("../i18n")>();
  return { ...actual, initI18n: vi.fn(actual.initI18n) };
});

const getSettings = vi.mocked(api.getSettings);
const appVersion = vi.mocked(api.appVersion);
const logUiError = vi.mocked(api.logUiError);
const initI18n = vi.mocked(i18nModule.initI18n);

beforeEach(() => {
  vi.clearAllMocks();
  appVersion.mockResolvedValue("0.1.0");
  vi.mocked(api.lanRebindAvailable).mockResolvedValue(false);
  vi.mocked(api.tournamentOpen).mockResolvedValue({ open: true, notice: null, trainingExists: false });
  vi.mocked(api.onLanBracketSync).mockResolvedValue(() => {});
  vi.mocked(api.onMatPanic).mockResolvedValue(() => {});
  vi.mocked(api.onTournamentStatus).mockResolvedValue(() => {});
  vi.mocked(api.onMatUnavailable).mockResolvedValue(() => {});
  vi.mocked(api.onOperatorView).mockResolvedValue(() => {});
  vi.mocked(api.onBoardView).mockResolvedValue(() => {});
  vi.mocked(api.onBoardSettings).mockResolvedValue(() => {});
  vi.mocked(api.getBoardView).mockReturnValue(new Promise(() => {}));
});

test("a mat operator joins with the secretary's address, code and mat number", async () => {
  await initI18n("en");
  vi.mocked(api.joinLanMat).mockResolvedValue();
  const onStarted = vi.fn();
  render(<StartScreen notice={null} trainingExists={false} onStarted={onStarted} />);
  expect(screen.getByRole("button", { name: "Connect mat" })).toHaveAccessibleDescription(
    /automatically sends.*tournament.*secretary.*local network/,
  );
  fireEvent.change(screen.getByLabelText("Secretary address"), { target: { value: "192.168.1.10:47831" } });
  fireEvent.change(screen.getByLabelText("Connection code"), { target: { value: "test-code" } });
  fireEvent.change(screen.getByLabelText("Mat number"), { target: { value: "2" } });
  fireEvent.click(screen.getByRole("button", { name: "Connect mat" }));
  await waitFor(() => expect(onStarted).toHaveBeenCalledOnce());
  expect(api.joinLanMat).toHaveBeenCalledWith("192.168.1.10:47831", "test-code", 2);
});

test("rejoining shows why switching to a new copy is blocked", async () => {
  await initI18n("en");
  vi.mocked(api.joinLanMat).mockRejectedValueOnce("lan.pendingBeforeJoin");
  const onStarted = vi.fn();
  render(<StartScreen notice={null} trainingExists={false} onStarted={onStarted} />);
  fireEvent.change(screen.getByLabelText("Secretary address"), { target: { value: "192.168.1.11" } });
  fireEvent.change(screen.getByLabelText("Connection code"), { target: { value: "test-code" } });
  fireEvent.click(screen.getByRole("button", { name: "Connect mat" }));
  expect(await screen.findByText(/This mat has unsent results/)).toBeInTheDocument();
  expect(onStarted).not.toHaveBeenCalled();
});

test("the connection screen opens even if a local tournament is already open", async () => {
  getSettings.mockResolvedValue({ schema: 1, language: "en" } as api.Settings);
  window.location.hash = "#/lan";
  try {
    render(<App />);
    expect(await screen.findByRole("button", { name: "Connect mat" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Home" })).toHaveAttribute("href", "#/home");
  } finally {
    window.location.hash = "";
  }
});

test("a paired mat changes its address without joining another copy", async () => {
  getSettings.mockResolvedValue({ schema: 1, language: "en" } as api.Settings);
  vi.mocked(api.lanRebindAvailable).mockResolvedValue(true);
  vi.mocked(api.rebindLanMat).mockRejectedValueOnce("lan.rebindIdentity").mockResolvedValueOnce();
  window.location.hash = "#/lan";
  try {
    render(<App />);
    const address = await screen.findByLabelText("New secretary address");
    fireEvent.change(address, { target: { value: "192.168.1.20" } });
    fireEvent.click(screen.getByRole("button", { name: "Save address" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/original pairing could not be confirmed/);
    fireEvent.change(address, { target: { value: "192.168.1.21" } });
    fireEvent.click(screen.getByRole("button", { name: "Save address" }));
    expect(await screen.findByText(/Address updated/)).toBeInTheDocument();
    expect(api.rebindLanMat).toHaveBeenLastCalledWith("192.168.1.21");
    expect(api.joinLanMat).not.toHaveBeenCalled();
  } finally {
    window.location.hash = "";
  }
});

test("the quick start is shown once and can be opened again", async () => {
  await initI18n("en");
  const props = { notice: null, trainingExists: false, onStarted: vi.fn() };
  localStorage.removeItem("champtkd.quickStartSeen");
  try {
    const first = render(<StartScreen {...props} />);
    expect(screen.getByRole("heading", { name: "Getting started" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Got it" }));
    first.unmount();

    render(<StartScreen {...props} />);
    expect(screen.queryByRole("heading", { name: "Getting started" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Getting started" }));
    expect(screen.getByRole("heading", { name: "Getting started" })).toBeInTheDocument();
  } finally {
    localStorage.removeItem("champtkd.quickStartSeen");
  }
});

test("if loading settings fails the app renders in Russian and logs the error", async () => {
  const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
  getSettings.mockRejectedValue("settings broken");
  vi.mocked(api.tournamentOpen).mockResolvedValueOnce({ open: false, notice: null, trainingExists: false });
  render(<App />);
  expect(await screen.findByText("Язык")).toBeInTheDocument();
  expect(initI18n).toHaveBeenCalledWith("ru");
  expect(errorSpy).toHaveBeenCalled();
  expect(logUiError).toHaveBeenCalledWith(expect.stringContaining("settings broken"));
  errorSpy.mockRestore();
});

test("if i18n initialisation fails the app still renders and logs the error", async () => {
  const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
  getSettings.mockResolvedValue({ schema: 1, language: "ru" } as api.Settings);
  // Initialise for real, then reject: the window must render regardless.
  const actualInit = (await vi.importActual<typeof import("../i18n")>("../i18n")).initI18n;
  initI18n.mockImplementationOnce(async (l) => {
    await actualInit(l);
    throw new Error("init failed");
  });
  render(<App />);
  expect(await screen.findByRole("main")).toBeInTheDocument();
  expect(errorSpy).toHaveBeenCalled();
  expect(logUiError).toHaveBeenCalledWith(expect.stringContaining("init failed"));
  errorSpy.mockRestore();
});

describe("the hall's window", () => {
  afterEach(() => {
    window.location.hash = "";
  });

  test("does not listen to the operator's feed", async () => {
    vi.mocked(api.getBoardSettings).mockResolvedValue({ language: "ru", animations: true });
    window.location.hash = "#/board";
    const { container } = render(<App />);
    await waitFor(() => expect(container.querySelector('main[data-route="board"]')).not.toBeNull(), { timeout: 5_000 });
    expect(api.onOperatorView).not.toHaveBeenCalled();
    expect(api.onLanBracketSync).not.toHaveBeenCalled();
    expect(api.tournamentOpen).not.toHaveBeenCalled();
  });
});

test("a view of an open mat does not render the main window again", async () => {
  getSettings.mockResolvedValue({ schema: 1, language: "ru", animations: true } as api.Settings);
  const handlers: ((view: OperatorView) => void)[] = [];
  vi.mocked(api.onOperatorView).mockImplementation(async (handler) => {
    handlers.push(handler);
    return () => {};
  });
  vi.mocked(api.getOperatorView).mockReturnValue(new Promise(() => {}));
  render(<App />);
  await waitFor(() => expect(handlers.length).toBeGreaterThan(0));
  await screen.findByText("Настройки и сервис");
  const switchRenders = () => vi.mocked(LanguageSwitch).mock.calls.length;
  // The first view opens the screen; later ones change nothing in the window around it.
  act(() => handlers.forEach((h) => h(running)));
  fireEvent.click(screen.getByText("Настройки и сервис"));
  expect(screen.getByText("Язык")).toBeInTheDocument();
  const afterFirst = switchRenders();
  act(() => handlers.forEach((h) => h(running)));
  act(() => handlers.forEach((h) => h(running)));
  expect(switchRenders()).toBe(afterFirst);
});

test("the mat's notices, the language and the version are on the operator's screen", async () => {
  getSettings.mockResolvedValue({ schema: 1, language: "ru", animations: true } as api.Settings);
  const views: ((view: OperatorView) => void)[] = [];
  vi.mocked(api.onOperatorView).mockImplementation(async (handler) => {
    views.push(handler);
    return () => {};
  });
  vi.mocked(api.getOperatorView).mockReturnValue(new Promise(() => {}));
  let unavailable: ((u: api.MatUnavailable) => void) | undefined;
  vi.mocked(api.onMatUnavailable).mockImplementation(async (handler) => {
    unavailable = handler;
    return () => {};
  });
  let bracketNotice: ((value: api.LanBracketNotice | null) => void) | undefined;
  vi.mocked(api.onLanBracketSync).mockImplementation(async (handler) => {
    bracketNotice = handler;
    return () => {};
  });
  let panicked: (() => void) | undefined;
  vi.mocked(api.onMatPanic).mockImplementation(async (handler) => {
    panicked = handler;
    return () => {};
  });
  const { container } = render(<App />);
  await waitFor(() => expect(unavailable && panicked && bracketNotice && container.querySelector(".op-screen")).toBeTruthy());
  const onScreen = (e: HTMLElement) => expect(e.closest(".op-screen")).not.toBeNull();

  // No view yet: the mat cannot be opened, and the screen says so above its empty middle.
  act(() => unavailable!({ kind: "Store" }));
  onScreen(screen.getByRole("alert"));
  expect(screen.getByRole("alert")).toHaveTextContent("Файл турнира не открывается");
  onScreen(screen.getByText("Настройки и сервис"));
  fireEvent.click(screen.getByText("Настройки и сервис"));
  onScreen(screen.getByText("Язык"));
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByText("Язык")).toBeNull();
  onScreen(await screen.findByText("Версия 0.1.0"));

  // A view: the mat is back; a fault it recovered from stays until read.
  act(() => views.forEach((h) => h(running)));
  act(() => panicked!());
  const alert = screen.getByText(/В работе ковра был сбой/);
  onScreen(alert);
  expect(alert.closest(".op-notices")).not.toBeNull();
  act(() => bracketNotice!("lan.syncRetrying"));
  onScreen(screen.getByText(/Синхронизация с секретариатом задерживается/));
  const sync = vi.mocked(api.syncLanResults);
  sync.mockRejectedValueOnce("disconnected").mockResolvedValueOnce(1);
  const retry = screen.getByRole("button", { name: "Повторить сейчас" });
  fireEvent.click(retry);
  expect(await screen.findByText(/Обмен пока недоступен/)).toBeInTheDocument();
  fireEvent.click(retry);
  expect(await screen.findByText(/Обмен с секретариатом завершён/)).toBeInTheDocument();
  expect(sync).toHaveBeenCalledTimes(2);
  act(() => bracketNotice!(null));
  expect(screen.queryByText(/Синхронизация с секретариатом задерживается/)).not.toBeInTheDocument();
  act(() => bracketNotice!("lan.syncRetrying"));
  expect(screen.queryByText(/Обмен с секретариатом завершён/)).not.toBeInTheDocument();
  act(() => bracketNotice!("lan.bracketConflict"));
  onScreen(screen.getByText(/результат записан по старой сетке/));
  act(() => bracketNotice!(null));
  expect(screen.queryByText(/результат записан по старой сетке/)).not.toBeInTheDocument();
  onScreen(screen.getByText("Настройки и сервис"));
  fireEvent.click(screen.getByText("Настройки и сервис"));
  onScreen(screen.getByText("Язык"));
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByText("Язык")).toBeNull();
  onScreen(screen.getByText("Версия 0.1.0"));
});
