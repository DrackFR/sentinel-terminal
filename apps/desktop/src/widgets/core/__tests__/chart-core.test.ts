// SPEC-0008 §4.4.1 chart core: resampling, field joins, minor currency units; §5 resample budget.
import { describe, expect, it } from "vitest";
import { joinAsOf, joinFlow } from "../chart/core/join";
import { periodKey, resampleBars } from "../chart/core/resample";
import { allocBars, type Bars } from "../chart/core/types";
import { minorUnit, toMajorPrice } from "../data/units";

const day = (iso: string): number => Date.parse(`${iso}T00:00:00Z`) / 1000;
const N = null;

function expectCol(actual: Float64Array | undefined, expected: readonly (number | null)[]): void {
  expect(actual).toBeDefined();
  const a = actual as Float64Array;
  expect(a.length).toBe(expected.length);
  expected.forEach((e, i) => {
    if (e === null) expect(Number.isNaN(a[i]), `index ${i} should be NaN, got ${a[i]}`).toBe(true);
    else expect(a[i], `index ${i}`).toBe(e);
  });
}

function barsOf(rows: readonly (readonly [string, number | null, number | null, number | null, number | null, number | null])[]): Bars {
  const b = allocBars(rows.length);
  rows.forEach(([date, o, h, l, c, v], i) => {
    b.time[i] = day(date);
    b.open[i] = o ?? Number.NaN;
    b.high[i] = h ?? Number.NaN;
    b.low[i] = l ?? Number.NaN;
    b.close[i] = c ?? Number.NaN;
    b.volume[i] = v ?? Number.NaN;
  });
  return b;
}

// §4.4.1 resampling vector (daily input, null = missing).
const DAILY = barsOf([
  ["2026-11-02", N, N, N, 10, N],
  ["2026-11-03", N, N, N, 12, N],
  ["2026-11-09", 10, 13, 9, 11, 5],
  ["2026-11-10", 11, 12, 8, 12, 7],
  ["2026-11-11", N, N, N, N, 4],
]);

describe("periodKey (§4.4.1)", () => {
  it("W: Monday on or before the UTC date", () => {
    expect(periodKey(day("2026-11-25"), "W")).toBe(day("2026-11-23"));
    expect(periodKey(day("2026-11-29"), "W")).toBe(day("2026-11-23")); // Sunday
    expect(periodKey(day("2026-12-07"), "W")).toBe(day("2026-12-07")); // Monday
  });
  it("M: the 1st of the month", () => {
    expect(periodKey(day("2026-08-31"), "M")).toBe(day("2026-08-01"));
  });
  it("uses the UTC date of an intraday time, and NaN for a non-finite time", () => {
    expect(periodKey(day("2026-11-29") + 86_399, "W")).toBe(day("2026-11-23"));
    expect(periodKey(day("2024-02-29") + 3_600, "M")).toBe(day("2024-02-01"));
    expect(periodKey(day("1969-12-31"), "M")).toBe(day("1969-12-01"));
    expect(periodKey(day("1969-12-31"), "W")).toBe(day("1969-12-29"));
    expect(Number.isNaN(periodKey(Number.NaN, "W"))).toBe(true);
  });
  it("matches a Date-based reference over 30 years of days", () => {
    for (let t = day("2000-01-01"); t < day("2030-01-01"); t += 86_400) {
      const dt = new Date(t * 1000);
      const back = (dt.getUTCDay() + 6) % 7;
      expect(periodKey(t, "W")).toBe(t - back * 86_400);
      expect(periodKey(t, "M")).toBe(Date.UTC(dt.getUTCFullYear(), dt.getUTCMonth(), 1) / 1000);
    }
  });
});

