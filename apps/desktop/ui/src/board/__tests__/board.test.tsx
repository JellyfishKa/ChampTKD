import { act, cleanup, render, screen, within } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { BoardView } from "../../lib/view";
import Board from "../Board";
import { WinnerDisplayContext } from "../BoardParts";
import sparringJson from "../../fixtures/board-sparring.json";
import pausedJson from "../../fixtures/board-sparring-paused.json";
import winnerJson from "../../fixtures/board-sparring-winner.json";
import teamJson from "../../fixtures/board-team-sparring.json";
import waitingJson from "../../fixtures/board-waiting.json";
import waitingEmptyJson from "../../fixtures/board-waiting-empty.json";
import tulJson from "../../fixtures/board-tul.json";
import tulResultJson from "../../fixtures/board-tul-result.json";
import traditionalJson from "../../fixtures/board-traditional.json";
import traditionalEndedJson from "../../fixtures/board-traditional-ended.json";
import leadersJson from "../../fixtures/board-leaders.json";

const sparring = sparringJson as unknown as BoardView;
const paused = pausedJson as unknown as BoardView;
const winner = winnerJson as unknown as BoardView;
const team = teamJson as unknown as BoardView;
const waiting = waitingJson as unknown as BoardView;
const waitingEmpty = waitingEmptyJson as unknown as BoardView;
const tul = tulJson as unknown as BoardView;
const tulResult = tulResultJson as unknown as BoardView;

test("the third red judge updates from 4.0 to 3.8 on the hall board", () => {
  if (tul.screen !== "tul") throw new Error("Expected a tul fixture");
  const frame = (third: number): BoardView => ({
    ...tul,
    red: { ...tul.red, cells: [60, 78, third, 66, 72] },
    blue: { ...tul.blue, cells: [64, 56, 66, 66, 48] },
  });
  const { container, rerender } = render(<Board view={frame(40)} />);
  const thirdRed = () => container.querySelectorAll('[data-side="red"] [data-cell]')[2];
  expect(thirdRed()).toHaveTextContent("4.0");
  rerender(<Board view={frame(38)} />);
  expect(thirdRed()).toHaveTextContent("3.8");
});
const traditional = traditionalJson as unknown as BoardView;
const traditionalEnded = traditionalEndedJson as unknown as Extract<BoardView, { screen: "traditional" }>;
const leaders = leadersJson as unknown as BoardView;

beforeAll(async () => {
  await initI18n("ru");
});

