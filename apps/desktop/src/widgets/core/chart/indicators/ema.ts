// Exponential moving average (SPEC-0008 §4.4.4). Pure: typed arrays in, typed arrays out.
import { assertLength } from "./sma";

/**
 * EMA(n), k = 2/(n+1). The seed is the mean of the first n non-missing values (leading and
 * seed-phase NaNs are skipped, so EMA can smooth another indicator) and is written at the index
 * of the n-th non-missing value. After the seed, e = x·k + e·(1−k). A later missing input gives
 * NaN at that index and leaves the state unchanged.
 */
export function ema(x: Float64Array, n: number): Float64Array {
  assertLength(n);
  const len = x.length;
  const out = new Float64Array(len).fill(Number.NaN);
  const k = 2 / (n + 1);
  const k1 = 1 - k;
  let seen = 0;
  let acc = 0;
  let i = 0;
  for (; i < len && seen < n; i++) {
    const v = x[i] as number;
    if (!Number.isFinite(v)) continue;
    acc += v;
    if (++seen === n) out[i] = acc / n;
  }
  if (seen < n) return out;
  let e = acc / n;
  for (; i < len; i++) {
    const v = x[i] as number;
    if (!Number.isFinite(v)) continue;
    e = v * k + e * k1;
    out[i] = e;
  }
  return out;
}
