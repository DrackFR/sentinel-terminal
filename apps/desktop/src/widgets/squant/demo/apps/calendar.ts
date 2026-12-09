// Point-in-time calendar helpers for the sample-app generators (Rule D3): every generator derives
// its calendar from the run's `as_of` and never emits a row dated after it.
import { dayMs } from "../arrow";
import { DEMO_AS_OF } from "../universe";
import { isoDate } from "./series";

const DAY = 86_400_000;

/** Epoch ms of an RFC 3339 `as_of` (an unparsable value falls back to the demo as-of). */
export function asOfMs(asOf: string): number {
  const t = Date.parse(asOf);
  return Number.isFinite(t) ? t : Date.parse(DEMO_AS_OF);
}

/** UTC calendar date (YYYY-MM-DD) of `as_of`. */
export function asOfIso(asOf: string): string {
  return isoDate(asOfMs(asOf));
}

/** `n` month-end dates (epoch ms, ascending) ending at the last month end ≤ `limitMs`. */
export function monthEndsUpTo(limitMs: number, n: number): number[] {
  const d = new Date(limitMs);
  let y = d.getUTCFullYear();
  let m = d.getUTCMonth();
  // The current month's end counts only once it has passed.
  if (Date.UTC(y, m + 1, 0) > limitMs) m -= 1;
  const out: number[] = [];
  for (let i = n - 1; i >= 0; i -= 1) out.push(Date.UTC(y, m - i + 1, 0));
  return out;
}

/** Month ends (ascending) from the month of `startIso` through the last one ≤ `limitMs`. */
export function monthEndsBetween(startIso: string, limitMs: number): number[] {
  const s = new Date(dayMs(startIso));
  const out: number[] = [];
  for (let k = 0; k < 2400; k += 1) {
    const t = Date.UTC(s.getUTCFullYear(), s.getUTCMonth() + k + 1, 0);
    if (t > limitMs) break;
    out.push(t);
  }
  return out;
}

/** Calendar month number (year × 12 + month) of an epoch-ms date. */
export function monthIndex(ms: number): number {
  const d = new Date(ms);
  return d.getUTCFullYear() * 12 + d.getUTCMonth();
}

/**
 * A [start, end] date window clamped to `as_of`: `end` never passes the as-of date and, when it is
 * pulled back, `start` moves with it so the window keeps its length (and stays ≤ end).
 */
export function clampWindow(startIso: string, endIso: string, asOf: string): { start: string; end: string } {
  const limit = dayMs(asOfIso(asOf));
  const s0 = Number.isFinite(dayMs(startIso)) ? dayMs(startIso) : limit - 365 * DAY;
  const e0 = Number.isFinite(dayMs(endIso)) ? dayMs(endIso) : limit;
  const len = Math.max(30 * DAY, e0 - s0);
  const end = Math.min(e0, limit);
  const start = end < e0 ? end - len : Math.min(s0, end - 30 * DAY);
  return { start: isoDate(start), end: isoDate(end) };
}

/** English ordinal: 1st, 2nd, 3rd, 4th, 11th, 12th, 13th, 21st, 92nd, 101st … */
export function ordinal(n: number): string {
  const k = Math.abs(Math.trunc(n));
  const tens = k % 100;
  const suffix = tens >= 11 && tens <= 13 ? "th" : k % 10 === 1 ? "st" : k % 10 === 2 ? "nd" : k % 10 === 3 ? "rd" : "th";
  return `${Math.trunc(n)}${suffix}`;
}

export { DAY };
