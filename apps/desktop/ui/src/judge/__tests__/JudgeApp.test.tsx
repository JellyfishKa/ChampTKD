import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import JudgeApp from "../JudgeApp";

async function latestEventSource(): Promise<FakeEventSource> {
  await waitFor(() => expect(FakeEventSource.instances.length).toBeGreaterThan(0));
  return FakeEventSource.instances[FakeEventSource.instances.length - 1];
}

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((ev: MessageEvent) => void) | null = null;
  onerror: (() => void) | null = null;
  url: string;
  private listeners = new Map<string, Set<EventListener>>();
  constructor(url: string) {
    this.url = url;
    FakeEventSource.instances.push(this);
  }
  addEventListener(type: string, cb: EventListener) {
    const set = this.listeners.get(type) ?? new Set();
    set.add(cb);
    this.listeners.set(type, set);
  }
  emit(type: string) {
    const ev = new Event(type);
    for (const cb of this.listeners.get(type) ?? []) cb(ev);
  }
  close() {}
}

beforeEach(() => {
  FakeEventSource.instances = [];
  sessionStorage.clear();
  localStorage.clear();
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test("judge joins with PIN and scores sparring points with idempotent seq", async () => {
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/info") {
      return new Response(
        JSON.stringify({
          mat: 2,
          tournament: "Open Cup",
          locked: false,
          allowTimekeeper: true,
          deviceKind: "Manual",
          occupiedJudges: [],
          timekeeperOccupied: false,
          hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
        }),
        { status: 200 },
      );
    }
    if (url === "/api/join") {
      return new Response(
        JSON.stringify({
          token: "tok-judge-3",
          role: { kind: "judge", judge: 3 },
          state: {
            mat: 2,
            tournament: "Open Cup",
            deviceKind: "Manual",
            hybridJudges: ["Default", "Default", "Phone", "Default", "Default"],
            attempt: 11, boutOnBoard: true,
            callSheet: [],
            board: {
              screen: "sparring",
              header: { mat: 2, category: "Men 70kg", position: null },
              time: "1:45",
              round: { kind: "Regular", index: 1, count: 2 },
              paused: false,
              inBreak: false,
              red: { name: "Ivanov", club: "A", cells: [0, 0, 2, 0, null], remarks: 0, warnings: 0, total: null },
              blue: { name: "Petrov", club: "B", cells: [0, 0, 1, 0, null], remarks: 0, warnings: 0, total: null },
              votes: { red: 1, draw: 3, blue: 0 },
              winner: null,
            },
          },
        }),
        { status: 200 },
      );
    }
    if (url === "/api/press") {
      const body = JSON.parse(String(init?.body)) as { seq: number };
      return new Response(JSON.stringify({ ok: true, seq: body.seq, duplicate: false }), { status: 200 });
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  });
  vi.stubGlobal("fetch", fetchMock);

  render(<JudgeApp />);
  await screen.findByText("Open Cup");

  fireEvent.click(screen.getByRole("button", { name: /Судья 3/ }));
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "4821" } });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Подключиться" }));
  });

  expect(await screen.findByText("Ivanov")).toBeInTheDocument();
  expect(screen.getByText("Petrov")).toBeInTheDocument();

  const plusTwoButtons = screen.getAllByRole("button", { name: /^\+2 ·/ });
  await act(async () => {
    fireEvent.click(plusTwoButtons[0]); // Red +2
  });

  const pressCall = fetchMock.mock.calls.find(([u]) => u === "/api/press");
  expect(pressCall).toBeTruthy();
  const sent = JSON.parse(String(pressCall?.[1]?.body));
  expect(sent.token).toBe("tok-judge-3");
  expect(sent.seq).toBe(1);
  expect(sent.attempt).toBe(11);
  expect(sent.input).toEqual({ Judge: { judge: 3, button: { Point: { side: "Red", value: 2 } } } });
});

