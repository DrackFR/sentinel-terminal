// Relative strength index with Wilder averages (SPEC-0008 §4.4.4). Pure.
import { assertLength } from "./sma";

/**
 * RSI(n). d_i = x_i − x_{i−1}, missing when either value is missing or i = 0 (a gap is never a
 * change). Gain = max(d, 0), loss = max(−d, 0), each a Wilder average: the seed is the mean of the
 * first n non-missing values, then a = (a·(n−1) + x)/n; a missing input gives NaN and leaves the
 * state unchanged. RSI = 100 − 100/(1 + G/L); when L = 0 it is 50 if G = 0, else 100.
 * First value on gap-free input: index n.
 */
export function rsi(x: Float64Array, n: number): Float64Array {
  assertLength(n);
  const len = x.length;
  const out = new Float64Array(len).fill(Number.NaN);
  const n1 = n - 1;
  let seen = 0;
  let g = 0;
  let l = 0;
  for (let i = 1; i < len; i++) {
    const d = (x[i] as number) - (x[i - 1] as number);
    if (!Number.isFinite(d)) continue;
    const gain = d > 0 ? d : 0;
    const loss = d < 0 ? -d : 0;
    if (seen < n) {
      g += gain;
      l += loss;
      if (++seen < n) continue;
      g /= n;
      l /= n;
    } else {
      g = (g * n1 + gain) / n;
      l = (l * n1 + loss) / n;
    }
    out[i] = l === 0 ? (g === 0 ? 50 : 100) : 100 - 100 / (1 + g / l);
  }
  return out;
}
