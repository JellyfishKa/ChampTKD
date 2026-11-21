import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "../App";
import * as api from "../api";
import { BoardWindow } from "../board/Board";
import i18n from "i18next";

vi.mock("../api", async (importActual) => {
  const actual = await importActual<typeof import("../api")>();
  const mocked: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(actual)) {
    mocked[name] = typeof value === "function" && name !== "isCommandError" ? vi.fn() : value;
  }
  return mocked;
});
vi.mock("../board/Board", () => ({
  BoardWindow: vi.fn(() => <main data-route="board" />),
}));

vi.mock("../operator/OperatorScreen", () => ({
  default: ({ notices, footer }: { notices?: React.ReactNode; footer?: React.ReactNode }) => (
    <div data-testid="operator-screen">{notices}{footer}</div>
  ),
}));

const settings: api.Settings = {
  schema: 2,
  language: "en",
  board_monitor: null,
  animations: true,
  device: "Auto",
  last_tournament: null,
};
const closed: api.TournamentStatus = { open: false, notice: null, trainingExists: false };
const START = "Start a training tournament";
const handlers: {
  panic?: () => void;
  unavailable?: (u: api.MatUnavailable) => void;
  operator?: () => void;
  status?: () => void;
} = {};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.getSettings).mockResolvedValue(settings);
  vi.mocked(api.getBoardSettings).mockResolvedValue({ language: "en", animations: true });
  vi.mocked(api.onBoardSettings).mockResolvedValue(() => {});
  vi.mocked(api.appVersion).mockResolvedValue("0.1.0");
  vi.mocked(api.tournamentOpen).mockResolvedValue(closed);
  vi.mocked(api.startTrainingTournament).mockResolvedValue();
  vi.mocked(api.onLanBracketSync).mockResolvedValue(() => {});
  vi.mocked(api.onMatPanic).mockImplementation(async (h) => {
    handlers.panic = h;
    return () => {};
  });
  vi.mocked(api.onMatUnavailable).mockImplementation(async (h) => {
    handlers.unavailable = h;
    return () => {};
  });
  vi.mocked(api.onTournamentStatus).mockImplementation(async (h) => {
    handlers.status = h;
    return () => {};
  });
  const operatorHandlers: ((v: never) => void)[] = [];
  handlers.operator = () => operatorHandlers.forEach((h) => h({} as never));
  vi.mocked(api.onOperatorView).mockImplementation(async (h) => {
    operatorHandlers.push(h);
    return () => {};
  });
});

afterEach(() => {
  window.location.hash = "";
});

test("the board route is the board window with the animations setting", async () => {
  vi.mocked(api.getBoardSettings).mockResolvedValue({ language: "en", animations: false });
  window.location.hash = "#/board";
  render(<App />);
  expect(await screen.findByRole("main")).toHaveAttribute("data-route", "board");
  expect(vi.mocked(BoardWindow).mock.calls.at(-1)?.[0]).toEqual({ animations: false });
});

test("the board window takes a new language and animations at once", async () => {
  let changed: ((s: api.BoardSettings) => void) | undefined;
  vi.mocked(api.onBoardSettings).mockImplementation(async (h) => {
    changed = h;
    return () => {};
  });
  window.location.hash = "#/board";
  render(<App />);
  await screen.findByRole("main");
  await act(async () => {});
  expect(changed).toBeDefined();
  await act(async () => changed!({ language: "ru", animations: false }));
  expect(vi.mocked(BoardWindow).mock.calls.at(-1)?.[0]).toEqual({ animations: false });
  expect(i18n.language).toBe("ru");
  await act(async () => changed!({ language: "en", animations: true }));
  expect(vi.mocked(BoardWindow).mock.calls.at(-1)?.[0]).toEqual({ animations: true });
  expect(i18n.language).toBe("en");
});

test("the board window asks only for what its capability allows", async () => {
  window.location.hash = "#/board";
  render(<App />);
  await screen.findByRole("main");
  await act(async () => {});
  expect(api.getBoardSettings).toHaveBeenCalled();
  expect(api.getSettings).not.toHaveBeenCalled();
  expect(api.tournamentOpen).not.toHaveBeenCalled();
  expect(api.appVersion).not.toHaveBeenCalled();
  expect(api.onOperatorView).not.toHaveBeenCalled();
  expect(api.onMatPanic).not.toHaveBeenCalled();
  expect(api.onMatUnavailable).not.toHaveBeenCalled();
});

test("with no tournament open the start screen starts the training one", async () => {
  render(<App />);
  const start = await screen.findByRole("button", { name: START });
  expect(screen.queryByRole("button", { name: "Start again" })).toBeNull();
  await userEvent.click(start);
  expect(api.startTrainingTournament).toHaveBeenCalledWith(false);
  expect(screen.queryByRole("button", { name: START })).toBeNull();
});

test("a training tournament on file can start again", async () => {
  vi.mocked(api.tournamentOpen).mockResolvedValue({ ...closed, trainingExists: true });
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "Start again" }));
  expect(api.startTrainingTournament).toHaveBeenCalledWith(true);
});