describe("resampleBars (§4.4.1)", () => {
  it("W gives the two vector bars, with NaN kept, volume 16 and lastTime", () => {
    const w = resampleBars(DAILY, "W");
    expect(w.length).toBe(2);
    expectCol(w.time, [day("2026-11-02"), day("2026-11-09")]);
    expectCol(w.open, [N, 10]);
    expectCol(w.high, [N, 13]);
    expectCol(w.low, [N, 8]);
    expectCol(w.close, [12, 12]);
    expectCol(w.volume, [N, 16]);
    expectCol(w.lastTime, [day("2026-11-03"), day("2026-11-11")]);
  });
  it("M gives one bar 2026-11-01 (10, 13, 8, 12, 16)", () => {
    const m = resampleBars(DAILY, "M");
    expect(m.length).toBe(1);
    expectCol(m.time, [day("2026-11-01")]);
    expectCol(m.open, [10]);
    expectCol(m.high, [13]);
    expectCol(m.low, [8]);
    expectCol(m.close, [12]);
    expectCol(m.volume, [16]);
    expectCol(m.lastTime, [day("2026-11-11")]);
  });
  it("keeps a real 0 volume as 0 and an all-missing close as NaN", () => {
    const b = barsOf([
      ["2026-11-02", 1, 2, 0.5, N, 0],
      ["2026-11-03", N, N, N, N, N],
    ]);
    const w = resampleBars(b, "W");
    expectCol(w.volume, [0]);
    expectCol(w.close, [N]);
  });
  it("returns 0 bars for 0 input bars", () => {
    expect(resampleBars(allocBars(0), "W").length).toBe(0);
  });
  it("throws RangeError on non-ascending, duplicate or missing times", () => {
    const down = barsOf([
      ["2026-11-03", 1, 1, 1, 1, 1],
      ["2026-11-02", 1, 1, 1, 1, 1],
    ]);
    const dup = barsOf([
      ["2026-11-02", 1, 1, 1, 1, 1],
      ["2026-11-02", 1, 1, 1, 1, 1],
    ]);
    const nan = barsOf([["2026-11-02", 1, 1, 1, 1, 1]]);
    nan.time[0] = Number.NaN;
    expect(() => resampleBars(down, "W")).toThrow(RangeError);
    expect(() => resampleBars(dup, "M")).toThrow(RangeError);
    expect(() => resampleBars(nan, "W")).toThrow(RangeError);
  });
  it("§5 budget: 100,000 daily bars to W in < 10 ms (median of 15 after warm-up)", { retry: 1 }, () => {
    const n = 100_000;
    const b = allocBars(n);
    const t0 = day("1750-01-01");
    for (let i = 0; i < n; i++) {
      b.time[i] = t0 + i * 86_400;
      b.open[i] = 100 + (i % 17);
      b.high[i] = 110 + (i % 13);
      b.low[i] = 90 - (i % 11);
      b.close[i] = i % 97 === 0 ? Number.NaN : 100 + (i % 7);
      b.volume[i] = i % 89 === 0 ? Number.NaN : 1_000 + i;
    }
    for (let k = 0; k < 5; k++) resampleBars(b, "W");
    const runs: number[] = [];
    for (let k = 0; k < 15; k++) {
      const s = performance.now();
      resampleBars(b, "W");
      runs.push(performance.now() - s);
    }
    runs.sort((x, y) => x - y);
    const median = runs[7] as number;
    console.info(`[perf] resampleBars 100k D->W median ${median.toFixed(3)} ms`);
    expect(median).toBeLessThan(10);
  });
});

describe("field joins (§4.4.1)", () => {
  const times = [day("2026-01-02"), day("2026-01-05"), day("2026-01-06")];
  it("joinAsOf vector: [NaN, 5, 5]", () => {
    expectCol(joinAsOf(times, [{ t: day("2026-01-03"), v: 5 }]), [N, 5, 5]);
  });
  it("joinFlow vector: [1, 5, NaN]", () => {
    const pts = [
      { t: day("2026-01-04"), v: 3 }, // unsorted on purpose: points are sorted by t first
      { t: day("2026-01-01"), v: 9 },
      { t: day("2026-01-02"), v: 1 },
      { t: day("2026-01-03"), v: 2 },
    ];
    expectCol(joinFlow(times, pts), [1, 5, N]);
  });
  it("joinAsOf takes the last of equal-t points (stable sort) and NaN with no points", () => {
    const t = day("2026-01-02");
    expectCol(joinAsOf(times, [{ t, v: 1 }, { t, v: 2 }]), [2, 2, 2]);
    expectCol(joinAsOf(times, []), [N, N, N]);
  });
  it("joinFlow does not join points after the last bar and never yields 0 for an empty bar", () => {
    expectCol(joinFlow(times, [{ t: day("2026-01-07"), v: 4 }]), [N, N, N]);
    expectCol(joinFlow(times, [{ t: day("2026-01-05"), v: 0 }]), [N, 0, N]);
  });
});

describe("minorUnit (§4.4.1)", () => {
  it("matches the table (case-sensitive)", () => {
    for (const c of ["GBp", "GBX", "GBPp"]) expect(minorUnit(c)).toEqual({ ccy: "GBP", k: 0.01 });
    for (const c of ["ZAc", "ZAC"]) expect(minorUnit(c)).toEqual({ ccy: "ZAR", k: 0.01 });
    expect(minorUnit("ILA")).toEqual({ ccy: "ILS", k: 0.01 });
    expect(minorUnit("GBP")).toEqual({ ccy: "GBP", k: 1 });
    expect(minorUnit("USD")).toEqual({ ccy: "USD", k: 1 });
    expect(minorUnit("gbp")).toEqual({ ccy: "gbp", k: 1 });
    expect(minorUnit("toString")).toEqual({ ccy: "toString", k: 1 });
    expect(minorUnit(null)).toBeNull();
    expect(minorUnit("")).toBeNull();
    expect(minorUnit(undefined)).toBeNull();
  });
  it("vector: 2,345 GBp x 1,000,000 shares = 23,450,000 GBP", () => {
    const p = toMajorPrice(2345, "GBp");
    expect(p).toEqual({ value: 23.45, ccy: "GBP", k: 0.01 });
    expect((p?.value ?? Number.NaN) * 1_000_000).toBe(23_450_000);
  });
  it("toMajorPrice is null for an unknown currency or a missing price, identity for a major unit", () => {
    expect(toMajorPrice(2345, null)).toBeNull();
    expect(toMajorPrice(2345, "")).toBeNull();
    expect(toMajorPrice(Number.NaN, "GBp")).toBeNull();
    expect(toMajorPrice(0, "GBp")).toEqual({ value: 0, ccy: "GBP", k: 0.01 });
    expect(toMajorPrice(12.5, "USD")).toEqual({ value: 12.5, ccy: "USD", k: 1 });
  });
});
