import { useState } from "react";
import { fireEvent, render, screen } from "@testing-library/react";
import { type SecretaryDayPlan, type SecretaryDivision } from "../../api";
import { initI18n } from "../../i18n";
import { DayEstimate, defaultDayPlan } from "../DayEstimate";
import { changedRoster } from "../roster";
import { estimateDivisionTime } from "../tulTiming";

beforeEach(async () => { await initI18n("en"); });

const tulDivision: SecretaryDivision = {
  id: "3", name: "Tul", discipline: "tul", mat: 1, code: "10101", athleteCount: 2, boutCount: 1,
};

test("VK exports require a saved tournament, saved plan and current results", () => {
  const props = { divisions: [tulDivision], assignments: undefined, plan: defaultDayPlan, busy: false, onChange: vi.fn() };
  const { rerender } = render(<DayEstimate {...props} />);
  const url = screen.getByPlaceholderText("https://your-vk-bot.example.com/api/champtkd/eta");
  fireEvent.change(url, { target: { value: "https://example.com/eta" } });
  const controls = ["Copy VK JSON", "Download eta.json", "Push to VK bot"].map(text => screen.getByText(text));
  for (const control of controls) expect(control).toBeDisabled();
  rerender(<DayEstimate {...props} live planDirty />);
  for (const control of controls) expect(control).toBeDisabled();
  rerender(<DayEstimate {...props} live stale />);
  for (const control of controls) expect(control).toBeDisabled();
  rerender(<DayEstimate {...props} live />);
  for (const control of controls) expect(control).toBeEnabled();
});

function tulWith(meetings: NonNullable<SecretaryDivision["tulTiming"]>["meetings"]): SecretaryDivision {
  return { ...tulDivision, tulTiming: { meetings } };
}

test("the execution estimate uses each supplied Tul duration in seconds", () => {
  const durations = [
    ["чонджи", 27], ["дангун", 33], ["досан", 35], ["вонхе", 40], ["юльгок", 50], ["джунгун", 47],
    ["тэге", 55], ["хваранг", 45], ["чунгму", 42], ["кванге", 75], ["поун", 45], ["гэбэк", 65],
    ["ийам", 65], ["джуджан", 80], ["джуче", 85], ["самил", 45], ["юсин", 90], ["чоййонг", 70],
    ["йонге", 70], ["улдзи", 55], ["мунму", 100], ["сосан", 105], ["сэдзонг", 39], ["тонгил", 95],
  ] as const;
  for (const [name, seconds] of durations) {
    const estimate = estimateDivisionTime(tulWith([{ tuls: 1, programs: [[name]] }]), defaultDayPlan);
    expect(estimate.seconds, name).toBe(60 + seconds);
    expect(estimate.variation, name).toBeCloseTo(seconds / 10);
  }
});

test("an unchosen pattern averages the pool and two patterns share one meeting overhead", () => {
  const division = tulWith([{ tuls: 2, programs: [["Чон-Джи", "Дан-Гун"], ["До-Сан"]] }]);
  const estimate = estimateDivisionTime(division, { ...defaultDayPlan, tulOverheadSeconds: 40 });
  expect(estimate.seconds).toBe(40 + (27 + 33) / 2 + 35);
  expect(estimate.variation).toBeCloseTo(6.5);
});

test("base forms fall back without adding uncertainty to the fixed reserve", () => {
  const division = tulWith([{ tuls: 2, programs: [["Са Джу Макги"], ["Мун-Му"]] }]);
  expect(estimateDivisionTime(division, defaultDayPlan)).toEqual({
    seconds: 240 + 100,
    variation: 10,
  });
  const legacyPlan = { ...defaultDayPlan };
  delete legacyPlan.tulOverheadSeconds;
  expect(estimateDivisionTime(tulDivision, legacyPlan)).toEqual({ seconds: 240, variation: 0 });
  expect(estimateDivisionTime(tulWith([]), legacyPlan)).toEqual({ seconds: 0, variation: 0 });
});

