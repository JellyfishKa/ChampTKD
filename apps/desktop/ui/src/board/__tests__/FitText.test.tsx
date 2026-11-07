import { act, render } from "@testing-library/react";
import { FitText } from "../BoardParts";

// A canvas that measures 0.6 em a character, and a box whose width the test sets.
let boxWidth = 0;
let observed: (() => void) | null = null;

beforeEach(() => {
  boxWidth = 300;
  observed = null;
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
    () =>
      ({
        font: "",
        measureText(this: { font: string }, text: string) {
          const px = Number(/(\d+(\.\d+)?)px/.exec(this.font)![1]);
          return { width: text.length * 0.6 * px };
        },
      }) as unknown as CanvasRenderingContext2D,
  );
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(() => boxWidth);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: () => void) {
        observed = callback;
      }
      observe() {}
      disconnect() {
        observed = null;
      }
    },
  );
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test("fit_text_shrinks_to_its_box_and_a_refit_without_a_box_resets_to_max", () => {
  boxWidth = 450;
  const { container } = render(<FitText text="Небывалов Илья Вымышленович" max={44} min={28} />);
  const span = container.querySelector("span")!;
  // jsdom's window is 1024 by 768: a design pixel is 0.8 px. 27 characters fit 450 px on one line at 27.7 px.
  const px = parseFloat(span.style.fontSize);
  expect(px).toBeLessThan(44 * 0.8);
  expect(px).toBeGreaterThanOrEqual(28 * 0.8);
  expect(27 * 0.6 * px).toBeLessThanOrEqual(450);
  expect(span).not.toHaveClass("board-fit-wrap");

  // The box gets wider: the observer refits, up to max.
  boxWidth = 2000;
  act(() => observed!());
  expect(span.style.fontSize).toBe(`${44 * 0.8}px`);

  // The box narrows again, then disappears (a hidden window): back to max, no stale size.
  boxWidth = 450;
  act(() => observed!());
  expect(parseFloat(span.style.fontSize)).toBeLessThan(44 * 0.8);
  boxWidth = 0;
  act(() => observed!());
  expect(span.style.fontSize).toBe("calc(44 * var(--u))");
  expect(span).not.toHaveClass("board-fit-wrap");
});

test("fit_text_wraps_at_min_and_unwraps_when_there_is_room", () => {
  boxWidth = 150;
  const { container } = render(<FitText text="Небывалов-Придуманский Илья Вымышленович" max={44} min={28} />);
  const span = container.querySelector("span")!;
  expect(span).toHaveClass("board-fit-wrap");
  boxWidth = 2000;
  act(() => observed!());
  expect(span).not.toHaveClass("board-fit-wrap");
});
