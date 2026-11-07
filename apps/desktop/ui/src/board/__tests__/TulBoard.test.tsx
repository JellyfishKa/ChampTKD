import { render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";
import { TulBoard, type TulView } from "../TulBoard";
import tulJson from "../../fixtures/board-tul.json";
import resultJson from "../../fixtures/board-tul-result.json";
import tieBreakJson from "../../fixtures/board-tul-tie-break.json";
import teamJson from "../../fixtures/board-team-tul.json";

const tul = tulJson as unknown as TulView;
const result = resultJson as unknown as TulView;
const tieBreak = tieBreakJson as unknown as TulView;
const team = teamJson as unknown as TulView;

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

function stageLine(container: HTMLElement): string {
  return container.querySelector("[data-stage]")?.textContent ?? "";
}

test("tul_shows_five_judges_in_tenths", () => {
  const { container, rerender } = render(<TulBoard view={tul} />);
  // Spectators: blue on the left, so blue comes first in the DOM.
  const sides = [...container.querySelectorAll("[data-side]")].map((s) => s.getAttribute("data-side"));
  expect(sides.indexOf("blue")).toBeLessThan(sides.indexOf("red"));
  expect(cells(container, "blue")).toEqual(["9.9", "9.9", "9.8", "9.7", "9.6"]);
  expect(cells(container, "red")).toEqual(["9.7", "9.8", "9.6", "9.9", "9.5"]);
  expect(total(container, "blue")).toBe("48.9");
  expect(total(container, "red")).toBe("48.5");
  expect(screen.getByText("Выдумкин Арсений")).toBeInTheDocument();
  expect(screen.getByText("Северная обл.")).toBeInTheDocument();

  const fresh: TulView = {
    ...tul,
    red: { ...tul.red, cells: [100, 100, 100, 100, 100], total: 500 },
  };
  rerender(<TulBoard view={fresh} />);
  expect(cells(container, "red")).toEqual(["10.0", "10.0", "10.0", "10.0", "10.0"]);
  expect(total(container, "red")).toBe("50.0");
});

test("two_tuls_show_the_sum", () => {
  const { container } = render(<TulBoard view={result} />);
  expect(stageLine(container)).toContain("СУММА ДВУХ ТУЛЕЙ");
  expect(cells(container, "blue")).toEqual(["19.7", "19.7", "19.5", "19.6", "19.3"]);
  expect(cells(container, "red")).toEqual(["19.3", "19.5", "19.4", "19.4", "19.4"]);
  expect(total(container, "blue")).toBe("97.8");
  expect(total(container, "red")).toBe("97.0");
  // The judges' votes, blue : draw : red as the spectators see the sides.
  const votes = [...container.querySelectorAll("[data-votes] [data-vote]")].map((v) => [
    v.getAttribute("data-vote"),
    v.textContent,
  ]);
  expect(votes).toEqual([
    ["blue", "4"],
    ["draw", "0"],
    ["red", "1"],
  ]);
  expect(container.querySelector('[data-side="blue"]')).toHaveAttribute("data-winner", "true");
  expect(container.querySelector('[data-side="red"]')).not.toHaveAttribute("data-winner");
});

test("tie_break_tul_counts_alone", () => {
  const { container, rerender } = render(<TulBoard view={tieBreak} />);
  expect(stageLine(container)).toContain("ДОПОЛНИТЕЛЬНЫЙ ТУЛЬ");
  expect(stageLine(container)).not.toContain("1-Й ТУЛЬ");
  expect(total(container, "red")).toBe("48.4");
  expect(total(container, "blue")).toBe("50.0");

  // On a two-tul setup the box may run a second stage inside the tie-break: still one tul.
  rerender(<TulBoard view={{ ...tieBreak, stage: { ...tieBreak.stage, stage: "secondTul" } }} />);
  expect(stageLine(container)).toContain("ДОПОЛНИТЕЛЬНЫЙ ТУЛЬ");
  expect(stageLine(container)).not.toContain("2-Й ТУЛЬ");

  rerender(
    <TulBoard
      view={{
        ...tieBreak,
        stage: { ...tieBreak.stage, stage: "result", tuls: 2 },
        votes: { red: 0, draw: 0, blue: 5 },
        winner: "Blue",
      }}
    />,
  );
  expect(stageLine(container)).toContain("ИТОГ ДОПОЛНИТЕЛЬНОГО ТУЛЯ");
  expect(stageLine(container)).not.toContain("СУММА ДВУХ ТУЛЕЙ");
  expect(total(container, "red")).toBe("48.4");

  // A third attempt carries its number.
  rerender(<TulBoard view={{ ...tieBreak, stage: { ...tieBreak.stage, attempt: 3 } }} />);
  expect(stageLine(container)).toContain("ДОПОЛНИТЕЛЬНЫЙ ТУЛЬ 2");
});

test("tul_stage_is_shown_in_words", () => {
  const { container, rerender } = render(<TulBoard view={tul} />);
  expect(stageLine(container)).toBe("1-Й ТУЛЬ");
  expect(screen.getByText("До-сан")).toBeInTheDocument();

  const at = (stage: TulView["stage"]["stage"], tuls: number): TulView => ({
    ...tul,
    stage: { ...tul.stage, stage, tuls },
  });
  rerender(<TulBoard view={at("secondTul", 2)} />);
  expect(stageLine(container)).toBe("2-Й ТУЛЬ");
  rerender(<TulBoard view={at("ready", 2)} />);
  expect(stageLine(container)).toBe("ПОДГОТОВКА");
  rerender(<TulBoard view={at("firstTul", 1)} />);
  expect(stageLine(container)).toBe("ТУЛЬ");
  rerender(<TulBoard view={at("result", 1)} />);
  expect(stageLine(container)).toBe("ИТОГ");
});

test("team_tul_shows_the_round", () => {
  const { container } = render(<TulBoard view={team} />);
  expect(screen.getByText("Северные ветры")).toBeInTheDocument();
  expect(screen.getByText("Южные огни")).toBeInTheDocument();
  expect(stageLine(container)).toBe("ТУЛЬ");
  expect(screen.getByText("Финал")).toBeInTheDocument();
  expect(screen.getByText("До Янг № 3")).toBeInTheDocument();
  expect(screen.getByText("Мужчины, 14-15 лет")).toBeInTheDocument();
  expect(total(container, "blue")).toBe("48.3");
});

test("the position line names the round and the bout, not the bout number", () => {
  const view: TulView = {
    ...tul,
    header: { ...tul.header, position: { stage: { kind: "semifinal" }, index: 1, count: 2 } },
  };
  const { rerender } = render(<TulBoard view={view} />);
  expect(screen.getByText("Полуфинал")).toBeInTheDocument();
  expect(screen.getByText("бой 1 из 2")).toBeInTheDocument();
  rerender(
    <TulBoard
      view={{
        ...tul,
        header: { ...tul.header, position: { stage: { kind: "fraction", denominator: 8 }, index: 3, count: 8 } },
      }}
    />,
  );
  expect(screen.getByText("1/8 финала")).toBeInTheDocument();
  expect(screen.getByText("бой 3 из 8")).toBeInTheDocument();
});

test("the first tie-break attempt carries no number, and ready names no tul", () => {
  // The fixture is attempt 2, the first tie-break.
  expect(tieBreak.stage.attempt).toBe(2);
  const { container, rerender } = render(<TulBoard view={tieBreak} />);
  expect(stageLine(container)).toBe("ДОПОЛНИТЕЛЬНЫЙ ТУЛЬ");
  // Between performances the view's attempt is the one already run: no tul is named yet.
  rerender(<TulBoard view={{ ...tieBreak, stage: { ...tieBreak.stage, stage: "ready" } }} />);
  expect(stageLine(container)).toBe("ПОДГОТОВКА");
});
