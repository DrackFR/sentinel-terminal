// Linked charts: pure logic (SPEC-0008 §4.4.3, A2 / audit P-26).
// Pure module: no DOM, no chart library. Only seconds and ranges are handled here,
// never prices or bars (S4: the link bus is not a market-data cache).
import type { ScopeClass } from "../core/types";

/** Ascending bar times in UTC epoch seconds. */
export type LinkTimes = ArrayLike<number>;

/** A visible time range in UTC epoch seconds. */
export interface LinkRange {
  readonly from: number;
  readonly to: number;
}

/** What a chart does on mount (or when its key changes), see `mountAction`. */
export type MountAction = "publish" | "apply" | "none";

const DAY_SEC = 86_400;
const HALF_DAY_SEC = 43_200;
const EDGE_EPS = 1e-6;
const MIN_TOLERANCE_SEC = 60;

/** Shared-axis second for a bar: midday UTC for D/W/M bars (scope `D`), the bar time itself intraday. */
export function linkSec(time: number, scope: ScopeClass): number {
  return scope === "D" ? time + HALF_DAY_SEC : time;
}

/** Midday UTC of the day holding `sec`; a daily receiver snaps incoming seconds with it. */
export function dayMid(sec: number): number {
  return Math.floor(sec / DAY_SEC) * DAY_SEC + HALF_DAY_SEC;
}

/**
 * Index of the nearest bar (binary search). A tie goes to the earlier bar; before the data → 0;
 * after the data → the last bar; empty `times` or non-finite `sec` → −1.
 */
export function nearestIndex(times: LinkTimes, sec: number): number {
  const n = times.length;
  if (n === 0 || !Number.isFinite(sec)) return -1;
  const last = n - 1;
  if (sec <= (times[0] as number)) return 0;
  if (sec >= (times[last] as number)) return last;
  // Invariant: times[lo] < sec < times[hi]; find the bracketing pair.
  let lo = 0;
  let hi = last;
  while (hi - lo > 1) {
    const mid = (lo + hi) >>> 1;
    if ((times[mid] as number) <= sec) lo = mid;
    else hi = mid;
  }
  const dLo = sec - (times[lo] as number);
  const dHi = (times[hi] as number) - sec;
  return dLo <= dHi ? lo : hi;
}

/**
 * Index of the last bar with `times[i] <= sec` (binary search): the period holding `sec` when the
 * times are period starts (W/M receivers). Before the data → 0; empty `times` or non-finite
 * `sec` → −1.
 */
export function floorIndex(times: LinkTimes, sec: number): number {
  const n = times.length;
  if (n === 0 || !Number.isFinite(sec)) return -1;
  if (sec < (times[0] as number)) return 0;
  let lo = 0;
  let hi = n - 1;
  if (sec >= (times[hi] as number)) return hi;
  // Invariant: times[lo] <= sec < times[hi].
  while (hi - lo > 1) {
    const mid = (lo + hi) >>> 1;
    if ((times[mid] as number) <= sec) lo = mid;
    else hi = mid;
  }
  return lo;
}

/**
 * `nearestIndex`, but −1 when `sec` lies more than half an edge gap outside the data
 * (gap = spacing of the two edge bars, 0 with a single bar; tolerance 1e-6 s).
 */
export function nearestWithin(times: LinkTimes, sec: number): number {
  const n = times.length;
  if (n === 0 || !Number.isFinite(sec)) return -1;
  const first = times[0] as number;
  const last = times[n - 1] as number;
  const headGap = n >= 2 ? (times[1] as number) - first : 0;
  const tailGap = n >= 2 ? last - (times[n - 2] as number) : 0;
  if (sec < first - headGap / 2 - EDGE_EPS) return -1;
  if (sec > last + tailGap / 2 + EDGE_EPS) return -1;
  return nearestIndex(times, sec);
}

/**
 * Clamps a range to the bars and snaps both ends to bar times (`nearest`, or `floor` = the period
 * holding each end, for W/M receivers). `null` when there are fewer than 2 bars, an end is
 * non-finite, the range does not overlap the data, or it covers less than one bar step. A
 * reversed range is reordered first.
 */
export function clampRange(times: LinkTimes, r: LinkRange, snap: "nearest" | "floor" = "nearest"): LinkRange | null {
  const n = times.length;
  if (n < 2) return null;
  if (!Number.isFinite(r.from) || !Number.isFinite(r.to)) return null;
  const a = Math.min(r.from, r.to);
  const b = Math.max(r.from, r.to);
  const first = times[0] as number;
  const last = times[n - 1] as number;
  if (b < first || a > last) return null;
  const at = snap === "floor" ? floorIndex : nearestIndex;
  const i0 = at(times, Math.max(a, first));
  const i1 = at(times, Math.min(b, last));
  if (i1 - i0 < 1) return null;
  return { from: times[i0] as number, to: times[i1] as number };
}

/** Range tolerance in seconds: max(60, mean bar spacing); 60 when n < 2. */
export function barTolerance(times: LinkTimes): number {
  const n = times.length;
  if (n < 2) return MIN_TOLERANCE_SEC;
  const span = (times[n - 1] as number) - (times[0] as number);
  return Math.max(MIN_TOLERANCE_SEC, span / (n - 1));
}

/** True when both ends are within `tol` seconds; two `null`s are the same range. */
export function sameRange(
  a: LinkRange | null | undefined,
  b: LinkRange | null | undefined,
  tol: number,
): boolean {
  if (a == null || b == null) return a == null && b == null;
  return Math.abs(a.from - b.from) <= tol && Math.abs(a.to - b.to) <= tol;
}

/** The mount key compared by `mountAction`: `'<range>|<interval>'`. */
export function mountKey(range: string, interval: string): string {
  return `${range}|${interval}`;
}

/**
 * `publish` when `prevKey` is defined and differs from `key` (the user changed range or interval
 * in this panel); otherwise `apply` when the group has a range, else `none`.
 */
export function mountAction(
  prevKey: string | undefined,
  key: string,
  groupRange: LinkRange | null | undefined,
): MountAction {
  if (prevKey !== undefined && prevKey !== key) return "publish";
  return groupRange != null ? "apply" : "none";
}
