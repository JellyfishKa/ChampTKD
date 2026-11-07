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