test("unified tul pad shows 0.2, 0.5 (disabled in individual, active in team), and 0; judge can inspect bracket", async () => {
  const tulState = (team: boolean) => ({
    mat: 1,
    tournament: "Tul Cup",
    deviceKind: "Manual",
    hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
    attempt: 11, boutOnBoard: true,
    callSheet: [],
    bracket: {
      category: "Black Belt 1 Dan",
      rounds: [[{
        number: 1,
        stage: "Final",
        state: "onBoard",
        redName: "Sokolov",
        redKey: "#1:Sokolov",
        blueName: "Orlov",
        blueKey: "#2:Orlov",
        winner: null,
        onBoard: true,
      }]],
      thirdPlace: null,
    },
    athletes: [
      { key: "#1:Sokolov", name: "Sokolov", club: "Tiger", region: "North", coach: "Kim", drawNumber: 1, team: false },
    ],
    attendance: { "#1:Sokolov": "present" },
    board: {
      screen: "tul",
      header: { mat: 1, category: "Black Belt 1 Dan", position: null },
      tulName: "Кван-Ге",
      stage: { tuls: 2, tul: 1, stage: "firstTul" },
      team,
      red: { name: "Sokolov", club: "Tiger", cells: [100, 100, 100, 100, 100], remarks: 0, warnings: 0, total: null },
      blue: { name: "Orlov", club: "Bars", cells: [100, 100, 100, 100, 100], remarks: 0, warnings: 0, total: null },
      votes: { red: 0, draw: 5, blue: 0 },
      passScores: [],
      winner: null,
    },
  });

  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      if (url === "/api/info") {
        return new Response(JSON.stringify({
          mat: 1, tournament: "Tul Cup", locked: false, allowTimekeeper: true,
          deviceKind: "Manual", occupiedJudges: [], timekeeperOccupied: false,
          hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
        }), { status: 200 });
      }
      if (url === "/api/join") {
        return new Response(JSON.stringify({
          token: "tok-j1",
          role: { kind: "judge", judge: 1 },
          state: tulState(false),
        }), { status: 200 });
      }
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }),
  );

  render(<JudgeApp />);
  await screen.findByText("Tul Cup");
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1234" } });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Подключиться" }));
  });

  expect(await screen.findByText("Sokolov")).toBeInTheDocument();
  const btn02 = screen.getAllByRole("button", { name: /^−0,2 ·/ });
  const btn05 = screen.getAllByRole("button", { name: /^−0,5 ·/ });
  const btn0 = screen.getAllByRole("button", { name: /^Обнулить ·/ });
  expect(btn02[0]).not.toBeDisabled();
  expect(btn05[0]).toBeDisabled();
  expect(btn05[0]).toHaveAttribute("data-pad-off", "true");
  expect(btn0[0]).not.toBeDisabled();

  // Judge opens read-only live bracket overlay
  fireEvent.click(screen.getByRole("button", { name: "Сетка" }));
  expect(await screen.findByText("Black Belt 1 Dan")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Закрыть" }));

  // SSE update switches to team Tul -> 0.5 becomes enabled
  const es = await latestEventSource();
  await act(async () => {
    es.onmessage?.(new MessageEvent("message", {
      data: JSON.stringify({ role: { kind: "judge", judge: 1 }, allowTimekeeper: true, state: tulState(true) }),
    }));
  });
  expect(screen.getAllByRole("button", { name: /^−0,5 ·/ })[0]).not.toBeDisabled();
});

test("press queue preserves strict FIFO order on slow Wi-Fi", async () => {
  let resolveFirst!: () => void;
  const sentInputs: number[] = [];
  let pressCount = 0;

  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/info") {
        return new Response(JSON.stringify({
          mat: 1, tournament: "FIFO Test", locked: false, allowTimekeeper: true,
          deviceKind: "Manual", occupiedJudges: [], timekeeperOccupied: false,
          hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
        }), { status: 200 });
      }
      if (url === "/api/join") {
        return new Response(JSON.stringify({
          token: "tok-fifo",
          role: { kind: "judge", judge: 1 },
          state: {
            mat: 1, tournament: "FIFO Test", deviceKind: "Manual",
            hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
            attempt: 11, boutOnBoard: true, callSheet: [],
            board: {
              screen: "sparring",
              header: { mat: 1, category: "Men", position: null },
              time: "1:00",
              round: { kind: "Regular", index: 1, count: 2 },
              paused: false, inBreak: false,
              red: { name: "A", club: "X", cells: [0, 0, 0, 0, null], remarks: 0, warnings: 0, total: null },
              blue: { name: "B", club: "Y", cells: [0, 0, 0, 0, null], remarks: 0, warnings: 0, total: null },
              votes: { red: 0, draw: 4, blue: 0 },
              winner: null,
            },
          },
        }), { status: 200 });
      }
      if (url === "/api/press") {
        const body = JSON.parse(String(init?.body)) as { seq: number };
        sentInputs.push(body.seq);
        pressCount += 1;
        if (pressCount === 1) {
          await new Promise<void>((r) => { resolveFirst = r; });
        }
        return new Response(JSON.stringify({ ok: true, seq: body.seq, duplicate: false }), { status: 200 });
      }
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }),
  );

  render(<JudgeApp />);
  await screen.findByText("FIFO Test");
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1111" } });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Подключиться" }));
  });

  // Fire +1 and -1 back-to-back while +1 is still in-flight
  await act(async () => {
    fireEvent.click(screen.getAllByRole("button", { name: /^\+1 ·/ })[0]);
    fireEvent.click(screen.getByRole("button", { name: "Снять 1 балл · КРАСНЫЙ" }));
  });
  expect(sentInputs).toEqual([1]);
  expect(screen.queryByText(/Ожидают подтверждения/)).not.toBeInTheDocument();
  expect(await screen.findByText(/Ожидают подтверждения · 2/)).toBeVisible();

  await act(async () => {
    resolveFirst();
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(sentInputs).toEqual([1, 2]);
  expect(screen.queryByText(/Ожидают подтверждения/)).not.toBeInTheDocument();
});

