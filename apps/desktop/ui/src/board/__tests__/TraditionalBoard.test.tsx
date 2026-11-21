import { render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { TraditionalBoard, type TraditionalView } from "../TraditionalBoard";
import runningJson from "../../fixtures/board-traditional.json";
import endedJson from "../../fixtures/board-traditional-ended.json";

const running = runningJson as unknown as TraditionalView;
const ended = endedJson as unknown as TraditionalView;

beforeAll(async () => {
  await initI18n("ru");
});

function cells(container: HTMLElement, side: "blue" | "red"): string[] {
  return [...container.querySelectorAll(`[data-side="${side}"] [data-cell]`)].map(
    (c) => c.textContent ?? "",
  );
}

function total(container: HTMLElement, side: "blue" | "red"): string {
  return container.querySelector(`[data-side="${side}"] [data-total]`)?.textContent ?? "";
}

function time(container: HTMLElement): string {
  return container.querySelector("[data-time]")?.textContent ?? "";
}

test("traditional_runs_up_to_0_75", () => {
  const { container, rerender } = render(<TraditionalBoard view={running} />);
  expect(time(container)).toBe("0:64");
  expect(cells(container, "red")).toEqual(["9.5", "9.6", "9.4", "9.7", "9.5"]);
  expect(cells(container, "blue")).toEqual(["10.0", "10.0", "10.0", "10.0", "10.0"]);
  // The device counts the seconds past 59: the face is shown as it comes, never as 1:15.
  rerender(<TraditionalBoard view={{ ...running, time: "0:75" }} />);
  expect(time(container)).toBe("0:75");
});

test("one_side_out_of_time_shows_zero", () => {
  const { container, rerender } = render(<TraditionalBoard view={ended} />);
  expect(cells(container, "blue")).toEqual(["0.0", "0.0", "0.0", "0.0", "0.0"]);
  expect(total(container, "blue")).toBe("0.0");
  expect(total(container, "red")).toBe("47.7");
  expect(container.querySelector("[data-winner]")).toBeNull();
  expect(screen.queryByText("НИЧЬЯ")).not.toBeInTheDocument();
  rerender(<TraditionalBoard view={{ ...ended, winner: "Red", winnerHidden: false }} />);
  expect(container.querySelector('[data-side="red"]')).toHaveAttribute("data-winner", "true");
  expect(container.querySelector('[data-side="blue"]')).not.toHaveAttribute("data-winner");
  expect(screen.queryByText("НИЧЬЯ")).not.toBeInTheDocument();
});

test("both_out_is_a_tie", () => {
  const zero = { ...ended.red, cells: [0, 0, 0, 0, 0], total: 0 };
  const view: TraditionalView = { ...ended, red: zero, winner: null, winnerHidden: false };
  const { container } = render(<TraditionalBoard view={view} />);
  expect(total(container, "red")).toBe("0.0");
  expect(total(container, "blue")).toBe("0.0");
  expect(screen.getByText("НИЧЬЯ")).toBeInTheDocument();
  expect(screen.getByText("ВЫСТУПАЮТ ЗАНОВО")).toBeInTheDocument();
  expect(container.querySelector("[data-winner]")).toBeNull();
});

test("no tie is shown while the pair still performs", () => {
  render(<TraditionalBoard view={{ ...running, stage: "ready" }} />);
  expect(screen.queryByText("НИЧЬЯ")).not.toBeInTheDocument();
  expect(screen.getByText("ПОДГОТОВКА")).toBeInTheDocument();
});
