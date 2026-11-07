import { fitFont, fitLines, twoLines } from "../fitFont";

// A monospace stand-in for the browser's text width: 0.6 em a character.
const measure = (t: string, px: number) => t.length * px * 0.6;

test("fit_font_shrinks_a_40_char_name", () => {
  const name = "Небывалов-Придуманский Илья Вымышленович";
  expect(name).toHaveLength(40);
  const px = fitFont(name, 800, 44, 20, measure);
  expect(px).toBeLessThan(44);
  expect(px).toBeGreaterThanOrEqual(20);
  expect(measure(name, px)).toBeLessThanOrEqual(800);
  // As large as fits, to half a pixel.
  expect(measure(name, px + 0.5)).toBeGreaterThan(800);
});

test("fit_font_keeps_a_short_name_at_max", () => {
  expect(fitFont("Примеров Глеб", 800, 44, 20, measure)).toBe(44);
});

test("fit_font_never_goes_below_min", () => {
  expect(fitFont("Очень-очень длинная фамилия спортсмена", 100, 44, 20, measure)).toBe(20);
  expect(fitFont("Имя", 0, 44, 20, measure)).toBe(20);
});

test("a name too long for one line at min takes two, and nothing overflows", () => {
  const name = "Небывалов-Придуманский Илья Вымышленович";
  // 400 px is less than the name's 672 px at 28 px on one line.
  const fit = fitLines(name, 400, 44, 28, measure);
  expect(fit.lines).toBe(2);
  expect(fit.px).toBeGreaterThanOrEqual(28);
  const lines = twoLines(name, fit.px, 400, measure);
  expect(lines).not.toBeNull();
  for (const line of lines!) expect(measure(line, fit.px)).toBeLessThanOrEqual(400);
  expect(lines!.join(" ")).toBe(name);
});

test("a name that fits on one line at some size stays on one line", () => {
  const shrunk = fitLines("Примеров Глеб", 300, 44, 28, measure);
  expect(shrunk.lines).toBe(1);
  expect(shrunk.px).toBeCloseTo(300 / (13 * 0.6), 0);
  expect(fitLines("Примеров Глеб", 800, 44, 28, measure)).toEqual({ px: 44, lines: 1 });
});

test("a text that cannot fit two lines at min stays at min, for the ellipsis", () => {
  const fit = fitLines("Небывалов-Придуманский-Вымышленович", 200, 44, 28, measure);
  expect(fit).toEqual({ px: 28, lines: 2 });
});