test("a source switch discards queued presses but preserves unconfirmed taps for this bout", async () => {
  const role = { kind: "judge", judge: 1 };
  const info = {
    mat: 1, tournament: "Retry Cup", deviceKind: "Hardware", occupiedJudges: [],
    locked: false, allowTimekeeper: true, timekeeperOccupied: false, hybridJudges: ["Phone"],
  };
  const side = { club: "A", cells: [0, 0, 0, 0, null], remarks: 0, warnings: 0, total: null };
  const state = {
    ...info, attempt: 11, boutOnBoard: true, callSheet: [],
    board: {
      screen: "sparring", header: { mat: 1, category: "Men", position: null },
      time: "1:00", round: { kind: "Regular", index: 1, count: 2 },
      paused: false, inBreak: false, red: { ...side, name: "Red" }, blue: { ...side, name: "Blue" },
      votes: { red: 0, draw: 4, blue: 0 }, winner: null,
    },
  };
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/join") return Response.json({ token: "retry", role, state });
    if (url === "/api/press") return new Response(null, { status: 503 });
    return Response.json(info);
  }));
  render(<JudgeApp />);
  await screen.findByText("Retry Cup");
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1111" } });
  fireEvent.click(screen.getByRole("button", { name: "Подключиться" }));
  const button = (await screen.findAllByRole("button", { name: /^\+1 ·/ }))[0];
  const es = await latestEventSource();
  const update = (attempt: number, boardOverrides: Record<string, unknown> = {}, source = "Phone") => act(() => {
    es.onmessage?.(new MessageEvent("message", {
      data: JSON.stringify({
        role,
        state: { ...state, attempt, hybridJudges: [source], board: { ...state.board, ...boardOverrides } },
        allowTimekeeper: true,
      }),
    }));
  });
  vi.useFakeTimers();
  fireEvent.click(button);
  await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
  expect(screen.getByText(/Без подтверждения · 1/)).toBeVisible();
  update(11);
  expect(screen.getByText(/Без подтверждения · 1/)).toBeVisible();
  // Timer pause increments attempt within the same bout: unconfirmed count must survive.
  update(12, { paused: true });
  expect(screen.getByText(/Без подтверждения · 1/)).toBeVisible();
  // Unpause same bout (attempt 13) so button is clickable again.
  update(13, { paused: false });
  expect(screen.getByText(/Без подтверждения · 1/)).toBeVisible();

  let finishOld!: (response: Response) => void;
  const delayed = new Promise<Response>(resolve => { finishOld = resolve; });
  const attempts: number[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (url !== "/api/press") return Response.json(info);
    const { attempt, seq } = JSON.parse(String(init?.body));
    attempts.push(attempt);
    if (attempt === 16) return Response.json({ error: "seat_released" }, { status: 409 });
    return attempt === 13 ? delayed : Response.json({ ok: true, seq });
  }));
  await act(async () => {
    fireEvent.click(button);
    fireEvent.click(button);
  });
  expect(attempts).toEqual([13]);
  // The operator hands this seat to the panel and back without changing bouts.
  update(14, {}, "Default");
  expect(button).toBeDisabled();
  update(15);
  await act(async () => { fireEvent.click(button); });
  expect(attempts).toEqual([13, 15]);
  await act(async () => {
    finishOld(Response.json({ error: "stale_attempt" }, { status: 409 }));
    await vi.advanceTimersByTimeAsync(1000);
  });
  expect(attempts).toEqual([13, 15]);
  expect(screen.getByText(/Без подтверждения · 1/)).toBeVisible();
  update(16, { red: { ...side, name: "NextRed" } });
  expect(screen.queryByText(/Без подтверждения|Ожидают подтверждения/)).not.toBeInTheDocument();
  expect(button).toBeEnabled();
  await act(async () => { fireEvent.click(button); });
  expect(screen.getByText(/передано другому телефону/)).toBeVisible();
  expect(attempts).toEqual([13, 15, 16]);
});

