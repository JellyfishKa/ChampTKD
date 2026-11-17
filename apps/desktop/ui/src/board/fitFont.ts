/**
 * The largest font size, from `minPx` to `maxPx`, at which `text` fits in `boxWidth`;
 * `minPx` when nothing fits. `measure` gives the text's width at a size and must grow with it.
 * Half a pixel is close enough on a hall's screen.
 */
export function fitFont(
  text: string,
  boxWidth: number,
  maxPx: number,
  minPx: number,
  measure: (t: string, px: number) => number,
): number {
  if (measure(text, maxPx) <= boxWidth) return maxPx;
  let lo = minPx;
  let hi = maxPx;
  if (measure(text, lo) > boxWidth) return minPx;
  while (hi - lo > 0.25) {
    const mid = (lo + hi) / 2;
    if (measure(text, mid) <= boxWidth) lo = mid;
    else hi = mid;
  }
  return lo;
}

export interface Fit {
  px: number;
  lines: 1 | 2;
}

/**
 * The text cut into two lines between words, each no wider than `boxWidth` at `px`; `null` when
 * no cut fits. The cut is the browser's: as many words on the first line as fit.
 */
export function twoLines(
  text: string,
  px: number,
  boxWidth: number,
  measure: (t: string, px: number) => number,
): [string, string] | null {
  const words = text.split(" ");
  for (let n = words.length - 1; n >= 1; n--) {
    const first = words.slice(0, n).join(" ");
    if (measure(first, px) > boxWidth) continue;
    const second = words.slice(n).join(" ");
    return measure(second, px) <= boxWidth ? [first, second] : null;
  }
  return null;
}

/**
 * One line shrunk from `maxPx` down to `minPx`; a text still too wide at `minPx` takes two lines,
 * as large as they fit up to `maxPx`. Past two lines at `minPx` the second line is cut (the
 * caller shows an ellipsis).
 */
export function fitLines(
  text: string,
  boxWidth: number,
  maxPx: number,
  minPx: number,
  measure: (t: string, px: number) => number,
): Fit {
  const one = fitFont(text, boxWidth, maxPx, minPx, measure);
  if (measure(text, one) <= boxWidth) return { px: one, lines: 1 };
  const fitsTwo = (px: number) => twoLines(text, px, boxWidth, measure) !== null;
  if (!fitsTwo(minPx)) return { px: minPx, lines: 2 };
  if (fitsTwo(maxPx)) return { px: maxPx, lines: 2 };
  let lo = minPx;
  let hi = maxPx;
  while (hi - lo > 0.25) {
    const mid = (lo + hi) / 2;
    if (fitsTwo(mid)) lo = mid;
    else hi = mid;
  }
  return { px: lo, lines: 2 };
}
