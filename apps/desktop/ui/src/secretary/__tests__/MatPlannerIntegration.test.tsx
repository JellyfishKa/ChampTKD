import { fireEvent, render, screen } from "@testing-library/react";
import * as api from "../../api";
import { initI18n } from "../../i18n";
import SecretaryScreen from "../SecretaryScreen";

vi.mock("../../api");

const preview: api.SecretarySummary = {
  athleteCount: 8, clubCount: 2, divisionCount: 2, boutCount: 6,
  divisions: [
    { id: "1", name: "Group A", athleteCount: 4, boutCount: 3, mat: 1 },
    { id: "2", name: "Group B", athleteCount: 4, boutCount: 3, mat: 1 },
  ],
};

beforeEach(async () => {
  window.localStorage.clear();
  window.sessionStorage.clear();
  vi.resetAllMocks();
  await initI18n("en");
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue(null);
  vi.mocked(api.previewSecretaryTournament).mockResolvedValue(preview);
  vi.mocked(api.prepareSecretaryTournament).mockResolvedValue(preview);
  vi.mocked(api.registeredSecretaryWorkbooks).mockResolvedValue([]);
});

test("the desk carries new mats from group preview to the day plan and passes assignments into the draw", async () => {
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Load sample entries" }));
  fireEvent.click(screen.getByRole("button", { name: "Create groups" }));
  fireEvent.click(await screen.findByRole("button", { name: "Create mat 2" }));
  fireEvent.click(screen.getByRole("button", { name: "Mats and day plan" }));
  expect(screen.getByRole("button", { name: "Create mat 3" })).toBeVisible();
  fireEvent.click(screen.getByRole("checkbox", { name: /Group B.*Mat/ }));
  fireEvent.click(screen.getByRole("button", { name: "Assign to mat 2 · 1" }));
  expect(screen.getByRole("spinbutton", { name: "Mat for Group A" })).toHaveValue(1);
  expect(screen.getByRole("spinbutton", { name: "Mat for Group B" })).toHaveValue(2);
  fireEvent.click(screen.getByRole("button", { name: "Draw brackets and save" }));
  expect(api.prepareSecretaryTournament).toHaveBeenCalledWith(expect.objectContaining({ matByDivision: { "2": 2 } }));
  await screen.findByText("Tournament saved. Brackets are ready.");
});

test("bulk assignment cannot bypass the network transfer dialog", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "" }, preview: { ...preview, pairedMats: true },
  });
  render(<SecretaryScreen onOpened={vi.fn()} />);
  expect(await screen.findByRole("button", { name: "Move Group A from mat 1" })).toBeEnabled();
  expect(screen.queryByRole("region", { name: "Mat assignments" })).toBeNull();
});

test("the desk removes an existing banner on the tournament server", async () => {
  vi.mocked(api.loadSecretaryTournament).mockResolvedValue({
    input: { name: "Saved", signups: "", date: { day: 22, month: 11, year: 2026 } }, preview,
  });
  vi.mocked(api.getTournamentBanner).mockResolvedValue({
    revision: "1", dataUrl: "data:image/png;base64,AAAA", date: "22.11.2026",
  });
  vi.mocked(api.setTournamentBanner).mockResolvedValue(undefined);
  render(<SecretaryScreen onOpened={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Settings and tools" }));
  fireEvent.click(await screen.findByRole("button", { name: "Remove banner" }));
  await screen.findByText("Banner removed (title and date will be shown).");
  expect(api.setTournamentBanner).toHaveBeenCalledExactlyOnceWith(null, "22.11.2026");
});