test("STOP still needs timekeeper confirmation when judge scoring is locked", async () => {
  const role = { kind: "timekeeper" };
  const info = {
    mat: 1, tournament: "Clock Cup", deviceKind: "Manual", occupiedJudges: [],
    locked: false, allowTimekeeper: true, timekeeperOccupied: false, hybridJudges: [],
  };
  const side = { club: "A", cells: [0, 0, 0, 0, null], remarks: 0, warnings: 0, total: null };
  const state = {
    ...info, attempt: 11, boutOnBoard: true, judgeLocked: true, callSheet: [],
    board: {
      screen: "sparring", header: { mat: 1, category: "Men", position: null },
      time: "1:00", round: { kind: "Regular", index: 1, count: 2 },
      paused: false, inBreak: false, red: { ...side, name: "Red" }, blue: { ...side, name: "Blue" },
      votes: { red: 0, draw: 4, blue: 0 }, winner: null,
    },
  };
  const presses = vi.fn();
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/join") return Response.json({ token: "clock", role, state });
    if (url === "/api/press") {
      const body = JSON.parse(String(init?.body));
      presses(body);
      return Response.json({ ok: true, seq: body.seq });
    }
    return Response.json(info);
  }));
  render(<JudgeApp />);
  await screen.findByText("Clock Cup");
  fireEvent.click(screen.getByRole("button", { name: /Арбитр/ }));
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1111" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Подключиться" })); });
  const es = await latestEventSource();
  const update = (attempt: number) => act(() => {
    es.onmessage?.(new MessageEvent("message", {
      data: JSON.stringify({ role, state: { ...state, attempt }, allowTimekeeper: true }),
    }));
  });
  const stop = () => fireEvent.click(screen.getByRole("button", { name: "СТОП" }));
  const confirm = () => screen.queryByRole("button", { name: "Подтвердить СТОП" });
  stop();
  stop();
  expect(confirm()).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Отмена" }));
  expect(confirm()).toBeNull();
  stop();
  act(() => es.onerror?.());
  update(11);
  expect(confirm()).toBeNull();
  stop();
  update(12);
  expect(confirm()).toBeNull();
  expect(presses).not.toHaveBeenCalled();
  stop();
  await act(async () => { fireEvent.click(confirm()!); });
  expect(presses).toHaveBeenCalledTimes(1);
  expect(presses).toHaveBeenCalledWith(expect.objectContaining({ attempt: 12, input: { Timekeeper: "Stop" } }));
  expect(confirm()).toBeNull();
  vi.useFakeTimers();
  stop();
  act(() => vi.advanceTimersByTime(3001));
  expect(confirm()).toBeNull();
  stop();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Врач" })); });
  expect(confirm()).toBeNull();
  expect(presses).toHaveBeenLastCalledWith(expect.objectContaining({ input: { Timekeeper: "Doctor" } }));
});

test("restore saves the replacement token for the next reload", async () => {
  const role = { kind: "judge", judge: 3 };
  const info = {
    mat: 1, tournament: "Restore Cup", deviceKind: "Manual", occupiedJudges: [],
    locked: false, allowTimekeeper: true, timekeeperOccupied: false, hybridJudges: [],
  };
  const state = { ...info, attempt: null, board: null, boutOnBoard: false, callSheet: [] };
  sessionStorage.setItem("champtkd.phone.pin", "0234");
  sessionStorage.setItem("champtkd.phone.role", JSON.stringify(role));
  sessionStorage.setItem("champtkd.phone.token", "old-seat");
  const tokens: string[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (url !== "/api/join") return Response.json(info);
    tokens.push(JSON.parse(String(init?.body)).existingToken);
    return Response.json({ token: "new-seat", role, state });
  }));
  const { unmount } = render(<JudgeApp />);
  await screen.findByText(/Ожидание следующего боя/);
  unmount();
  render(<JudgeApp />);
  await screen.findByText(/Ожидание следующего боя/);
  expect(tokens).toEqual(["old-seat", "new-seat"]);
});

