import { render, screen } from "@testing-library/react";
import App from "../App";
import * as api from "../api";
import * as i18nModule from "../i18n";

vi.mock("../api");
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
  vi.mocked(api.tournamentOpen).mockResolvedValue({ open: true, notice: null, trainingExists: false });
  vi.mocked(api.onMatPanic).mockResolvedValue(() => {});
  vi.mocked(api.onTournamentStatus).mockResolvedValue(() => {});
  vi.mocked(api.onMatUnavailable).mockResolvedValue(() => {});
  vi.mocked(api.onOperatorView).mockResolvedValue(() => {});
  vi.mocked(api.onBoardView).mockResolvedValue(() => {});
  vi.mocked(api.getBoardView).mockReturnValue(new Promise(() => {}));
});

test("if loading settings fails the app renders in Russian and logs the error", async () => {
  const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
  getSettings.mockRejectedValue("settings broken");
  render(<App />);
  expect(await screen.findByText("Язык")).toBeInTheDocument();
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
