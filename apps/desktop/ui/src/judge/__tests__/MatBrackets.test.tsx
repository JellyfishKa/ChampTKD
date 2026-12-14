import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import copy from "../../locales/judge-ru.json";
import { CallSheetView } from "../CallSheet";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function sheet(revision: number, readOnly = false) {
  return (
    <CallSheetView token="test-marshal" entries={[]} athletes={[]} bracket={null}
      attendance={{}} online copy={copy} readOnly={readOnly} bracketRevision={revision}
      onNotice={() => undefined} />
  );
}

function reply(id: string, ids = ["1", "2"]) {
  return new Response(JSON.stringify({
    choices: ids.map((key) => [key, "Категория " + key]),
    division: id,
    bracket: {
      category: "Категория " + id,
      rounds: [[{ number: 1, stage: "Final", state: "ready", redName: "Участник " + id, redKey: id }]],
    },
    athletes: [{ key: id, name: "Участник " + id, club: "Клуб " + id }],
    attendance: { [id]: "present" },
  }));
}

test("marshal can browse without an operator selection and receives late assignments", async () => {
  const fetcher = vi.fn(async (_url: string, options: RequestInit) => {
    const body = JSON.parse(String(options.body));
    expect(body.token).toBe("test-marshal");
    return reply(body.division ?? "1");
  });
  vi.stubGlobal("fetch", fetcher);
  const { rerender } = render(sheet(1));
  expect(fetcher).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("tab", { name: copy.callSheetV2.tabBracket }));
  const picker = await screen.findByRole("combobox", { name: copy.callSheetV2.matCategories });
  expect(screen.getByText("Участник 1")).toBeInTheDocument();
  fireEvent.change(picker, { target: { value: "2" } });
  fireEvent.click(await screen.findByText("Участник 2"));
  expect(screen.getByText("Клуб 2")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: copy.callSheetV2.close }));
  rerender(sheet(1));
  expect(fetcher).toHaveBeenCalledTimes(2);
  fetcher.mockResolvedValueOnce(reply("2", ["1", "2", "3"]));
  rerender(sheet(2));
  expect(await screen.findByRole("option", { name: "Категория 3" })).toBeInTheDocument();
  expect(picker).toHaveValue("2");
  expect(screen.getByText(copy.callSheetV2.present)).toBeInTheDocument();
});

test("late replies cannot replace a newer bracket and viewers never query the directory", async () => {
  let release!: () => void;
  const fetcher = vi.fn().mockResolvedValueOnce(reply("1"))
    .mockImplementationOnce(() => new Promise<Response>((resolve) => {
      release = () => resolve(reply("2"));
    }))
    .mockResolvedValueOnce(reply("1"));
  vi.stubGlobal("fetch", fetcher);
  const { rerender } = render(sheet(1));
  fireEvent.click(screen.getByRole("tab", { name: copy.callSheetV2.tabBracket }));
  const picker = await screen.findByRole("combobox");
  fireEvent.change(picker, { target: { value: "2" } });
  fireEvent.change(picker, { target: { value: "1" } });
  await act(async () => release());
  expect(screen.queryByText("Участник 2")).toBeNull();
  expect(screen.getByText("Участник 1")).toBeInTheDocument();
  rerender(sheet(2, true));
  expect(screen.queryByRole("combobox")).toBeNull();
  expect(screen.queryByText("Участник 1")).toBeNull();
  expect(fetcher).toHaveBeenCalledTimes(3);
});

test("marks in a pinned bracket follow live updates, not the cached reply, and carry the last seen revision", async () => {
  const notice = vi.fn();
  const fetcher = vi.fn(async (url: string, options: RequestInit) => {
    if (url === "/api/attendance") {
      return new Response(JSON.stringify({ error: "attendance_changed" }), { status: 409 });
    }
    return reply(JSON.parse(String(options.body)).division ?? "1");
  });
  vi.stubGlobal("fetch", fetcher);
  const view = (revision: number, status?: "present" | "absent") => (
    <CallSheetView token="test-marshal" entries={[]} athletes={[]} bracket={null}
      attendance={status ? { "2": status } : {}} attendanceRevisions={{ "2": revision }}
      online copy={copy} bracketRevision={5} onNotice={notice} />
  );
  const { rerender } = render(view(7, "present"));
  fireEvent.click(screen.getByRole("tab", { name: copy.callSheetV2.tabBracket }));
  const picker = await screen.findByRole("combobox");
  fireEvent.change(picker, { target: { value: "2" } });
  fireEvent.click(await screen.findByText("Участник 2"));
  const present = screen.getByRole("button", { name: copy.callSheetV2.present });
  expect(present).toHaveAttribute("aria-pressed", "true");
  rerender(view(8));
  expect(present).toHaveAttribute("aria-pressed", "false");
  expect(screen.getByText(copy.callSheetV2.statusNone)).toBeVisible();
  rerender(view(9, "absent"));
  expect(picker).toHaveValue("2");
  const absent = screen.getByRole("button", { name: copy.callSheetV2.absent });
  expect(absent).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(absent);
  expect(await screen.findByRole("alert")).toHaveTextContent(copy.attendanceChanged);
  expect(fetcher).toHaveBeenCalledTimes(3);
  expect(JSON.parse(String(fetcher.mock.calls[2][1].body))).toEqual({
    token: "test-marshal", key: "2", status: null, revision: 9, bracketRevision: 5,
  });
  expect(absent).toHaveAttribute("aria-pressed", "true");
});
