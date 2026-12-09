// Review round 3, items 1–2: the midnight rule and fixed calendars (shared/asof.ts).
import { describe, expect, it } from "vitest";
import { DAY_MS, dayVisible, lastVisibleDay, lastVisibleMonthEnd, lastVisibleWeekday, monthEndCalendar, visibleCount, visibleWindow, weekdayCalendar } from "../shared/asof";

const ms = (iso: string): number => Date.parse(iso);
const day = (iso: string): number => Date.parse(`${iso}T00:00:00Z`);

describe("midnight rule (a date is visible once its end ≤ as_of)", () => {
  it("a day is not visible during the day, only from the next midnight", () => {
    expect(dayVisible(day("2026-12-07"), ms("2026-12-07T21:00:00Z"))).toBe(false);
    expect(dayVisible(day("2026-12-07"), ms("2026-12-07T23:59:59.999Z"))).toBe(false);
    expect(dayVisible(day("2026-12-07"), ms("2026-12-08T00:00:00Z"))).toBe(true);
    expect(lastVisibleDay(ms("2026-12-07T21:00:00Z"))).toBe(day("2026-12-06"));
    expect(lastVisibleDay(ms("2026-12-08T00:00:00Z"))).toBe(day("2026-12-07"));
  });

  it("last visible weekday skips the weekend; last visible month end needs the month's last day to end", () => {
    expect(lastVisibleWeekday(ms("2026-12-07T21:00:00Z"))).toBe(day("2026-12-04"));
    expect(lastVisibleWeekday(ms("2026-12-08T00:00:00Z"))).toBe(day("2026-12-07"));
    expect(lastVisibleMonthEnd(ms("2026-11-30T23:00:00Z"))).toBe(day("2026-10-31"));
    expect(lastVisibleMonthEnd(ms("2026-12-01T00:00:00Z"))).toBe(day("2026-11-30"));
  });

  it("fixed calendars slice at the as_of without changing earlier dates", () => {
    const cal = weekdayCalendar(day("2026-01-01"), day("2026-12-31"));
    const a = visibleWindow(cal, ms("2026-06-15T12:00:00Z"), 20);
    const b = visibleWindow(cal, ms("2026-09-15T12:00:00Z"), 20);
    expect(cal[a.to - 1]).toBe(day("2026-06-12"));
    expect(cal[b.to - 1]).toBe(day("2026-09-14"));
    expect(a.to - a.from).toBe(20);
    expect(visibleCount(cal, day("2026-01-01"))).toBe(0);
    expect(visibleCount(cal, day("2026-01-02"))).toBe(1);
    const months = monthEndCalendar(day("2020-01-15"), day("2026-12-31"));
    expect(months[0]).toBe(day("2020-01-31"));
    expect(months.at(-1)).toBe(day("2026-12-31"));
    expect(visibleCount(months, day("2026-12-31") + DAY_MS) - visibleCount(months, day("2026-12-31") + DAY_MS - 1)).toBe(1);
  });
});
