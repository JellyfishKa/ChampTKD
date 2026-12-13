import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import JudgeApp from "../JudgeApp";

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((ev: MessageEvent) => void) | null = null;
  onerror: (() => void) | null = null;
  url: string;
  constructor(url: string) {
    this.url = url;
    FakeEventSource.instances.push(this);
  }
  addEventListener() {}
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
  const es = FakeEventSource.instances[FakeEventSource.instances.length - 1];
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

test("lost press acknowledgements survive reconnection until the bout changes", async () => {
  const role = { kind: "judge", judge: 1 };
  const info = {
    mat: 1, tournament: "Retry Cup", deviceKind: "Manual", occupiedJudges: [],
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
  const es = FakeEventSource.instances[FakeEventSource.instances.length - 1];
  const update = (attempt: number) => act(() => {
    es.onmessage?.(new MessageEvent("message", {
      data: JSON.stringify({ role, state: { ...state, attempt }, allowTimekeeper: true }),
    }));
  });
  vi.useFakeTimers();
  fireEvent.click(button);
  await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
  expect(screen.getByText(/Без подтверждения · 1/)).toBeVisible();
  update(11);
  expect(screen.getByText(/Без подтверждения · 1/)).toBeVisible();
  let finishOld!: (response: Response) => void;
  const delayed = new Promise<Response>(resolve => { finishOld = resolve; });
  const attempts: number[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (url !== "/api/press") return Response.json(info);
    const { attempt } = JSON.parse(String(init?.body));
    attempts.push(attempt);
    return attempt === 11 ? delayed : Response.json({ ok: true });
  }));
  await act(async () => {
    fireEvent.click(button);
    fireEvent.click(button);
  });
  expect(attempts).toEqual([11]);
  update(12);
  await act(async () => { fireEvent.click(button); });
  expect(attempts).toEqual([11, 12]);
  await act(async () => {
    finishOld(Response.json({ error: "stale_attempt" }, { status: 409 }));
    await vi.advanceTimersByTimeAsync(1000);
  });
  expect(attempts).toEqual([11, 12]);
  expect(screen.queryByText(/Без подтверждения|Ожидают подтверждения/)).not.toBeInTheDocument();
  expect(button).toBeEnabled();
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
    if (url === "/api/press") presses(JSON.parse(String(init?.body)));
    return Response.json(info);
  }));
  render(<JudgeApp />);
  await screen.findByText("Clock Cup");
  fireEvent.click(screen.getByRole("button", { name: /Секундометрист/ }));
  fireEvent.change(screen.getByLabelText(/PIN-код/), { target: { value: "1111" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Подключиться" })); });
  const es = FakeEventSource.instances[FakeEventSource.instances.length - 1];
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
  fireEvent.click(screen.getByRole("button", { name: /Тренер/ }));
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Подключиться" }));
  });
  expect(await screen.findByText(/Финал/)).toBeInTheDocument();
  expect(screen.queryByText(/3rd/)).not.toBeInTheDocument();
  expect(post).toHaveBeenCalledWith(expect.objectContaining({ pin: "0321", role }));
  expect(screen.queryAllByRole("button", { name: /На месте|Нет|Вызван/ })).toHaveLength(0);
  expect(screen.getByText("На месте")).toBeVisible();
  history.replaceState(null, "", "/");
});
