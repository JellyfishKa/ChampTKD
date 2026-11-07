import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "../App";
import * as api from "../api";
import { BoardWindow } from "../board/Board";

vi.mock("../api");
vi.mock("../board/Board", () => ({
  BoardWindow: vi.fn(() => <main data-route="board" />),
}));

const settings: api.Settings = {
  schema: 2,
  language: "en",
  board_monitor: null,
  animations: true,
  device: "Auto",
  last_tournament: null,
};
const handlers: Record<string, (payload: string) => void> = {};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.getSettings).mockResolvedValue(settings);
  vi.mocked(api.appVersion).mockResolvedValue("0.1.0");
  vi.mocked(api.tournamentOpen).mockResolvedValue(false);
  vi.mocked(api.startTrainingTournament).mockResolvedValue();
  vi.mocked(api.onMatPanic).mockImplementation(async (h) => {
    handlers.panic = h;
    return () => {};
  });
  vi.mocked(api.onMatUnavailable).mockImplementation(async (h) => {
    handlers.unavailable = h;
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
  vi.mocked(api.getSettings).mockResolvedValue({ ...settings, animations: false });
  window.location.hash = "#/board";
  render(<App />);
  expect(await screen.findByRole("main")).toHaveAttribute("data-route", "board");
  expect(vi.mocked(BoardWindow).mock.calls.at(-1)?.[0]).toEqual({ animations: false });
});

test("with no tournament open the start screen starts a training one", async () => {
  render(<App />);
  const start = await screen.findByRole("button", { name: "Start a training tournament" });
  vi.mocked(api.tournamentOpen).mockResolvedValue(true);
  await userEvent.click(start);
  expect(api.startTrainingTournament).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("button", { name: "Start a training tournament" })).toBeNull();
});

test("a failed start says why and stays on the start screen", async () => {
  vi.mocked(api.startTrainingTournament).mockRejectedValue("disk full");
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "Start a training tournament" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("disk full");
  expect(screen.getByRole("button", { name: "Start a training tournament" })).toBeInTheDocument();
});

test("an open tournament shows no start screen", async () => {
  vi.mocked(api.tournamentOpen).mockResolvedValue(true);
  render(<App />);
  await screen.findByRole("main");
  await act(async () => {});
  expect(screen.queryByRole("button", { name: "Start a training tournament" })).toBeNull();
});

test("the mat's first view leaves the start screen", async () => {
  render(<App />);
  await screen.findByRole("button", { name: "Start a training tournament" });
  act(() => handlers.operator(""));
  expect(screen.queryByRole("button", { name: "Start a training tournament" })).toBeNull();
});

test("the mat's fault and its unavailability reach the operator", async () => {
  vi.mocked(api.tournamentOpen).mockResolvedValue(true);
  render(<App />);
  await screen.findByRole("main");
  await act(async () => {});
  act(() => handlers.unavailable("the file is locked"));
  expect(screen.getByRole("alert")).toHaveTextContent("the file is locked");
  // The mat is back: its view arrives and the notice goes.
  act(() => handlers.operator(""));
  expect(screen.queryByRole("alert")).toBeNull();
  act(() => handlers.panic("index out of bounds"));
  expect(screen.getByRole("alert")).toHaveTextContent("opened again");
  await userEvent.click(screen.getByRole("button", { name: "OK" }));
  expect(screen.queryByRole("alert")).toBeNull();
});
