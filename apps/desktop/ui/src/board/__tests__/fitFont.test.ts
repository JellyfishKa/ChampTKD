import { fitFont } from "../fitFont";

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