test("callSheet opens athlete details, switches to bracket, and posts attendance", async () => {
  const attendancePosts: unknown[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/info") {
        return new Response(JSON.stringify({
          mat: 1, tournament: "Call Cup", locked: false, allowTimekeeper: true,
          deviceKind: "Manual", occupiedJudges: [], timekeeperOccupied: false,
          hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
        }), { status: 200 });
      }
      if (url === "/api/join") {
        return new Response(JSON.stringify({
          token: "tok-cs",
          role: { kind: "callSheet" },
          state: {
            mat: 1, tournament: "Call Cup", deviceKind: "Manual",
            hybridJudges: ["Default", "Default", "Default", "Default", "Default"],
            attempt: 11, boutOnBoard: true,
            callSheet: [{
              category: "Junior -55",
              boutNumber: 3,
              stage: "1/2",
              redName: "Smirnov A.",
              redClub: "Tiger",
              redKey: "#1:Smirnov A.",
              blueName: "Volkov D.",
              blueClub: "Dragon",
              blueKey: "#2:Volkov D.",
              onBoard: false,
            }],
            bracket: {
              category: "Junior -55",
              rounds: [[{
                number: 3, stage: "1/2", state: "ready",
                redName: "Smirnov A.", redKey: "#1:Smirnov A.",
                blueName: "Volkov D.", blueKey: "#2:Volkov D.",
                winner: null, onBoard: false,
              }]],
              thirdPlace: null,
            },
            athletes: [
              { key: "#1:Smirnov A.", name: "Smirnov A.", club: "Tiger", region: "Mordovia", coach: "Pak S.", drawNumber: 1, team: false },
            ],
            attendance: {},
          },
        }), { status: 200 });
      }
      if (url === "/api/attendance") {
        attendancePosts.push(JSON.parse(String(init?.body)));
        return new Response(JSON.stringify({ ok: true }), { status: 200 });
      }
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }),
  );

  render(<JudgeApp />);
  await screen.findByText("Call Cup");
  fireEvent.click(screen.getByRole("button", { name: /Лист вызова/ }));
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "9999" } });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Подключиться" }));
  });

  expect(await screen.findByText("Smirnov A.")).toBeInTheDocument();

  // Open athlete detail sheet
  fireEvent.click(screen.getByRole("button", { name: "Smirnov A." }));
  expect(await screen.findByText("Mordovia")).toBeInTheDocument();
  expect(screen.getByText("Pak S.")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Закрыть" }));

  // Mark Smirnov absent
  const absentBtns = screen.getAllByRole("button", { name: "Отсутствует" });
  await act(async () => {
    fireEvent.click(absentBtns[0]);
  });
  expect(attendancePosts).toEqual([{ token: "tok-cs", key: "#1:Smirnov A.", status: "absent" }]);

  expect(absentBtns[0]).toHaveAttribute("aria-pressed", "false");
  fireEvent.keyDown(screen.getByRole("tab", { name: "Вызов" }), { key: "ArrowRight" });
  expect(screen.getByRole("tab", { name: "Сетка" })).toHaveFocus();
  expect(await screen.findByText("Junior -55")).toBeInTheDocument();
});

