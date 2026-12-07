import { act, fireEvent, render, screen } from "@testing-library/react";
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
            boutOnBoard: true,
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

  const plusTwoButtons = screen.getAllByRole("button", { name: "+2" });
  await act(async () => {
    fireEvent.click(plusTwoButtons[0]); // Red +2
  });

  const pressCall = fetchMock.mock.calls.find(([u]) => u === "/api/press");
  expect(pressCall).toBeTruthy();
  const sent = JSON.parse(String(pressCall?.[1]?.body));
  expect(sent.token).toBe("tok-judge-3");
  expect(sent.seq).toBe(1);
  expect(sent.input).toEqual({ Judge: { judge: 3, button: { Point: { side: "Red", value: 2 } } } });
});
