import { getTournamentBanner } from "../../api";
import { followMatBanner, validBanner } from "../tournamentBanner";

vi.mock("../../api");

test("mat loads, survives a lost connection, updates and removes the tournament banner", async () => {
  vi.useFakeTimers();
  const key = "champtkd.tournamentBanner";
  const date = "22.11.2026";
  const first = "data:image/png;base64,AAAA";
  const second = "data:image/jpeg;base64,BBBB";
  vi.mocked(getTournamentBanner)
    .mockResolvedValueOnce({ revision: "1", date, dataUrl: first })
    .mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValueOnce({ revision: "2", date, dataUrl: second })
    .mockResolvedValueOnce({ revision: "3", date, dataUrl: null });
  const stop = followMatBanner();
  try {
    await vi.advanceTimersByTimeAsync(0);
    expect(localStorage.getItem(key)).toBe(first);
    expect(localStorage.getItem("champtkd.tournamentDate")).toBe(date);
    await vi.advanceTimersByTimeAsync(2500);
    expect(localStorage.getItem(key)).toBe(first);
    await vi.advanceTimersByTimeAsync(2500);
    expect(getTournamentBanner).toHaveBeenLastCalledWith(false, "1");
    expect(localStorage.getItem(key)).toBe(second);
    await vi.advanceTimersByTimeAsync(2500);
    expect(getTournamentBanner).toHaveBeenLastCalledWith(false, "2");
    expect(localStorage.getItem(key)).toBeNull();
    stop();
    await vi.advanceTimersByTimeAsync(5000);
    expect(getTournamentBanner).toHaveBeenCalledTimes(4);
  } finally {
    stop();
    vi.useRealTimers();
    localStorage.clear();
  }
});

test("does not accept external images or svg as a banner", () => {
  expect(validBanner("https://example.org/a.jpg")).toBe(false);
  expect(validBanner("data:image/svg+xml;base64,AAAA")).toBe(false);
});
