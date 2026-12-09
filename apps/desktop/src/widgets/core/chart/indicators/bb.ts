// Bollinger Bands and population standard deviation (SPEC-0008 §4.4.4). Pure.
import { assertLength, sma } from "./sma";

/**
 * Population standard deviation √(Σ(x − mean)²/n) over the last n values. NaN during the warm-up
 * and whenever the window holds a missing value. Rolling sums of (x − K) with the anchor K reset
 * to a window value (and the sums recomputed) every n bars and after every gap, so the result keeps
 * full precision for prices far from zero.
 */
export function stdevPop(x: Float64Array, n: number): Float64Array {
  assertLength(n);
  const len = x.length;
  const out = new Float64Array(len).fill(Number.NaN);
  let anchor = 0;
  let s1 = 0;
  let s2 = 0;
  let missing = 0;
  let age = n;
  for (let i = 0; i < len; i++) {
    const v = x[i] as number;
    if (Number.isFinite(v)) {
      const d = v - anchor;
      s1 += d;
      s2 += d * d;
    } else missing++;
    if (i >= n) {
      const old = x[i - n] as number;
      if (Number.isFinite(old)) {
        const d = old - anchor;
        s1 -= d;
        s2 -= d * d;
      } else missing--;
    }
    if (i < n - 1) continue;
    if (missing > 0) {
      age = n;
      continue;
    }
    if (++age >= n) {
      anchor = v;
      s1 = 0;
      s2 = 0;
      for (let j = i - n + 1; j <= i; j++) {
        const d = (x[j] as number) - anchor;
        s1 += d;
        s2 += d * d;
      }
      age = 0;
    }
    const m = s1 / n;
    const variance = s2 / n - m * m;
    out[i] = variance > 0 ? Math.sqrt(variance) : 0;
  }
  return out;
}

export interface BollingerBands {
  readonly mid: Float64Array;
  readonly upper: Float64Array;
  readonly lower: Float64Array;
}

/** BB(n, k): mid = SMA(n); upper/lower = mid ± k·σ with σ the population deviation of the same window. */
export function bollinger(x: Float64Array, n: number, k: number): BollingerBands {
  if (!Number.isFinite(k)) throw new RangeError(`k must be finite (got ${String(k)})`);
  const mid = sma(x, n);
  const sd = stdevPop(x, n);
  const len = x.length;
  const upper = new Float64Array(len);
  const lower = new Float64Array(len);
  for (let i = 0; i < len; i++) {
    const m = mid[i] as number;
    const w = k * (sd[i] as number);
    upper[i] = m + w;
    lower[i] = m - w;
  }
  return { mid, upper, lower };
}
