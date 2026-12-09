// Point-in-time calendar helpers for the sample-app generators (Rule D3; review round 3, items 1–2).
// Every generator builds its series on a FIXED calendar from a fixed origin, with a seeded stream
// that never depends on `as_of`, a window or a window-selecting param, and then slices it at the last
// date visible at `as_of` under THE MIDNIGHT RULE of `shared/asof.ts` (a date is visible only once
// its day has ended). So the value at a given date is the same for every `as_of` that sees it, and no
// row is ever dated on a day that has not ended yet.
import { DAY_MS, instantMs, lastVisibleMonthEnd, lastVisibleWeekday, monthEndCalendar, visibleCount, weekdayCalendar } from "../../shared/asof";
import { dayMs } from "../arrow";
import { DEMO_AS_OF } from "../universe";

export const DAY = DAY_MS;

/** Epoch ms of a run `as_of` (RFC 3339; "now" and unparsable values fall back to the demo as-of). */
export function asOfMs(asOf: string): number {
  const demo = Date.parse(DEMO_AS_OF);
  return instantMs(asOf, demo, demo);
}

/** Every weekday from `originMs` that is visible at `as_of` (the fixed daily calendar, sliced). */
export function visibleWeekdays(originMs: number, asOf: string): number[] {
  return weekdayCalendar(originMs, lastVisibleWeekday(asOfMs(asOf)));
}

/** Every month end from the month of `originMs` that is visible at `as_of`. */
export function visibleMonthEnds(originMs: number, asOf: string): number[] {
  return monthEndCalendar(originMs, lastVisibleMonthEnd(asOfMs(asOf)));
}

/**
 * Month ends from the month of `originMs` whose value is RELEASED by `as_of`: the release day (month
 * end + `lagDays`) must have ended. Returns the whole fixed calendar's visible prefix.
 */
export function releasedMonthEnds(originMs: number, lagDays: number, asOf: string): number[] {
  const t = asOfMs(asOf);
  const cal = monthEndCalendar(originMs, t);
  return cal.slice(0, visibleCount(cal.map((m) => m + lagDays * DAY), t));
}

/**
 * The index window `[from, to)` of an ascending calendar between two ISO dates (inclusive). An
 * unparsable bound is open. The calendar is already cut at `as_of`, so the window never passes it;
 * its start never moves with `as_of` (a window is a selection, not a length).
 */
export function dateWindow(calendar: readonly number[], startIso: string, endIso: string): { from: number; to: number } {
  const s = dayMs(startIso);
  const e = dayMs(endIso);
  let from = 0;
  while (from < calendar.length && Number.isFinite(s) && (calendar[from] ?? 0) < s) from += 1;
  let to = calendar.length;
  while (to > from && Number.isFinite(e) && (calendar[to - 1] ?? 0) > e) to -= 1;
  return { from, to };
}

/** Calendar month number (year × 12 + month) of an epoch-ms date. */
export function monthIndex(ms: number): number {
  const d = new Date(ms);
  return d.getUTCFullYear() * 12 + d.getUTCMonth();
}

/** English ordinal: 1st, 2nd, 3rd, 4th, 11th, 12th, 13th, 21st, 92nd, 101st … */
export function ordinal(n: number): string {
  const k = Math.abs(Math.trunc(n));
  const tens = k % 100;
  const suffix = tens >= 11 && tens <= 13 ? "th" : k % 10 === 1 ? "st" : k % 10 === 2 ? "nd" : k % 10 === 3 ? "rd" : "th";
  return `${Math.trunc(n)}${suffix}`;
}