test("execution uncertainty can overrun an otherwise adequate window", () => {
  const known = tulWith([{ tuls: 1, programs: [["Чон-Джи"]] }]);
  const plan = { ...defaultDayPlan, start: "10:00", end: "10:01", breakMinutes: 0, tulOverheadSeconds: 33 };
  const { rerender } = render(
    <DayEstimate divisions={[known]} assignments={undefined} plan={plan} busy={false} onChange={vi.fn()} />,
  );
  expect(screen.getByText("May run over time.")).toBeInTheDocument();
  expect(screen.getByText(/range 57–63 sec/)).toBeInTheDocument();
  rerender(
    <DayEstimate divisions={[known]} assignments={undefined} plan={{ ...plan, tulOverheadSeconds: 20 }} busy={false} onChange={vi.fn()} />,
  );
  expect(screen.queryByText("May run over time.")).not.toBeInTheDocument();
  expect(screen.queryByText("Runs over time.")).not.toBeInTheDocument();
});

test("different days on the same mat do not add together against one day's capacity", () => {
  render(<DayEstimate divisions={[
    { id: "1", name: "First", mat: 1, code: "10101", athleteCount: 3, boutCount: 5 },
    { id: "2", name: "Second", mat: 1, code: "20101", athleteCount: 3, boutCount: 6 },
  ]} assignments={undefined} plan={{ ...defaultDayPlan, start: "10:00", end: "10:40", breakMinutes: 0 }} busy={false} onChange={vi.fn()} />);
  expect(screen.getByText("Day 1, mat 1: 25 min")).toBeInTheDocument();
  expect(screen.getByText("Day 2, mat 1: 30 min")).toBeInTheDocument();
  expect(screen.queryByText("Runs over time.")).toBeNull();
  expect(screen.getByText(/Day 2, mat 1 needs 30 of 40/)).toBeInTheDocument();
});

test("edited codes override persisted days, and roster replacement drops obsolete codes", () => {
  render(<DayEstimate divisions={[
    { id: "1", name: "First", mat: 1, code: "10101", athleteCount: 3, boutCount: 5 },
  ]} assignments={undefined} codes={{ "1": "30101" }} plan={defaultDayPlan} busy={false} onChange={vi.fn()} />);
  expect(screen.getByText("Day 3, mat 1: 25 min")).toBeInTheDocument();
  expect(changedRoster({ name: "Cup", signups: "", categoryCodes: { "1": "30101" } }, { signupRows: [] }).categoryCodes).toBeUndefined();
});

test("clearing a numeric day field keeps a string draft without unmounting ETA, wraps times past midnight, and omits empty pace", () => {
  function Harness() {
    const [plan, setPlan] = useState<SecretaryDayPlan>({
      ...defaultDayPlan, start: "23:30", end: "23:55", breakMinutes: 0, adjustPace: false,
    });
    return (
      <DayEstimate
        divisions={[{ ...tulDivision, liveTiming: { completedAt: [1], onBoard: false } }]}
        assignments={undefined}
        plan={plan}
        busy={false}
        onChange={setPlan}
      />
    );
  }
  const { container } = render(<Harness />);
  expect(screen.getByText("Mat 1 · all events complete")).toBeInTheDocument();
  expect(container.querySelector(".secretary-pace")).toBeNull();

  const perBout = screen.getByLabelText("Per bout, min") as HTMLInputElement;
  fireEvent.change(perBout, { target: { value: "" } });
  expect(perBout.value).toBe("");
  expect(screen.getByText("Mat 1 · all events complete")).toBeInTheDocument();
  fireEvent.blur(perBout);
  expect(perBout.value).toBe("5");
});

test("a fractional draft cannot be exported as a different integer and clears on blur", () => {
  const change = vi.fn();
  render(<DayEstimate divisions={[tulDivision]} assignments={undefined} plan={defaultDayPlan}
    live busy={false} onChange={change} />);
  const perBout = screen.getByLabelText("Per bout, min");
  const download = screen.getByText("Download eta.json");
  fireEvent.change(perBout, { target: { value: "2.5" } });
  expect(perBout).toHaveValue(2.5);
  expect(change).not.toHaveBeenCalled();
  expect(download).toBeDisabled();
  fireEvent.blur(perBout);
  expect(perBout).toHaveValue(defaultDayPlan.minutesPerBout);
  expect(download).toBeEnabled();
});

test("planned finish past 23:59 wraps with (+1 d.)", () => {
  render(
    <DayEstimate
      divisions={[tulWith([{ tuls: 1, programs: [["Мун-Му"]] }])]}
      assignments={undefined}
      plan={{ ...defaultDayPlan, start: "23:58", end: "23:59", breakMinutes: 0, tulOverheadSeconds: 120 }}
      busy={false}
      onChange={vi.fn()}
    />,
  );
  expect(screen.getByText(/\(\+1 d\.\)/)).toBeInTheDocument();
});
