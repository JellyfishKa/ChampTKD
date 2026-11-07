import { act, renderHook } from "@testing-library/react";
import * as api from "../api";
import { useBoardView, useOperatorView } from "../lib/useView";
import type { BoardView, OperatorView } from "../lib/view";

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
  expect(result.current).toBeNull();

  // An event arrives while the fetch is in flight, then the older fetch answers.
  act(() => emit(waiting("event")));
  await act(async () => fetch.resolve(waiting("fetched")));
  expect(result.current).toEqual(waiting("event"));
});

test("the fetched view is shown when no event came", async () => {
  vi.mocked(api.getBoardView).mockResolvedValue(waiting("fetched"));
  const { result } = renderHook(() => useBoardView());
  await act(async () => {});
  expect(result.current).toEqual(waiting("fetched"));
  act(() => emit(waiting("event")));
  expect(result.current).toEqual(waiting("event"));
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
  const view = { canUndo: false } as OperatorView;
  vi.mocked(api.onOperatorView).mockResolvedValue(stop);
  vi.mocked(api.getOperatorView).mockResolvedValue(view);
  const { result } = renderHook(() => useOperatorView());
  await act(async () => {});
  expect(result.current).toBe(view);
});