test("a failed start says why in words, not the shell's text", async () => {
  vi.mocked(api.startTrainingTournament).mockRejectedValue({
    kind: "TrainingFailed",
    message: "disk full",
  });
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: START }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("could not be prepared");
  expect(alert).not.toHaveTextContent("disk full");
  expect(screen.getByRole("button", { name: START })).toBeInTheDocument();
});

test("an unknown refusal has general words", async () => {
  vi.mocked(api.startTrainingTournament).mockRejectedValue("bridge down");
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: START }));
  expect(await screen.findByRole("alert")).toHaveTextContent("That did not work");
});

test("a last tournament that is held by another program is said on the start screen", async () => {
  vi.mocked(api.tournamentOpen).mockResolvedValue({
    ...closed,
    notice: { kind: "LastTournamentLocked", path: "C:/cup.champ" },
  });
  render(<App />);
  expect(await screen.findByRole("status")).toHaveTextContent(
    "Another program holds the last tournament's file: C:/cup.champ",
  );
  expect(screen.getByRole("button", { name: START })).toBeInTheDocument();
});

test("a slow startup's notice arrives when the startup is done", async () => {
  render(<App />);
  await screen.findByRole("button", { name: START });
  expect(screen.queryByRole("status")).toBeNull();
  vi.mocked(api.tournamentOpen).mockResolvedValue({
    ...closed,
    notice: { kind: "LastTournamentUnreadable", path: "C:/cup.champ" },
  });
  await act(async () => handlers.status!());
  expect(await screen.findByRole("status")).toHaveTextContent("cannot be read: C:/cup.champ");
});

test("a missing last tournament is said on the start screen", async () => {
  vi.mocked(api.tournamentOpen).mockResolvedValue({
    ...closed,
    notice: { kind: "LastTournamentMissing", path: "C:/cup.champ" },
  });
  render(<App />);
  expect(await screen.findByRole("status")).toHaveTextContent("is not found: C:/cup.champ");
});

test("an open tournament shows no start screen", async () => {
  vi.mocked(api.tournamentOpen).mockResolvedValue({ ...closed, open: true });
  render(<App />);
  await screen.findByRole("main");
  await act(async () => {});
  expect(screen.queryByRole("button", { name: START })).toBeNull();
});

test("the home page is reachable from an open mat without closing it", async () => {
  vi.mocked(api.tournamentOpen).mockResolvedValue({ ...closed, open: true });
  const user = userEvent.setup();
  render(<App />);
  await user.click(await screen.findByRole("link", { name: "Home" }));
  expect(await screen.findByRole("main")).toHaveAttribute("data-route", "home");
  await user.click(screen.getByRole("link", { name: "Back to the mat" }));
  expect(await screen.findByTestId("operator-screen")).toBeInTheDocument();
  expect(api.startTrainingTournament).not.toHaveBeenCalled();
});

test("the mat's first view leaves the start screen", async () => {
  render(<App />);
  await screen.findByRole("button", { name: START });
  act(() => handlers.operator!());
  expect(screen.queryByRole("button", { name: START })).toBeNull();
});

test("the mat's fault and its unavailability reach the operator in words", async () => {
  vi.mocked(api.tournamentOpen).mockResolvedValue({ ...closed, open: true });
  render(<App />);
  await screen.findByRole("main");
  await act(async () => {});
  act(() => handlers.unavailable!({ kind: "Store" }));
  expect(screen.getByRole("alert")).toHaveTextContent("The tournament file does not open");
  act(() => handlers.unavailable!({ kind: "NoSuchKind" }));
  expect(screen.getByRole("alert")).toHaveTextContent("The mat cannot be opened");
  // The mat is back: its view arrives and the notice goes.
  act(() => handlers.operator!());
  expect(screen.queryByRole("alert")).toBeNull();
  act(() => handlers.panic!());
  expect(screen.getByRole("alert")).toHaveTextContent("opened again");
  await userEvent.click(screen.getByRole("button", { name: "OK" }));
  expect(screen.queryByRole("alert")).toBeNull();
});

test("startup shows progress while settings are loading instead of a blank window", async () => {
  let resolveSettings!: (settings: api.Settings) => void;
  vi.mocked(api.getSettings).mockReturnValue(new Promise((resolve) => { resolveSettings = resolve; }));
  render(<App />);
  expect(screen.getByRole("progressbar", { name: "ChampTKD" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: START })).toBeNull();
  await act(async () => resolveSettings(settings));
  expect(await screen.findByRole("link", { name: "Open secretariat" })).toHaveAttribute("href", "#/secretary");
  expect(screen.getByRole("link", { name: "Check equipment" })).toHaveAttribute("href", "#/equipment");
  expect(screen.queryByRole("progressbar")).toBeNull();
});

test("training cannot be started twice while it is opening", async () => {
  let finish!: () => void;
  vi.mocked(api.startTrainingTournament).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
  render(<App />);
  const start = await screen.findByRole("button", { name: START });
  await userEvent.click(start);
  expect(start).toBeDisabled();
  expect(screen.getByRole("status")).toHaveTextContent("Opening the training tournament");
  await userEvent.click(start);
  expect(api.startTrainingTournament).toHaveBeenCalledTimes(1);
  await act(async () => finish());
  expect(screen.queryByRole("button", { name: START })).toBeNull();
});