const before = (a: Node, b: Node) =>
  (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;

const motion = (root: HTMLElement) => root.querySelectorAll('[class*="motion-"]');

test("blue_is_left_red_is_right", () => {
  render(<Board view={sparring} />);
  const blue = screen.getByText("Примеров Глеб");
  const red = screen.getByText("Небывалов Илья");
  expect(before(blue, red)).toBe(true);
  // The columns of cells and totals too: blue first, red second.
  const [left, right] = screen.getAllByTestId("cells");
  expect(left).toHaveAttribute("data-side", "Blue");
  expect(right).toHaveAttribute("data-side", "Red");
  const [vLeft, , vRight] = within(screen.getByTestId("votes")).getAllByRole("cell");
  expect(vLeft).toHaveTextContent("1");
  expect(vRight).toHaveTextContent("2");
});

test("sparring_shows_four_judge_rows", () => {
  render(<Board view={sparring} />);
  const [blue, red] = screen.getAllByTestId("cells");
  expect(within(blue).getAllByRole("cell").map((c) => c.textContent)).toEqual(["2", "3", "2", "3"]);
  expect(within(red).getAllByRole("cell").map((c) => c.textContent)).toEqual(["3", "2", "4", "3"]);
  expect(screen.getByText("IV")).toBeInTheDocument();
  expect(screen.queryByText("V")).not.toBeInTheDocument();
});

test("paused_says_only_pause", () => {
  const { rerender } = render(<Board view={sparring} />);
  expect(screen.getByTestId("status")).toHaveTextContent("1-Й РАУНД");
  rerender(<Board view={paused} />);
  expect(screen.getByTestId("status").textContent).toBe("ПАУЗА");
  // The main time stays; no reason and no other timer.
  expect(screen.getByTestId("clock")).toHaveTextContent("1:12");
  const text = document.body.textContent ?? "";
  expect(text).not.toMatch(/врач|экипир|РАУНД/i);
  expect(text.match(/\d+:\d\d/g)).toEqual(["1:12"]);
});

test("position_line_has_no_bout_number", () => {
  render(<Board view={sparring} />);
  const header = screen.getByTestId("header");
  expect(within(header).getByText("Полуфинал")).toBeInTheDocument();
  expect(within(header).getByTestId("position").textContent).toBe("бой 1 из 2");
  expect(within(header).getByText("До Янг № 3")).toBeInTheDocument();
  expect(within(header).getByText("Мужчины, 14-15 лет")).toBeInTheDocument();
  // No discipline word and no running bout number.
  expect(header.textContent).not.toMatch(/спарринг|массоги|бой №/i);
});

test("winner_is_marked", () => {
  const { rerender } = render(<Board view={sparring} />);
  expect(screen.queryByTestId("winner")).not.toBeInTheDocument();
  rerender(<Board view={winner} />);
  const win = screen.getByTestId("winner");
  expect(win).toHaveAttribute("data-side", "Red");
  expect(within(win).getByText("ПОБЕДИЛ")).toBeInTheDocument();
  expect(within(win).getByText("Небывалов Илья")).toBeInTheDocument();
  expect(within(win).getByText("голоса судей 3 : 0")).toBeInTheDocument();
  // The header and the names stay above the winner.
  expect(screen.getByTestId("header")).toBeInTheDocument();
});

test("the winner remains visible until the mat hides it, including for old timed settings", () => {
  vi.useFakeTimers();
  try {
    const board = (view: BoardView) => <WinnerDisplayContext.Provider value={{ seconds: 5, showScore: false }}>
      <Board view={view} />
    </WinnerDisplayContext.Provider>;
    const { rerender } = render(board(winner));
    const overlay = within(screen.getByTestId("winner"));
    expect(overlay.getByText("Небывалов Илья")).toBeInTheDocument();
    expect(overlay.queryByText("голоса судей 3 : 0")).not.toBeInTheDocument();
    act(() => vi.advanceTimersByTime(60000));
    expect(screen.getByTestId("winner")).toBeInTheDocument();
    rerender(board(sparring));
    expect(screen.queryByTestId("winner")).not.toBeInTheDocument();
    expect(screen.getByTestId("header")).toBeInTheDocument();
  } finally {
    cleanup();
    vi.useRealTimers();
  }
});

test("team_shows_tally_and_differences", () => {
  render(<Board view={team} />);
  expect(screen.getByTestId("status")).toHaveTextContent("3-Й БОЙ");
  const [tBlue, , tRed] = within(screen.getByTestId("tally")).getAllByRole("cell");
  expect(tBlue).toHaveTextContent("2");
  expect(tRed).toHaveTextContent("4");
  // Fight 1: red led by 2 at judge I and by 1 at judge III; fight 2: blue by 1, 2, red by 1.
  const fights = screen.getAllByTestId("fight");
  expect(fights.map((f) => f.getAttribute("data-winner"))).toEqual(["Red", "Blue"]);
  const diffs = screen.getAllByTestId("difference");
  expect(diffs.map((d) => [d.textContent, d.getAttribute("data-lead")])).toEqual([
    // judge I: fight 1, fight 2
    ["2", "Red"], ["1", "Blue"],
    // judge II
    ["0", null], ["0", null],
    // judge III
    ["1", "Red"], ["2", "Blue"],
    // judge IV
    ["0", null], ["1", "Red"],
  ]);
});

test("team_shows_the_fights_score", () => {
  const { unmount } = render(<Board view={team} />);
  const match = screen.getByTestId("match");
  // A fight each: red won the first, blue the second. The hall sees blue on the left.
  const score = (node: HTMLElement) =>
    [...node.querySelectorAll("[data-side]")].map((e) => [e.getAttribute("data-side"), e.textContent]);
  expect(within(match).getByText("БОИ")).toBeInTheDocument();
  expect(score(match)).toEqual([
    ["Blue", "1"],
    ["Red", "1"],
  ]);
  // The judges' side of the mat reads red first, as its points do.
  unmount();
  render(<Board view={team} perspective="operator" />);
  expect(score(screen.getByTestId("match"))).toEqual([
    ["Red", "1"],
    ["Blue", "1"],
  ]);
});

test("waiting_shows_next_pair", () => {
  const { rerender } = render(<Board view={waiting} />);
  expect(screen.getByText("Кубок Вымышленного края")).toBeInTheDocument();
  expect(screen.getByText("СЛЕДУЮЩИЙ БОЙ")).toBeInTheDocument();
  const blue = screen.getByText("Примеров Глеб");
  const red = screen.getByText("Небывалов Илья");
  expect(before(blue, red)).toBe(true);
  expect(screen.getByText("Южный край")).toBeInTheDocument();
  expect(screen.getByTestId("position").textContent).toBe("бой 1 из 2");
  rerender(<Board view={waitingEmpty} />);
  expect(screen.getByText("Кубок Вымышленного края")).toBeInTheDocument();
  expect(screen.queryByText("СЛЕДУЮЩИЙ БОЙ")).not.toBeInTheDocument();
});

test("animations_off_adds_no_motion_class", () => {
  const nextBout = {
    ...sparring,
    header: { ...(sparring as { header: object }).header, position: { stage: { kind: "semifinal" }, index: 2, count: 2 } },
    time: "0:08",
  } as BoardView;
  const changedCell = {
    ...sparring,
    red: { ...(sparring as { red: object }).red, cells: [4, 2, 4, 3, null] },
  } as BoardView;

  // Off: a changed cell, the win, the next bout and the last seconds bring no motion.
  const off = render(<Board view={sparring} animations={false} />);
  for (const v of [changedCell, winner, nextBout]) {
    off.rerender(<Board view={v} animations={false} />);
    expect(motion(off.container)).toHaveLength(0);
  }
  off.unmount();

  // On: each of them does, and the first view does not.
  const on = render(<Board view={sparring} />);
  expect(motion(on.container)).toHaveLength(0);
  on.rerender(<Board view={changedCell} />);
  expect(on.container.querySelectorAll(".motion-bump")).toHaveLength(1);
  on.rerender(<Board view={winner} />);
  expect(on.container.querySelector(".motion-win")).not.toBeNull();
  on.rerender(<Board view={nextBout} />);
  expect(on.container.querySelector(".motion-next")).not.toBeNull();
  expect(on.container.querySelector(".motion-last")).not.toBeNull();
});

test("every screen is dispatched, none is blank", () => {
  for (const v of [waiting, sparring, team, tul, traditional, leaders]) {
    const { container, unmount } = render(<Board view={v} />);
    expect(container.textContent).not.toBe("");
    unmount();
  }
});

test("tul and traditional mark the win with motion only when animations are on", () => {
  const traditionalAnnounced = { ...traditionalEnded, winner: "Red" as const, winnerHidden: false };
  for (const [before, after] of [[tul, tulResult], [traditionalEnded, traditionalAnnounced]]) {
    expect((after as { winner: string | null }).winner).not.toBeNull();
    const off = render(<Board view={before} animations={false} />);
    off.rerender(<Board view={after} animations={false} />);
    expect(motion(off.container)).toHaveLength(0);
    off.unmount();
    const on = render(<Board view={before} />);
    expect(motion(on.container)).toHaveLength(0);
    expect(on.container.querySelector(".sb-tie")).toBeNull();
    on.rerender(<Board view={after} />);
    expect(on.container.querySelector(".motion-win")).not.toBeNull();
    on.unmount();
  }
});

/** The `data-side` values of the elements matching `selector`, in DOM order. */
const sidesOf = (root: HTMLElement, selector: string) =>
  [...root.querySelectorAll(selector)].map((e) => e.getAttribute("data-side"));

test("operator_perspective_puts_red_left", () => {
  // Sparring: names, cells and votes all mirrored.
  const duel = render(<Board view={sparring} perspective="operator" />);
  expect(before(screen.getByText("Небывалов Илья"), screen.getByText("Примеров Глеб"))).toBe(true);
  expect(sidesOf(duel.container, '[data-testid="cells"]')).toEqual(["Red", "Blue"]);
  const [vLeft, , vRight] = within(screen.getByTestId("votes")).getAllByRole("cell");
  expect(vLeft).toHaveTextContent("2");
  expect(vRight).toHaveTextContent("1");
  duel.unmount();

  // Team: the tally follows the sides.
  render(<Board view={team} perspective="operator" />);
  const [tLeft, , tRight] = within(screen.getByTestId("tally")).getAllByRole("cell");
  expect(tLeft).toHaveTextContent("4");
  expect(tRight).toHaveTextContent("2");
  cleanup();

  // Tul and traditional: the columns, and the tul's votes line.
  for (const v of [tulResult, traditional]) {
    const { container, unmount } = render(<Board view={v} perspective="operator" />);
    expect(sidesOf(container, ".sb-column[data-side]")).toEqual(["red", "blue"]);
    unmount();
  }
  const votes = render(<Board view={tulResult} perspective="operator" />);
  expect([...votes.container.querySelectorAll("[data-vote]")].map((e) => e.getAttribute("data-vote"))).toEqual([
    "red",
    "draw",
    "blue",
  ]);
  votes.unmount();

  // Waiting: the next pair, red first.
  render(<Board view={waiting} perspective="operator" />);
  expect(before(screen.getByText("Небывалов Илья"), screen.getByText("Примеров Глеб"))).toBe(true);
});

test("the_hall_keeps_blue_left_by_default", () => {
  for (const v of [tulResult, traditional]) {
    const { container, unmount } = render(<Board view={v} />);
    expect(sidesOf(container, ".sb-column[data-side]")).toEqual(["blue", "red"]);
    unmount();
  }
  const { container } = render(<Board view={tulResult} perspective="hall" />);
  expect([...container.querySelectorAll("[data-vote]")].map((e) => e.getAttribute("data-vote"))).toEqual([
    "blue",
    "draw",
    "red",
  ]);
});

test("the_operator_board_shows_names_without_header_or_clubs", () => {
  for (const v of [sparring, team, tulResult, traditional, waiting]) {
    const op = render(<Board view={v} perspective="operator" />);
    expect(op.queryByTestId("header")).toBeNull();
    expect(op.container.textContent).not.toMatch(/Южный край|Горный край|Северная обл\./);
    const red = (v as { red?: { name: string }; next?: { red: { name: string } } }).red ?? (v as { next: { red: { name: string } } }).next.red;
    expect(op.container.textContent).toContain(red.name);
    op.unmount();
    // The hall keeps both.
    const hall = render(<Board view={v} />);
    expect(hall.getAllByTestId("header").length).toBeGreaterThan(0);
    expect(hall.container.textContent).toMatch(/Южный край|Горный край|Северная обл\./);
    hall.unmount();
  }
});

test("operator sparring keeps full penalty labels and distinguishes null from zero, while tul uses unified winner banner", () => {
  if (sparring.screen !== "sparring") throw new Error("Expected sparring fixture");
  const partial: BoardView = {
    ...sparring,
    red: { ...sparring.red, cells: [0, 3, null, 2, null] },
    blue: { ...sparring.blue, cells: [1, 0, null, 2, null] },
  };
  const op = render(<Board view={partial} perspective="operator" />);
  expect(op.getByText("ЗАМЕЧАНИЯ")).toBeInTheDocument();
  expect(op.getByText("ПРЕДУПРЕЖДЕНИЯ")).toBeInTheDocument();
  const [redCol] = op.getAllByTestId("cells");
  expect(within(redCol).getAllByRole("cell").map((c) => c.textContent)).toEqual(["0", "3", "2"]);
  op.unmount();

  const tulWin = render(<Board view={tulResult} />);
  const banner = tulWin.getByTestId("winner");
  expect(banner).toHaveAttribute("data-side", "Blue");
  expect(banner).toHaveTextContent(/Победил|ПОБЕДИЛ/i);
  expect(banner).toHaveTextContent("4 : 1");
  tulWin.unmount();
});

test("waiting board renders upcoming category ticker when provided", () => {
  const { getByTestId } = render(
    <Board view={waitingEmpty} upcoming={{ category: "Туль · Юниорки 14-15 лет", remaining: 3 }} />,
  );
  expect(getByTestId("board-ticker")).toHaveTextContent("Туль · Юниорки 14-15 лет (через 3)");
});
