// Field joins onto bar times (SPEC-0008 §4.4.1). No v1 consumer (Q8): only chart/core/** and
// __tests__/** may import this module. Pure. Where nothing lands the result is NaN, never 0.

export interface JoinPoint {
  /** UTC epoch seconds. */
  readonly t: number;
  readonly v: number;
}

/** Points stably sorted by `t` (the input is not mutated). */
function sortedPoints(points: readonly JoinPoint[]): JoinPoint[] {
  return points.slice().sort((a, b) => a.t - b.t);
}

/** Number of sorted points with `t <= x`. */
function upperBound(pts: readonly JoinPoint[], x: number): number {
  let lo = 0;
  let hi = pts.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if ((pts[mid] as JoinPoint).t <= x) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** Per bar time: the value of the last point with `point.t <= time`; NaN before the first point. */
export function joinAsOf(times: ArrayLike<number>, points: readonly JoinPoint[]): Float64Array {
  const pts = sortedPoints(points);
  const out = new Float64Array(times.length).fill(Number.NaN);
  for (let i = 0; i < times.length; i++) {
    const idx = upperBound(pts, times[i] as number) - 1;
    if (idx >= 0) out[i] = (pts[idx] as JoinPoint).v;
  }
  return out;
}

/**
 * Per bar: bar i > 0 sums the points with `times[i-1] < t <= times[i]`; bar 0 sums only the
 * points with `t === times[0]`. A bar where no (non-NaN) point lands is NaN, never 0. Points
 * before the first bar (other than at its time) and after the last bar are not joined.
 */
export function joinFlow(times: ArrayLike<number>, points: readonly JoinPoint[]): Float64Array {
  const pts = sortedPoints(points);
  const n = times.length;
  const out = new Float64Array(n).fill(Number.NaN);
  for (let i = 0; i < n; i++) {
    const hiT = times[i] as number;
    let start: number;
    if (i === 0) {
      start = upperBound(pts, hiT);
      while (start > 0 && (pts[start - 1] as JoinPoint).t === hiT) start--;
    } else {
      start = upperBound(pts, times[i - 1] as number);
    }
    const end = upperBound(pts, hiT);
    let sum = Number.NaN;
    for (let j = start; j < end; j++) {
      const v = (pts[j] as JoinPoint).v;
      if (v === v) sum = sum === sum ? sum + v : v;
    }
    out[i] = sum;
  }
  return out;
}
