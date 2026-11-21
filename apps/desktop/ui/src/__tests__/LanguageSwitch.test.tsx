import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "../App";
import * as api from "../api";

vi.mock("../api");

const getSettings = vi.mocked(api.getSettings);
const setLanguage = vi.mocked(api.setLanguage);
const appVersion = vi.mocked(api.appVersion);
const logUiError = vi.mocked(api.logUiError);

beforeEach(() => {
  vi.resetAllMocks();
  appVersion.mockResolvedValue("0.1.0");
  // Language persistence is tested on the startup screen, independent of lazy mat loading.
  vi.mocked(api.tournamentOpen).mockResolvedValue({ open: false, notice: null, trainingExists: false });
  vi.mocked(api.onLanBracketSync).mockResolvedValue(() => {});
  vi.mocked(api.onMatPanic).mockResolvedValue(() => {});
  vi.mocked(api.onTournamentStatus).mockResolvedValue(() => {});
  vi.mocked(api.onMatUnavailable).mockResolvedValue(() => {});
  vi.mocked(api.onOperatorView).mockResolvedValue(() => {});
});

test("starts in Russian and switches to English, persisting the choice", async () => {
  getSettings.mockResolvedValue({ schema: 1, language: "ru" } as api.Settings);
  setLanguage.mockResolvedValue({ schema: 1, language: "en" } as api.Settings);
  render(<App />);
  expect(await screen.findByText("Язык")).toBeInTheDocument();
  expect(await screen.findByText("Версия 0.1.0")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "English" }));
  expect(setLanguage).toHaveBeenCalledWith("en");
  expect(await screen.findByText("Language")).toBeInTheDocument();
  expect(screen.getByText("Version 0.1.0")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "English" })).toHaveAttribute("aria-pressed", "true");
});

test("if saving fails the UI stays in the previous language", async () => {
  getSettings.mockResolvedValue({ schema: 1, language: "ru" } as api.Settings);
  const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
  setLanguage.mockRejectedValue("disk full");
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "English" }));
  expect(await screen.findByText("Язык")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "English" })).toHaveAttribute("aria-pressed", "false");
  expect(errorSpy).toHaveBeenCalled();
  expect(logUiError).toHaveBeenCalledWith(expect.stringContaining("disk full"));
  errorSpy.mockRestore();
});
