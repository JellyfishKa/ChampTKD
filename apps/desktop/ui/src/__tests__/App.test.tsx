import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import App from "../App";
// Load the real operator bundle during test collection. The session tests
// exercise its menu and event ordering independently of Vite's cold transform.
import "../operator/OperatorScreen";
import StartScreen from "../components/StartScreen";
import MatSessionActions from "../components/MatSessionActions";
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

test.each([
  ["Invalid pairing code", /Incorrect connection code/],
  ["Too many invalid pairing attempts; wait 30 seconds", /Wait 30 seconds/],
  ["This mat has no assigned groups", /No categories are assigned/],
  ["lan.pairingExpired", /end the mat session and connect with a new code/],
] as const)("the operator can correct the address and code after %s", async (failure, message) => {
  await initI18n("en");
  vi.mocked(api.joinLanMat).mockRejectedValueOnce(failure).mockResolvedValueOnce();
  const onStarted = vi.fn();
  render(<StartScreen notice={null} trainingExists={false} onStarted={onStarted} />);
  const address = screen.getByLabelText("Secretary address");
  const code = screen.getByLabelText("Connection code");
  const connect = screen.getByRole("button", { name: "Connect mat" });
  fireEvent.change(address, { target: { value: "192.168.1.11" } });
  fireEvent.change(code, { target: { value: "123456" } });
  fireEvent.click(connect);
  expect(await screen.findByRole("alert")).toHaveTextContent(message);
  fireEvent.change(address, { target: { value: "192.168.1.12" } });
  fireEvent.change(code, { target: { value: "654321" } });
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.click(connect);
  await waitFor(() => expect(onStarted).toHaveBeenCalledOnce());
  expect(api.joinLanMat).toHaveBeenLastCalledWith("192.168.1.12", "654321", 1);
});

describe("ending a local mat session", () => {
  // jsdom has a dialog element, but no top layer. Exercise the same open/close events.
  const needsDialog = typeof HTMLDialogElement.prototype.showModal !== "function";
  beforeAll(() => {
    if (!needsDialog) return;
    HTMLDialogElement.prototype.showModal = function () {
      this.open = true;
      this.querySelector("button")?.focus();
    };
    HTMLDialogElement.prototype.close = function () {
      this.open = false;
      this.dispatchEvent(new Event("close"));
    };
  });
  afterAll(() => {
    if (!needsDialog) return;
    Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
    Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
  });
  beforeEach(() => {
    vi.mocked(api.finishMatSession).mockReset();
    getSettings.mockResolvedValue({ schema: 1, language: "en" } as api.Settings);
    window.location.hash = "#/home";
  });
  afterEach(() => { window.location.hash = ""; });

  test("cancel is safe and the operator can finish after a failed startup without resetting", async () => {
    const notice = { kind: "LastTournamentMissing" as const, path: "lost.champ" };
    vi.mocked(api.tournamentOpen).mockResolvedValueOnce({ open: false, notice, trainingExists: true });
    vi.mocked(api.finishMatSession).mockResolvedValueOnce(null);
    render(<App />);
    expect(await screen.findByText(/lost.champ/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Reset mat with a backup…" }));
    const dialog = screen.getByRole("dialog");
    expect(dialog).toHaveAccessibleDescription(/Unsent results may remain only on this computer/);
    expect(dialog).not.toHaveAccessibleDescription(/cannot verify/);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(api.finishMatSession).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "End mat session" }));
    expect(screen.getByRole("dialog")).toHaveAccessibleDescription(/remain on disk.*cannot verify.*Check the file/);
    fireEvent.click(screen.getByRole("button", { name: "End session" }));
    expect(await screen.findByText(/Mat session ended/)).toBeInTheDocument();
    expect(api.finishMatSession).toHaveBeenCalledExactlyOnceWith(false);
    expect(screen.queryByText(/lost.champ/)).toBeNull();
    expect(screen.queryByRole("button", { name: "End mat session" })).toBeNull();
    expect(screen.getByLabelText("Connection code")).toHaveValue("");
  });

  test("an expired pairing can be reset from the operator menu even if the status arrives before the backup path", async () => {
    window.location.hash = "#/";
    getSettings.mockResolvedValue({ schema: 1, language: "ru" } as api.Settings);
    vi.mocked(api.getOperatorView).mockReturnValue(new Promise(() => {}));
    let done!: (path: string) => void;
    vi.mocked(api.finishMatSession).mockReturnValueOnce(new Promise((resolve) => { done = resolve; }));
    render(<App />);
    const menu = await screen.findByRole("button", { name: "Настройки и сервис" }, { timeout: 10000 });
    act(() => vi.mocked(api.onLanBracketSync).mock.calls[0][0]("lan.pairingExpired"));
    expect(screen.getByRole("alert")).toHaveTextContent(/войдите с новым кодом/);
    expect(screen.getByRole("link", { name: "Настройки подключения" })).toHaveAttribute("href", "#/lan");
    fireEvent.click(menu);
    expect(screen.getByRole("button", { name: "Завершить работу на ковре" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Сбросить ковёр с резервной копией…" }));
    fireEvent.click(screen.getByRole("button", { name: "Сохранить копию и сбросить" }));
    expect(api.finishMatSession).toHaveBeenCalledExactlyOnceWith(true);
    expect(screen.getByRole("button", { name: "Завершаем работу…" })).toBeDisabled();
    vi.mocked(api.tournamentOpen).mockResolvedValueOnce({ open: false, notice: null, trainingExists: false });
    act(() => vi.mocked(api.onTournamentStatus).mock.calls[0][0]());
    await screen.findByRole("button", { name: "Подключить ковёр" });
    const backup = "C:\\mat-backups\\Турнир 1.champ";
    await act(async () => done(backup));
    expect(await screen.findByText(backup)).toBeInTheDocument();
    expect(screen.queryByText(/войдите с новым кодом/)).toBeNull();
    expect(screen.queryByRole("link", { name: "Вернуться на ковёр" })).toBeNull();
    expect(window.location.hash).toBe("#/home");
  }, 15000);

  test.each([
    ["lan.pendingBeforeJoin", false, /unsent results.*Reset mat with a backup.*only on this computer/],
    ["lan.rebindBusy", false, /Retry in a few seconds/],
    ["A bout is still on the board", false, /unfinished bout/],
    ["A bout is still on the board", true, /unfinished bout/],
    ["matSession.backupFailed", true, /mat was not reset/],
    ["matSession.saveFailed", false, /mat remains open/],
    ["matSession.notOpen", false, /No mat is open/],
  ] as const)("failure %s with backup %s never reports success or retries implicitly", async (failure, backup, message) => {
    await initI18n("en");
    const finished = vi.fn();
    vi.mocked(api.finishMatSession).mockRejectedValueOnce(failure);
    render(<MatSessionActions onFinished={finished} />);
    fireEvent.click(screen.getByRole("button", { name: backup ? "Reset mat with a backup…" : "End mat session" }));
    expect(screen.getByRole("dialog")).not.toHaveAccessibleDescription(/cannot verify/);
    if (!backup) expect(screen.getByRole("dialog")).toHaveAccessibleDescription(/Mat overview/);
    expect(api.finishMatSession).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: backup ? "Save backup and reset" : "End session" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(message);
    expect(api.finishMatSession).toHaveBeenCalledExactlyOnceWith(backup);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(finished).not.toHaveBeenCalled();
  });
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
