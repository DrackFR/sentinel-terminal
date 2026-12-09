// Point-in-time calendar rule shared by every producer of dated rows in the pack (Rule D3; review
// round 3, items 1–2). THE MIDNIGHT RULE: a calendar date (a UTC day) is visible at `as_of` only once
// its END — the next 00:00 UTC — is ≤ `as_of`. So at 2026-12-07T21:00Z the last visible day is
// 2026-12-06, and at 2026-12-08T00:00Z it is 2026-12-07. A month-end row is visible once its day has
// ended. Every series is built on a FIXED calendar from a fixed origin and then sliced at the last
// visible date, so the value at a given date never depends on the `as_of` (or the window) asked for.
// Used by the demo generators, the notebook preview, the Featured thumbnails and the WIDGETS preview.

export const DAY_MS = 86_400_000;

/** Epoch ms of an RFC 3339 instant, or `fallback` when it does not parse ("now" → `nowMs`). */
export function instantMs(asOf: string, fallback: number, nowMs: number = Date.now()): number {
  if (asOf === "now") return nowMs;
  const t = Date.parse(asOf);
  return Number.isFinite(t) ? t : fallback;
}

/** 00:00 UTC of the day containing `ms`. */
export function dayStart(ms: number): number {
  return Math.floor(ms / DAY_MS) * DAY_MS;
}

/** True when the UTC day starting at `dayStartMs` has ended by `asOfMs` (the midnight rule). */
export function dayVisible(dayStartMs: number, asOfMs: number): boolean {
  return dayStartMs + DAY_MS <= asOfMs;
}

/** 00:00 UTC of the last day visible at `asOfMs` (the day before the one containing it). */
export function lastVisibleDay(asOfMs: number): number {
  return dayStart(asOfMs) - DAY_MS;
}

/** The last weekday (Mon–Fri) visible at `asOfMs`. */
export function lastVisibleWeekday(asOfMs: number): number {
  let d = lastVisibleDay(asOfMs);
  for (;;) {
    const wd = new Date(d).getUTCDay();
    if (wd !== 0 && wd !== 6) return d;
    d -= DAY_MS;
  }
}

/** The last month-end day visible at `asOfMs`. */
export function lastVisibleMonthEnd(asOfMs: number): number {
  const last = lastVisibleDay(asOfMs);
  const d = new Date(last);
  const end = Date.UTC(d.getUTCFullYear(), d.getUTCMonth() + 1, 0);
  return end <= last ? end : Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), 0);
}

/**
 * The number of leading dates of an ascending calendar (day starts, epoch ms) that are visible at
 * `asOfMs`: `calendar.slice(0, visibleCount(…))` is the point-in-time history.
 */
export function visibleCount(calendar: readonly number[], asOfMs: number): number {
  let lo = 0;
  let hi = calendar.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (dayVisible(calendar[mid] ?? Number.POSITIVE_INFINITY, asOfMs)) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/**
 * The index window `[from, to)` of the last `n` visible dates of an ascending calendar (fewer when
 * the history is shorter; empty when nothing is visible yet).
 */
export function visibleWindow(calendar: readonly number[], asOfMs: number, n: number): { from: number; to: number } {
  const to = visibleCount(calendar, asOfMs);
  return { from: Math.max(0, to - Math.max(0, n)), to };
}

/** Weekdays (Mon–Fri, 00:00 UTC) from `originMs` through `untilMs` inclusive: a fixed calendar. */
export function weekdayCalendar(originMs: number, untilMs: number): number[] {
  const out: number[] = [];
  for (let t = dayStart(originMs); t <= untilMs; t += DAY_MS) {
    const wd = new Date(t).getUTCDay();
    if (wd !== 0 && wd !== 6) out.push(t);
  }
  return out;
}

/** Month-end days (00:00 UTC) from the month of `originMs` through `untilMs` inclusive: a fixed calendar. */
export function monthEndCalendar(originMs: number, untilMs: number): number[] {
  const o = new Date(originMs);
  const out: number[] = [];
  for (let k = 0; ; k += 1) {
    const t = Date.UTC(o.getUTCFullYear(), o.getUTCMonth() + k + 1, 0);
    if (t > untilMs) break;
    out.push(t);
  }
  return out;
}
