import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import JudgeApp from "../JudgeApp";

let es: FakeES[] = [];
class FakeES {
  static CLOSED = 2;
  readyState = 1;
  onopen: (() => void) | null = null;
  onmessage: ((ev: MessageEvent) => void) | null = null;
  onerror: (() => void) | null = null;
  constructor() {
    es.push(this);
  }
  addEventListener() {}
  close() {}
}

const side = (name: string) => ({ name, club: "A", cells: [0, 0, 20, 0, null], remarks: 0, warnings: 0, total: null });
const header = { mat: 2, category: "C", position: null };

function boardFor(kind: "sparring" | "tul" | "team" | "result" | "paused") {
  if (kind === "sparring" || kind === "paused") {
    return {
      screen: "sparring", header, time: "1:45", round: { kind: "Regular", index: 1, count: 2 },
      paused: kind === "paused", inBreak: false, red: side("Ivanov"), blue: side("Petrov"),
      votes: { red: 0, draw: 0, blue: 0 }, winner: null,
    };
  }
  return {
    screen: "tul", header, team: kind === "team", tulName: null,
    stage: { stage: kind === "result" ? "result" : "firstTul", attempt: 1, tieBreak: false, tuls: 1 },
    red: side("Ivanov"), blue: side("Petrov"), votes: null, winner: null,
  };
}

async function setup(kind: Parameters<typeof boardFor>[0], fakeClock = false) {
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/info") {
      return new Response(JSON.stringify({ mat: 2, tournament: "Open Cup", locked: false, allowTimekeeper: true,
        deviceKind: "Manual", occupiedJudges: [], timekeeperOccupied: false,
        hybridJudges: ["Default", "Default", "Default", "Default", "Default"] }), { status: 200 });
    }
    if (url === "/api/join") {
      return new Response(JSON.stringify({ token: "t", role: { kind: "judge", judge: 3 }, state: {
        mat: 2, tournament: "Open Cup", deviceKind: "Manual",
        hybridJudges: ["Default", "Default", "Phone", "Default", "Default"],
        attempt: 11, boutOnBoard: true, callSheet: [], board: boardFor(kind) } }), { status: 200 });
    }
    if (url === "/api/press") return Response.json({ ok: true, seq: JSON.parse(String(init?.body)).seq, duplicate: false });
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  });
  vi.stubGlobal("fetch", fetchMock);
  render(<JudgeApp />);
  await screen.findByText("Open Cup");
  fireEvent.click(screen.getByRole("button", { name: /Судья 3/ }));
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "4821" } });
  if (fakeClock) vi.useFakeTimers();
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Подключиться" }));
  });
  expect(screen.getByText("Ivanov")).toBeVisible();
  return fetchMock;
}

const sent = (f: ReturnType<typeof vi.fn>) => {
  const calls = f.mock.calls.filter(([u]) => u === "/api/press");
  return JSON.parse(String((calls.at(-1) as [string, RequestInit])[1].body)).input;
};

const shape = (el: Element) =>
  [...el.querySelectorAll(".jg-pad, .jg-pad > button, .jg-undo-row")].map((n) => n.className.split(" ").slice(0, 2).join(" "));

