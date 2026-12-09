// Simple moving average (SPEC-0008 §4.4.4). Pure: typed arrays in, typed arrays out.

/** Checks a window length: a positive integer, else RangeError. */
export function assertLength(n: number, name = "n"): void {
  if (!Number.isInteger(n) || n < 1) throw new RangeError(`${name} must be a positive integer (got ${String(n)})`);
}

/**
 * SMA(n): mean of the last n values. NaN during the warm-up (i < n − 1) and whenever the window
 * holds a missing (non-finite) value. Rolling sum, recomputed from scratch every n bars and after
 * every gap so rounding never drifts across a long series.
 */
export function sma(x: Float64Array, n: number): Float64Array {
  assertLength(n);
  const len = x.length;
  const out = new Float64Array(len).fill(Number.NaN);
  let sum = 0;
  let missing = 0; // missing values inside the current window
  let age = n; // bars since the last full recompute (n forces one on the first clean window)
  for (let i = 0; i < len; i++) {
    const v = x[i] as number;
    if (Number.isFinite(v)) sum += v;
    else missing++;
    if (i >= n) {
      const old = x[i - n] as number;
      if (Number.isFinite(old)) sum -= old;
      else missing--;
    }
    if (i < n - 1) continue;
    if (missing > 0) {
      age = n;
      continue;
    }
    if (++age >= n) {
      sum = 0;
      for (let j = i - n + 1; j <= i; j++) sum += x[j] as number;
      age = 0;
    }
    out[i] = sum / n;
  }
  return out;
}