test("coach uses a separate code, sees final and bronze without attendance actions", async () => {
  const role = { kind: "viewer" };
  const entry = {
    category: "Junior", redName: "Red", blueName: "Blue",
    redKey: "1:1", blueKey: "1:2", redClub: "A", blueClub: "B", onBoard: false,
  };
  const info = {
    mat: 1, tournament: "Viewer Cup", deviceKind: "Manual", occupiedJudges: [],
    locked: false, allowTimekeeper: true, timekeeperOccupied: false, hybridJudges: [],
  };
  const state = {
    ...info, board: null, boutOnBoard: false, attendance: { "1:1": "present" },
    callSheet: [{ ...entry, stage: "Final", boutNumber: 1 }, {
      ...entry, redKey: "1:3", blueKey: "1:4", stage: "3rd", boutNumber: 2,
    }],
  };
  const post = vi.fn();
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/join") {
      post(JSON.parse(String(init?.body)));
      return Response.json({ token: "viewer", role, state });
    }
    return Response.json(info);
  }));
  history.replaceState(null, "", "/?pin=0321&lang=ru");
  render(<JudgeApp />);
  await screen.findByText("Viewer Cup");
  expect(location.search).toBe("?lang=ru");
  expect(screen.getByLabelText(/PIN-код/)).toHaveValue("0321");
  fireEvent.click(screen.getByRole("button", { name: /Тренер/ }));
  const coachPinInput = screen.getByLabelText(/Код тренера/);
  expect(coachPinInput).toHaveValue("");
  expect(screen.queryByLabelText(/Имя или название телефона/)).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Подключиться" })).toBeDisabled();
  fireEvent.change(coachPinInput, { target: { value: "7744" } });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Подключиться" }));
  });
  expect(await screen.findByText(/Финал/)).toBeInTheDocument();
  expect(screen.queryByText(/3rd/)).not.toBeInTheDocument();
  expect(post).toHaveBeenCalledWith({ pin: "7744", role });
  expect(screen.queryAllByRole("button", { name: /Найден|Нет|Вызван/ })).toHaveLength(0);
  expect(screen.getByText("Найден")).toBeVisible();
  history.replaceState(null, "", "/");
});

test("!allowTimekeeper locks TimekeeperView, disarms confirmStop, and shows timekeeper_disabled banner", async () => {
  const role = { kind: "timekeeper" };
  const info = {
    mat: 1, tournament: "Clock Lock Cup", deviceKind: "Manual", occupiedJudges: [],
    locked: false, allowTimekeeper: true, timekeeperOccupied: false, hybridJudges: [],
  };
  const side = { club: "A", cells: [0, 0, 0, 0, null], remarks: 0, warnings: 0, total: null };
  const state = {
    ...info, attempt: 11, boutOnBoard: true, callSheet: [],
    board: {
      screen: "sparring", header: { mat: 1, category: "Men", position: null },
      time: "1:00", round: { kind: "Regular", index: 1, count: 2 },
      paused: false, inBreak: false, red: { ...side, name: "Red" }, blue: { ...side, name: "Blue" },
      votes: { red: 0, draw: 4, blue: 0 }, winner: null,
    },
  };
  const presses = vi.fn();
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/join") return Response.json({ token: "clock-lock", role, state });
    if (url === "/api/press") presses(JSON.parse(String(init?.body)));
    return Response.json(info);
  }));
  render(<JudgeApp />);
  await screen.findByText("Clock Lock Cup");
  fireEvent.click(screen.getByRole("button", { name: /Арбитр/ }));
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1111" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Подключиться" })); });

  fireEvent.click(screen.getByRole("button", { name: "СТОП" }));
  expect(screen.getByRole("button", { name: "Подтвердить СТОП" })).toBeVisible();

  const es = await latestEventSource();
  act(() => {
    es.onmessage?.(new MessageEvent("message", {
      data: JSON.stringify({ role, state, allowTimekeeper: false }),
    }));
  });

  expect(screen.getByText("Арбитр отключил управление боем с телефона.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Подтвердить СТОП" })).toBeNull();
  for (const name of ["СТАРТ", "ПАУЗА", "СТОП", "Врач", "+ Замечание · КРАСНЫЙ", "+ Предупреждение · СИНИЙ"]) {
    expect(screen.getByRole("button", { name })).toBeDisabled();
  }
  expect(presses).not.toHaveBeenCalled();
});

test("too_many_attempts error text and disabled timekeeper badge on join screen", async () => {
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/info") {
      return Response.json({
        mat: 1, tournament: "Rate Limit Cup", deviceKind: "Manual", occupiedJudges: [],
        locked: false, allowTimekeeper: false, timekeeperOccupied: false, hybridJudges: [],
      });
    }
    if (url === "/api/join") {
      return Response.json({ error: "too_many_attempts" }, { status: 429 });
    }
    return Response.json({ ok: true });
  }));
  render(<JudgeApp />);
  await screen.findByText("Rate Limit Cup");
  const tkBtn = screen.getByRole("button", { name: /Арбитр/ });
  expect(tkBtn).toBeDisabled();
  expect(tkBtn).toHaveTextContent("Отключено арбитром");
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "0000" } });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Подключиться" }));
  });
  expect(await screen.findByRole("alert")).toHaveTextContent(/30 секунд/);
});

