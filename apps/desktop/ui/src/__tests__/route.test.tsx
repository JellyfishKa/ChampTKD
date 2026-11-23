import { render, screen } from "@testing-library/react";
import App from "../App";
import * as api from "../api";
import { routeOf } from "../lib/route";

vi.mock("../api");

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.getSettings).mockResolvedValue({ schema: 1, language: "en" } as api.Settings);
  vi.mocked(api.getBoardSettings).mockResolvedValue({ language: "en", animations: true });
  vi.mocked(api.appVersion).mockResolvedValue("0.1.0");
  vi.mocked(api.tournamentOpen).mockResolvedValue({ open: true, notice: null, trainingExists: false });
  vi.mocked(api.onLanBracketSync).mockResolvedValue(() => {});
  vi.mocked(api.onMatPanic).mockResolvedValue(() => {});
  vi.mocked(api.onTournamentStatus).mockResolvedValue(() => {});
  vi.mocked(api.onMatUnavailable).mockResolvedValue(() => {});
  vi.mocked(api.onOperatorView).mockResolvedValue(() => {});
  vi.mocked(api.onBoardView).mockResolvedValue(() => {});
  vi.mocked(api.onBoardSettings).mockResolvedValue(() => {});
  vi.mocked(api.getBoardView).mockReturnValue(new Promise(() => {}));
  vi.mocked(api.getEquipmentStatus).mockReturnValue(new Promise(() => {}));
  vi.mocked(api.finishEquipmentCheck).mockResolvedValue(undefined);
});

afterEach(() => {
  window.location.hash = "";
});

test("unknown_hash_opens_the_operator", async () => {
  window.location.hash = "#/no-such-screen";
  render(<App />);
  expect(await screen.findByRole("main")).toHaveAttribute("data-route", "operator");
  expect(routeOf("#/no-such-screen")).toBe("operator");
  expect(routeOf("")).toBe("operator");
});

test("the board and equipment hashes open their own screens", async () => {
  window.location.hash = "#/board";
  render(<App />);
  expect(await screen.findByRole("main", {}, { timeout: 5_000 })).toHaveAttribute("data-route", "board");
  window.location.hash = "#/equipment";
  window.dispatchEvent(new HashChangeEvent("hashchange"));
  expect(await screen.findByText("Equipment check", {}, { timeout: 5_000 })).toBeInTheDocument();
});
