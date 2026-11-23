import { act, renderHook } from "@testing-library/react";
import * as api from "../api";
import { BOARD_RESYNC_MS, FETCH_RETRY_DELAY_MS, useBoardView, useOperatorView } from "../lib/useView";
import type { BoardView, OperatorView } from "../lib/view";
import tulBoard from "../fixtures/board-tul.json";
import operatorRunning from "../fixtures/operator-running.json";

vi.mock("../api");

const waiting = (tournament: string): BoardView => ({ screen: "waiting", tournament, next: null });

function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

let emit: (v: BoardView) => void;
const stop = vi.fn();

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.onBoardView).mockImplementation(async (h) => {
    emit = h;
    return stop;
  });
});

test("board_view_after_reload_is_current", async () => {
  const fetch = deferred<BoardView>();
  vi.mocked(api.getBoardView).mockReturnValue(fetch.promise);
  const { result } = renderHook(() => useBoardView());
  await act(async () => {});
  expect(api.getBoardView).toHaveBeenCalled();
  expect(result.current.view).toBeNull();

  // An event arrives while the fetch is in flight, then the older fetch answers.
  act(() => emit(waiting("event")));
  await act(async () => fetch.resolve(waiting("fetched")));
  expect(result.current.view).toEqual(waiting("event"));
});

test("the fetched view is shown when no event came", async () => {
  vi.mocked(api.getBoardView).mockResolvedValue(waiting("fetched"));
  const { result } = renderHook(() => useBoardView());
  await act(async () => {});
  expect(result.current.view).toEqual(waiting("fetched"));
  act(() => emit(waiting("event")));
  expect(result.current.view).toEqual(waiting("event"));
});

test("it subscribes before it fetches", async () => {
  const order: string[] = [];
  vi.mocked(api.onBoardView).mockImplementation(async () => {
    order.push("listen");
    return stop;
  });
  vi.mocked(api.getBoardView).mockImplementation(async () => {
    order.push("fetch");
    return waiting("x");
  });
  renderHook(() => useBoardView());
  await act(async () => {});
  expect(order).toEqual(["listen", "fetch"]);
});

test("it stops listening on unmount, also when the subscription was slow", async () => {
  vi.mocked(api.getBoardView).mockResolvedValue(waiting("x"));
  const { unmount } = renderHook(() => useBoardView());
  await act(async () => {});
  unmount();
  expect(stop).toHaveBeenCalledTimes(1);

  const slow = deferred<() => void>();
  vi.mocked(api.onBoardView).mockReturnValue(slow.promise);
  const second = renderHook(() => useBoardView());
  second.unmount();
  await act(async () => slow.resolve(stop));
  expect(stop).toHaveBeenCalledTimes(2);
  expect(api.getBoardView).toHaveBeenCalledTimes(1);
});

test("the operator's view uses its own command and event", async () => {
  // A real view: the fixture is checked against the type in fixtures.test.ts.
  const view = operatorRunning as unknown as OperatorView;
  vi.mocked(api.onOperatorView).mockResolvedValue(stop);
  vi.mocked(api.getOperatorView).mockResolvedValue(view);
  const { result } = renderHook(() => useOperatorView());
  await act(async () => {});
  expect(result.current.view).toBe(view);
});

describe("a failed first fetch", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(console, "error").mockImplementation(() => {});
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  const settle = () => act(() => vi.advanceTimersByTimeAsync(FETCH_RETRY_DELAY_MS));

  test("is retried twice, then the error is exposed", async () => {
    vi.mocked(api.getBoardView).mockRejectedValue("down");
    const { result } = renderHook(() => useBoardView());
    await act(async () => {});
    expect(result.current.error).toBe(false);
    await settle();
    expect(result.current.error).toBe(false);
    await settle();
    expect(api.getBoardView).toHaveBeenCalledTimes(3);
    expect(result.current).toEqual({ view: null, error: true });
    expect(api.logUiError).toHaveBeenCalledWith(expect.stringContaining("down"));
    await settle();
    expect(api.getBoardView).toHaveBeenCalledTimes(3);
  });

  test("a retry that succeeds shows the view without an error", async () => {
    vi.mocked(api.getBoardView)
      .mockRejectedValueOnce("down")
      .mockResolvedValueOnce(waiting("second try"));
    const { result } = renderHook(() => useBoardView());
    await act(async () => {});
    await settle();
    expect(result.current).toEqual({ view: waiting("second try"), error: false });
  });

  test("an event during the retries ends them and clears the error", async () => {
    vi.mocked(api.getBoardView).mockRejectedValue("down");
    const { result } = renderHook(() => useBoardView());
    await act(async () => {});
    act(() => emit(waiting("event")));
    await settle();
    await settle();
    expect(api.getBoardView).toHaveBeenCalledTimes(1);
    expect(result.current).toEqual({ view: waiting("event"), error: false });
  });

  test("a failed subscription is an error too", async () => {
    vi.mocked(api.onBoardView).mockRejectedValue("no events");
    const { result } = renderHook(() => useBoardView());
    await act(async () => {});
    expect(result.current.error).toBe(true);
  });
});

test("the hall recovers an undelivered judge update without reloading", async () => {
  vi.useFakeTimers();
  try {
    const fixture = tulBoard as BoardView;
    if (fixture.screen !== "tul") throw new Error("tul fixture expected");
    const initial = { ...fixture, red: { ...fixture.red, cells: [40, ...fixture.red.cells.slice(1)] } };
    const corrected = { ...initial, red: { ...initial.red, cells: [38, ...initial.red.cells.slice(1)] } };
    vi.mocked(api.getBoardView).mockResolvedValueOnce(initial).mockResolvedValue(corrected);
    const { result, unmount } = renderHook(() => useBoardView());
    await act(async () => {});
    expect(result.current.view).toEqual(initial);
    await act(() => vi.advanceTimersByTimeAsync(BOARD_RESYNC_MS));
    expect(result.current.view).toEqual(corrected);
    unmount();
    await act(() => vi.advanceTimersByTimeAsync(BOARD_RESYNC_MS));
    expect(api.getBoardView).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
  }
});

test("a late board resync does not replace a more recent event", async () => {
  vi.useFakeTimers();
  try {
    const fetch = deferred<BoardView>();
    vi.mocked(api.getBoardView).mockResolvedValueOnce(waiting("initial")).mockReturnValue(fetch.promise);
    const { result } = renderHook(() => useBoardView());
    await act(async () => {});
    await act(() => vi.advanceTimersByTimeAsync(BOARD_RESYNC_MS));
    expect(api.getBoardView).toHaveBeenCalledTimes(2);
    act(() => emit(waiting("event")));
    await act(async () => fetch.resolve(waiting("older snapshot")));
    expect(result.current.view).toEqual(waiting("event"));
  } finally {
    vi.useRealTimers();
  }
});
