import { render } from "@testing-library/react";
import { initI18n } from "../../i18n";
import type { MatCommand, OperatorView } from "../../lib/view";
import { OperatorPanels } from "../OperatorScreen";
import bracketJson from "../../fixtures/operator-bracket.json";

const { renders } = vi.hoisted(() => ({ renders: vi.fn() }));

// The bracket's own tree under a Profiler, inside the same memo as the real one: the Profiler
// reports only when the memo lets the bracket render.
vi.mock("../Bracket", async (importOriginal) => {
  const real = await importOriginal<typeof import("../Bracket")>();
  const { memo, Profiler } = await import("react");
  type Props = Parameters<typeof real.BracketTree>[0];
  const Profiled = (props: Props) => (
    <Profiler id="bracket" onRender={renders}>
      <real.BracketTree {...props} />
    </Profiler>
  );
  return { ...real, Bracket: memo(Profiled, real.sameBracket) };
});

vi.mock("../../api", async (importActual) => {
  const actual = await importActual<typeof import("../../api")>();
  return { ...actual, logUiError: vi.fn() };
});

beforeAll(async () => {
  await initI18n("ru");
});

/** A new view from the mat: every object new, as the shell's events bring them. */
const fresh = (view: OperatorView): OperatorView => JSON.parse(JSON.stringify(view));

test("a view that changes nothing in the bracket does not render it again", () => {
  const view = bracketJson as unknown as OperatorView;
  const send = vi.fn<(cmd: MatCommand) => Promise<void>>().mockResolvedValue();
  const { rerender } = render(<OperatorPanels view={fresh(view)} send={send} />);
  const first = renders.mock.calls.length;
  expect(first).toBeGreaterThan(0);

  const other = fresh(view);
  other.divisions[0] = { ...other.divisions[0], played: other.divisions[0].played + 1 };
  other.resultsBehind += 1;
  rerender(<OperatorPanels view={other} send={send} />);
  rerender(<OperatorPanels view={fresh(other)} send={send} />);
  expect(renders.mock.calls.length).toBe(first);

  // A change in the bracket itself does render it.
  const changed = fresh(other);
  const cell = changed.selectedDivision!.bracket!.rounds[0][0];
  cell.red = { ...cell.red!, club: "Другой клуб" };
  rerender(<OperatorPanels view={changed} send={send} />);
  expect(renders.mock.calls.length).toBe(first + 1);
});