test("bracketOpen and nested athlete modal reset when kicked, and stale_attempt notice survives immediate SSE", async () => {
  const role = { kind: "judge", judge: 1 };
  const info = {
    mat: 1, tournament: "Bracket Kick Cup", deviceKind: "Manual", occupiedJudges: [],
    locked: false, allowTimekeeper: true, timekeeperOccupied: false, hybridJudges: [],
  };
  const side = { club: "A", cells: [0, 0, 0, 0, null], remarks: 0, warnings: 0, total: null };
  const state = {
    ...info, attempt: 11, boutOnBoard: true, callSheet: [],
    bracket: {
      category: "Junior -60",
      rounds: [[{
        number: 1, stage: "Final", state: "onBoard",
        redName: "Sokolov", redKey: "#1:Sokolov",
        blueName: "Orlov", blueKey: "#2:Orlov",
        winner: null, onBoard: true,
      }]],
      thirdPlace: null,
    },
    athletes: [
      { key: "#1:Sokolov", name: "Sokolov", club: "Tiger", region: "North", coach: "Kim", drawNumber: 1, team: false },
    ],
    attendance: {},
    board: {
      screen: "sparring", header: { mat: 1, category: "Junior -60", position: null },
      time: "1:00", round: { kind: "Regular", index: 1, count: 2 },
      paused: false, inBreak: false, red: { ...side, name: "Sokolov" }, blue: { ...side, name: "Orlov" },
      votes: { red: 0, draw: 4, blue: 0 }, winner: null,
    },
  };
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/join") return Response.json({ token: "kick-tok", role, state });
    if (url === "/api/press") return Response.json({ error: "stale_attempt" }, { status: 409 });
    return Response.json(info);
  }));
  render(<JudgeApp />);
  await screen.findByText("Bracket Kick Cup");
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1234" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Подключиться" })); });

  // Stale attempt notice must survive immediate SSE attempt update
  await act(async () => { fireEvent.click(screen.getAllByRole("button", { name: /^\+1 ·/ })[0]); });
  expect(screen.getByText(/изменился источник оценок/)).toBeVisible();
  const es = await latestEventSource();
  act(() => {
    es.onmessage?.(new MessageEvent("message", {
      data: JSON.stringify({ role, state: { ...state, attempt: 12 }, allowTimekeeper: true }),
    }));
  });
  expect(screen.getByText(/изменился источник оценок/)).toBeVisible();

  // Open bracket and nested athlete modal, then kick
  fireEvent.click(screen.getByRole("button", { name: "Сетка" }));
  expect(await screen.findByText("Junior -60")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Sokolov" }));
  expect(await screen.findByText("Kim")).toBeInTheDocument();

  act(() => { es.emit("kicked"); });
  expect(await screen.findByRole("alert")).toHaveTextContent(/Арбитр освободил ваше место/);
  expect(screen.queryByText("Junior -60")).not.toBeInTheDocument();

  // Reconnect: bracket modal stays closed, and opening it does not reopen stale athlete modal
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1234" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Подключиться" })); });
  expect(screen.queryByText("Junior -60")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Сетка" }));
  expect(await screen.findByText("Junior -60")).toBeInTheDocument();
  expect(screen.queryByText("Kim")).not.toBeInTheDocument();
});

test("wakeHint can be dismissed and stays dismissed in sessionStorage", async () => {
  const role = { kind: "judge", judge: 1 };
  const info = {
    mat: 1, tournament: "Wake Cup", deviceKind: "Manual", occupiedJudges: [],
    locked: false, allowTimekeeper: true, timekeeperOccupied: false, hybridJudges: [],
  };
  const state = {
    ...info, attempt: 1, boutOnBoard: true, callSheet: [], board: null,
  };
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/join") return Response.json({ token: "wake-tok", role, state });
    return Response.json(info);
  }));
  const { unmount } = render(<JudgeApp />);
  await screen.findByText("Wake Cup");
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1234" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Подключиться" })); });

  expect(await screen.findByText(/Экран может погаснуть/)).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Скрыть подсказку" }));
  expect(screen.queryByText(/Экран может погаснуть/)).not.toBeInTheDocument();
  expect(sessionStorage.getItem("champtkd.phone.wakeDismissed")).toBe("1");

  unmount();
  render(<JudgeApp />);
  expect(await screen.findByText(/Ожидание следующего боя/)).toBeInTheDocument();
  expect(screen.queryByText(/Экран может погаснуть/)).not.toBeInTheDocument();
});

