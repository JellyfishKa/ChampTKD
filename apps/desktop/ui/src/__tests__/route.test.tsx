import { render, screen } from "@testing-library/react";
import App from "../App";
import * as api from "../api";
import { routeOf } from "../lib/route";

vi.mock("../api");

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.getSettings).mockResolvedValue({ schema: 1, language: "en" });
  vi.mocked(api.appVersion).mockResolvedValue("0.1.0");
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
  expect(await screen.findByRole("main")).toHaveAttribute("data-route", "board");
  window.location.hash = "#/equipment";
  window.dispatchEvent(new HashChangeEvent("hashchange"));
  expect(await screen.findByText("Equipment check")).toBeInTheDocument();
});