beforeEach(() => {
  es = [];
  sessionStorage.clear();
  localStorage.clear();
  vi.stubGlobal("EventSource", FakeES);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function updateBoard(attempt: number, board: ReturnType<typeof boardFor>, boutId?: string) {
  act(() => es.at(-1)?.onmessage?.(new MessageEvent("message", { data: JSON.stringify({
    role: { kind: "judge", judge: 3 }, allowTimekeeper: true,
    state: {
      mat: 2, tournament: "Open Cup", deviceKind: "Manual", hybridJudges: [],
      attempt, boutId, boutOnBoard: true, callSheet: [], board,
    },
  }) })));
}

test("pause preserves outstanding confirmations and drops unsent inputs without blocking resume", async () => {
  const f = await setup("sparring");
  let resolveFirst!: (reply: Response) => void;
  f.mockImplementationOnce(() => new Promise(resolve => { resolveFirst = resolve; }));
  vi.useFakeTimers();
  const plus = screen.getByRole("button", { name: "+1 · КРАСНЫЙ" });
  await act(async () => {
    fireEvent.click(plus);
    fireEvent.click(plus);
  });
  updateBoard(12, boardFor("paused"));
  await act(async () => { await vi.advanceTimersByTimeAsync(500); });
  expect(screen.getByText(/Ожидают подтверждения/)).toBeVisible();
  updateBoard(13, boardFor("sparring"));
  await act(async () => { fireEvent.click(plus); });
  await act(async () => { resolveFirst(Response.json({ ok: true, seq: 1, duplicate: true })); });
  expect(f.mock.calls.filter(([url]) => url === "/api/press").map(([, init]) => {
    const { attempt, seq } = JSON.parse(String(init?.body));
    return [attempt, seq];
  })).toEqual([[11, 1], [13, 3]]);
  expect(screen.getByText(/Нажатие отклонено/)).toBeVisible();
  expect(screen.queryByText(/Ожидают подтверждения|Без подтверждения/)).toBeNull();
  expect(plus).toBeEnabled();
});

test("tul at 0:00 and 0:01 shares a delivery counter even when the stage label changes", async () => {
  const f = await setup("tul");
  const board = boardFor("tul");
  if (!board.stage) throw new Error("Missing Tul stage");
  updateBoard(11, { ...board, stage: { ...board.stage, stage: "ready" } });
  let resolveFirst!: (reply: Response) => void;
  f.mockImplementationOnce(() => new Promise(resolve => { resolveFirst = resolve; }));
  vi.useFakeTimers();
  const deduct = screen.getByRole("button", { name: "−0,2 · КРАСНЫЙ" });
  await act(async () => { fireEvent.click(deduct); });
  updateBoard(11, board);
  await act(async () => { await vi.advanceTimersByTimeAsync(500); });
  expect(screen.getByText(/Ожидают подтверждения · 1/)).toBeVisible();
  await act(async () => { resolveFirst(Response.json({ ok: true, seq: 1 })); });
  expect(screen.queryByText(/Ожидают подтверждения/)).toBeNull();
});

test("a closed event stream is replaced and heartbeat alone cannot unlock an outdated board", async () => {
  await setup("sparring", true);
  const plus = screen.getByRole("button", { name: "+1 · КРАСНЫЙ" });
  es[0].readyState = FakeES.CLOSED;
  act(() => es[0].onerror?.());
  await act(async () => { await vi.advanceTimersByTimeAsync(4100); });
  expect(plus).toBeDisabled();
  expect(es).toHaveLength(2);
  updateBoard(12, boardFor("sparring"));
  expect(plus).toBeEnabled();
  act(() => es[0].onerror?.());
  expect(plus).toBeEnabled();
});

test("wrong acknowledgements stay unconfirmed across the break, but not a namesake bout", async () => {
  const f = await setup("sparring", true);
  const board = boardFor("sparring");
  if (!board.round) throw new Error("Missing round");
  updateBoard(11, board, "5:1");
  f.mockImplementation(async () => Response.json({ ok: true, seq: 99 }));
  fireEvent.click(screen.getByRole("button", { name: "+1 · КРАСНЫЙ" }));
  await act(async () => { await vi.advanceTimersByTimeAsync(200); });
  updateBoard(12, { ...board, inBreak: true }, "5:1");
  await act(async () => { await vi.advanceTimersByTimeAsync(500); });
  expect(screen.getByText(/Без подтверждения · 1/)).toBeVisible();
  const nextRound = { ...board, round: { ...board.round, index: 2 } };
  updateBoard(13, nextRound, "5:1");
  expect(screen.getByText(/Без подтверждения · 1/)).toBeVisible();
  expect(f.mock.calls.filter(([url]) => url === "/api/press").map(([, init]) => {
    const { attempt, seq } = JSON.parse(String(init?.body));
    return [attempt, seq];
  })).toEqual([[11, 1], [11, 1], [11, 1]]);
  updateBoard(14, nextRound, "5:2");
  expect(screen.queryByText(/Без подтверждения/)).toBeNull();
});

test("tul and sparring share the same pad structure", async () => {
  await setup("sparring");
  const sp = shape(document.querySelector(".jg-side-red")!);
  expect(document.querySelectorAll(".jg-pad > button")).toHaveLength(6);
  cleanup();
  sessionStorage.clear();
  await setup("tul");
  const tl = shape(document.querySelector(".jg-side-red")!);
  expect(tl.slice(0, 4)).toEqual(sp.slice(0, 4));
  expect(document.querySelectorAll(".jg-pad > button")).toHaveLength(6);
});

test("individual tul: 0.5 visible but disabled; 0.2 and 0 send inputs", async () => {
  const f = await setup("tul");
  const red = within(document.querySelector(".jg-side-red") as HTMLElement);
  const pad = document.querySelector(".jg-side-red .jg-pad") as HTMLElement;
  const [b02, b05, b0] = Array.from(pad.querySelectorAll("button"));
  expect([b02.textContent, b05.textContent, b0.textContent]).toEqual(["−0,2", "−0,5", "Обнулить"]);
  expect(screen.getByText(/Личный туль.*Грубая ошибка/)).toBeVisible();
  expect(screen.getByText(/Экран может погаснуть/)).toBeVisible();
  expect(b02).toHaveAccessibleName("−0,2 · КРАСНЫЙ");
  expect(b0).toHaveAccessibleName("Обнулить · КРАСНЫЙ");
  expect(screen.getByRole("button", { name: "Отменить −0,5 · СИНИЙ" })).toBeDisabled();
  expect(b05).toBeDisabled();
  expect(b02).toBeEnabled();
  await act(async () => { fireEvent.click(b02); });
  expect(sent(f)).toEqual({ Judge: { judge: 3, button: { Tul: { performer: "Red", button: "B1" } } } });
  await act(async () => { fireEvent.click(b0); });
  expect(sent(f)).toEqual({ Judge: { judge: 3, button: { Tul: { performer: "Red", button: "B3" } } } });
  await act(async () => { fireEvent.click(red.getByRole("button", { name: /Undo.*0\.2|Отмен.*0[.,]2/i })); });
  expect(sent(f).Judge.button.TulCancel).toEqual({ performer: "Red", button: "B1" });
});

test("team tul: 0.5 enabled and sends B2", async () => {
  const f = await setup("team");
  const b05 = document.querySelectorAll(".jg-side-blue .jg-pad button")[1] as HTMLButtonElement;
  expect(screen.queryByText(/Личный туль/)).not.toBeInTheDocument();
  expect(b05).toHaveAccessibleName("−0,5 · СИНИЙ");
  expect(b05).toBeEnabled();
  await act(async () => { fireEvent.click(b05); });
  expect(sent(f)).toEqual({ Judge: { judge: 3, button: { Tul: { performer: "Blue", button: "B2" } } } });
});

test("sparring pad sends Point and Cancel", async () => {
  const f = await setup("sparring");
  const b3 = document.querySelectorAll(".jg-side-blue .jg-pad button")[2] as HTMLButtonElement;
  await act(async () => { fireEvent.click(b3); });
  expect(sent(f)).toEqual({ Judge: { judge: 3, button: { Point: { side: "Blue", value: 3 } } } });
  await act(async () => { fireEvent.click(document.querySelector(".jg-side-red .jg-undo-row button") as HTMLElement); });
  expect(sent(f)).toEqual({ Judge: { judge: 3, button: { Cancel: { side: "Red", value: 1 } } } });
});

test.each(["paused", "result"] as const)("pad is blocked in %s state", async (kind) => {
  await setup(kind);
  document.querySelectorAll(".jg-pad button, .jg-undo-row button").forEach((b) => expect(b).toBeDisabled());
});

test("pad is blocked when offline", async () => {
  await setup("tul");
  await act(async () => { es[0].onerror?.(); });
  document.querySelectorAll(".jg-pad button, .jg-undo-row button").forEach((b) => expect(b).toBeDisabled());
});

test.each(["tul", "sparring"] as const)("mat locks and unlocks %s without changing the displayed stage or winner", async (kind) => {
  const fetchMock = await setup(kind);
  const update = (judgeLocked: boolean) => act(() => {
    es[0].onmessage?.(new MessageEvent("message", { data: JSON.stringify({
      role: { kind: "judge", judge: 3 },
      state: {
        deviceKind: "Hardware", attempt: 11, boutOnBoard: true, judgeLocked,
        hybridJudges: ["Default", "Default", "Phone", "Default", "Default"],
        board: boardFor(kind),
      },
    }) }));
  });
  const first = document.querySelector(".jg-pad button") as HTMLButtonElement;
  expect(first).toBeEnabled();
  update(true);
  expect(screen.getByText("Оценки закрыты. Дождитесь следующего старта.")).toBeVisible();
  expect(document.querySelector(".jg-score-box")).toBeVisible();
  document.querySelectorAll(".jg-pad button, .jg-undo-row button").forEach((b) => expect(b).toBeDisabled());
  fireEvent.click(first);
  expect(fetchMock.mock.calls.some(([url]) => url === "/api/press")).toBe(false);
  update(false);
  expect(first).toBeEnabled();
  await act(async () => { fireEvent.click(first); });
  expect(sent(fetchMock).Judge.judge).toBe(3);
});

test("hardware disables scoring until the operator assigns this seat to the phone", async () => {
  const f = await setup("tul");
  const update = (source: string) => act(() => {
    es[0].onmessage?.(new MessageEvent("message", { data: JSON.stringify({
      role: { kind: "judge", judge: 3 }, allowTimekeeper: true,
      state: {
        mat: 2, tournament: "Open Cup", deviceKind: "Hardware", attempt: 11,
        hybridJudges: ["Phone", "Default", source, "Default", "Default"],
        boutOnBoard: true, callSheet: [], board: boardFor("tul"),
      },
    }) }));
  });
  await update("Default");
  expect(screen.getByText(/какой источник баллов выбран/)).toBeVisible();
  const deduct = screen.getByRole("button", { name: "−0,2 · КРАСНЫЙ" });
  expect(deduct).toBeDisabled();
  fireEvent.click(deduct);
  expect(f.mock.calls.filter(([url]) => url === "/api/press")).toHaveLength(0);
  await update("Phone");
  expect(screen.queryByText(/какой источник баллов выбран/)).not.toBeInTheDocument();
  expect(deduct).toBeEnabled();
});

test("INPUT-01: held pointer across bout/attempt/SSE change sends zero points", async () => {
  const f = await setup("sparring");
  const btn = document.querySelectorAll(".jg-side-red .jg-pad button")[0] as HTMLButtonElement;

  // Normal tap (pointerDown + click with detail=1) succeeds.
  await act(async () => {
    fireEvent.pointerDown(btn);
    fireEvent.click(btn, { detail: 1 });
  });
  expect(f.mock.calls.filter(([url]) => url === "/api/press")).toHaveLength(1);

  // Start press on attempt 11, then bout/attempt changes before click fires -> dropped.
  await act(async () => {
    fireEvent.pointerDown(btn);
    es[0].onmessage?.(new MessageEvent("message", { data: JSON.stringify({
      role: { kind: "judge", judge: 3 }, allowTimekeeper: true,
      state: {
        mat: 2, tournament: "Open Cup", deviceKind: "Manual", attempt: 12,
        hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
        boutOnBoard: true, callSheet: [], board: boardFor("sparring"),
      },
    }) }));
    fireEvent.click(btn, { detail: 1 });
  });
  expect(f.mock.calls.filter(([url]) => url === "/api/press")).toHaveLength(1);

  // Start press, SSE drops then reconnects before click fires -> dropped.
  await act(async () => {
    fireEvent.pointerDown(btn);
    es[0].onerror?.();
    es[0].onmessage?.(new MessageEvent("message", { data: JSON.stringify({
      role: { kind: "judge", judge: 3 }, allowTimekeeper: true,
      state: {
        mat: 2, tournament: "Open Cup", deviceKind: "Manual", attempt: 12,
        hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
        boutOnBoard: true, callSheet: [], board: boardFor("sparring"),
      },
    }) }));
    fireEvent.click(btn, { detail: 1 });
  });
  expect(f.mock.calls.filter(([url]) => url === "/api/press")).toHaveLength(1);

  // Mobile touchscreen tap fires pointerDown -> pointerUp -> pointerLeave -> click;
  // and a routine same-bout/same-attempt SSE frame must not cancel the tap.
  await act(async () => {
    es[0].onmessage?.(new MessageEvent("message", { data: JSON.stringify({
      role: { kind: "judge", judge: 3 }, allowTimekeeper: true,
      state: {
        mat: 2, tournament: "Open Cup", deviceKind: "Manual", attempt: 12,
        hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
        boutOnBoard: true, callSheet: [], board: boardFor("sparring"),
      },
    }) }));
  });
  await act(async () => {
    fireEvent.pointerDown(btn);
    es[0].onmessage?.(new MessageEvent("message", { data: JSON.stringify({
      role: { kind: "judge", judge: 3 }, allowTimekeeper: true,
      state: {
        mat: 2, tournament: "Open Cup", deviceKind: "Manual", attempt: 12,
        hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
        boutOnBoard: true, callSheet: [], board: boardFor("sparring"),
      },
    }) }));
    fireEvent.pointerUp(btn);
    fireEvent.pointerLeave(btn);
    fireEvent.click(btn, { detail: 1 });
  });
  expect(f.mock.calls.filter(([url]) => url === "/api/press")).toHaveLength(2);
});


test.each(["sparring", "tul"] as const)("Space held into the next %s attempt cannot score there", async (kind) => {
  const f = await setup(kind);
  const btn = document.querySelector<HTMLButtonElement>(".jg-side-red .jg-pad button")!;
  fireEvent.keyDown(btn, { key: " " });
  act(() => {
    es[0].onmessage?.(new MessageEvent("message", { data: JSON.stringify({
      role: { kind: "judge", judge: 3 }, allowTimekeeper: true,
      state: {
        mat: 2, tournament: "Open Cup", deviceKind: "Manual", attempt: 12,
        boutOnBoard: true, callSheet: [], board: boardFor(kind),
      },
    }) }));
  });
  const presses = () => f.mock.calls.filter(([url]) => url === "/api/press");
  await act(async () => {
    fireEvent.keyUp(btn, { key: " " });
    fireEvent.click(btn, { detail: 0 });
  });
  expect(presses()).toHaveLength(0);
  // A fresh Space and two separate rapid taps must still work.
  await act(async () => {
    fireEvent.keyDown(btn, { key: " " });
    fireEvent.keyUp(btn, { key: " " });
    fireEvent.click(btn, { detail: 0 });
  });
  for (const detail of [1, 2]) {
    await act(async () => {
      fireEvent.pointerDown(btn);
      fireEvent.pointerUp(btn);
      fireEvent.click(btn, { detail });
    });
  }
  expect(presses()).toHaveLength(3);
});