function callSheetFixture() {
  const role = { kind: "callSheet" };
  const info = {
    mat: 1, tournament: "CS Cup", deviceKind: "Manual", occupiedJudges: [],
    locked: false, allowTimekeeper: true, timekeeperOccupied: false, hybridJudges: [],
  };
  const state = {
    ...info, attempt: 1, boutOnBoard: false,
    callSheet: [{
      category: "Junior -55", boutNumber: 1, stage: "1/2",
      redName: "Smirnov A.", redClub: "Tiger", redKey: "#1:Smirnov A.",
      blueName: "Volkov D.", blueClub: "Dragon", blueKey: "#2:Volkov D.",
      onBoard: false,
    }],
    athletes: [
      { key: "#1:Smirnov A.", name: "Smirnov A.", club: "Tiger", region: "Mordovia", coach: "Pak S.", drawNumber: 1, team: false },
    ],
    attendance: {},
  };
  return { info, role, state };
}

test.each([401, 409])("late attendance %i after leaving does not affect a new login", async (status) => {
  const { info, role, state } = callSheetFixture();
  let token = 0;
  let respond!: (response: Response) => void;
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/join") return Response.json({ token: `cs-${++token}`, role, state });
    if (url === "/api/attendance") return new Promise<Response>((resolve) => { respond = resolve; });
    return Response.json(info);
  }));
  render(<JudgeApp />);
  const connect = async () => {
    await screen.findByText("CS Cup");
    fireEvent.click(screen.getByRole("button", { name: /Лист вызова/ }));
    fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1234" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Подключиться" })); });
  };
  await connect();
  fireEvent.click(screen.getAllByRole("button", { name: "Найден" })[0]);
  fireEvent.click(screen.getByRole("button", { name: "Выйти" }));
  fireEvent.click(screen.getByRole("button", { name: "Выйти?" }));
  await connect();
  await act(async () => {
    respond(Response.json({ error: status === 401 ? "unauthorized" : "unknown_athlete" }, { status }));
  });
  expect(screen.getAllByRole("button", { name: "Найден" })[0]).toBeEnabled();
  expect(screen.queryByText(/Список изменился|Нет связи с ноутбуком/)).not.toBeInTheDocument();
});

test("callSheet clears AthleteInfoModal on category switch and kicks cleanly on 401", async () => {
  const { info, role, state } = callSheetFixture();
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url === "/api/join") return Response.json({ token: "cs-tok", role, state });
    if (url === "/api/attendance") return Response.json({ error: "unauthorized" }, { status: 401 });
    return Response.json(info);
  }));
  render(<JudgeApp />);
  await screen.findByText("CS Cup");
  fireEvent.click(screen.getByRole("button", { name: /Лист вызова/ }));
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1234" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Подключиться" })); });

  fireEvent.click(await screen.findByRole("button", { name: "Smirnov A." }));
  expect(await screen.findByText("Pak S.")).toBeInTheDocument();

  // Operator switches category -> athletes list no longer contains #1:Smirnov A.
  const es = await latestEventSource();
  act(() => {
    es.onmessage?.(new MessageEvent("message", {
      data: JSON.stringify({
        role,
        allowTimekeeper: true,
        state: {
          ...state,
          callSheet: [{
            category: "Cadet -45", boutNumber: 1, stage: "Final",
            redName: "Petrov K.", redClub: "Bars", redKey: "#3:Petrov K.",
            blueName: "Sidorov M.", blueClub: "Wolf", blueKey: "#4:Sidorov M.",
            onBoard: false,
          }],
          athletes: [
            { key: "#3:Petrov K.", name: "Petrov K.", club: "Bars", region: "Moscow", coach: "Lee V.", drawNumber: 1, team: false },
          ],
        },
      }),
    }));
  });
  expect(screen.queryByText("Pak S.")).not.toBeInTheDocument();

  // 401 on attendance kicks cleanly instead of showing network error
  await act(async () => {
    fireEvent.click(screen.getAllByRole("button", { name: "Найден" })[0]);
  });
  expect(await screen.findByRole("alert")).toHaveTextContent(/Арбитр освободил ваше место/);
});
