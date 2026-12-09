import { describe, expect, it } from "vitest";
import {
  barTolerance,
  clampRange,
  dayMid,
  linkSec,
  mountAction,
  mountKey,
  nearestIndex,
  nearestWithin,
  sameRange,
} from "../chart/link/logic";

const utc = (y: number, m: number, d: number, h = 0, mi = 0, s = 0): number =>
  Date.UTC(y, m - 1, d, h, mi, s) / 1000;

// Fri 2024-03-01, Mon 2024-03-04 … Fri 2024-03-08 at 00:00Z.
const days: readonly number[] = [
  utc(2024, 3, 1),
  utc(2024, 3, 4),
  utc(2024, 3, 5),
  utc(2024, 3, 6),
  utc(2024, 3, 7),
  utc(2024, 3, 8),
];
const daysF64 = Float64Array.from(days);

describe("linkSec / dayMid (§4.4.3 shared axis)", () => {
  it("linkSec adds 43,200 on D/W/M bars and keeps intraday times", () => {
    expect(linkSec(utc(2024, 3, 5), "D")).toBe(utc(2024, 3, 5, 12));
    expect(linkSec(utc(2024, 3, 5, 13), "I")).toBe(utc(2024, 3, 5, 13));
  });

  it("dayMid snaps any second of a day to its midday", () => {
    expect(dayMid(utc(2024, 3, 5))).toBe(utc(2024, 3, 5, 12));
    expect(dayMid(utc(2024, 3, 5, 23, 59, 59))).toBe(utc(2024, 3, 5, 12));
    expect(dayMid(utc(2024, 3, 5, 12))).toBe(utc(2024, 3, 5, 12));
  });

  it.each([
    ["03-05 00:00", utc(2024, 3, 5)],
    ["03-05 13:00", utc(2024, 3, 5, 13)],
    ["03-05 23:59:59", utc(2024, 3, 5, 23, 59, 59)],
  ])("nearestIndex(days + 43,200, dayMid(%s)) = 2", (_label, x) => {
    const mids = days.map((t) => t + 43_200);
    expect(nearestIndex(mids, dayMid(x))).toBe(2);
    expect(nearestIndex(Float64Array.from(mids), dayMid(x))).toBe(2);
  });
});

describe("nearestIndex (§4.4.3)", () => {
  it.each([
    ["03-05", utc(2024, 3, 5), 2],
    ["Sat 03-02", utc(2024, 3, 2), 0],
    ["Sun 03-03", utc(2024, 3, 3), 1],
    ["2000-01-01", utc(2000, 1, 1), 0],
    ["2030-01-01", utc(2030, 1, 1), 5],
  ])("days, %s (sec %i) → %i", (_label, sec, want) => {
    expect(nearestIndex(days, sec)).toBe(want);
    expect(nearestIndex(daysF64, sec)).toBe(want);
  });

  it("([0, 10], 5) → 0 (a tie goes to the earlier bar)", () => {
    expect(nearestIndex([0, 10], 5)).toBe(0);
  });
  it("([], 1) → −1", () => {
    expect(nearestIndex([], 1)).toBe(-1);
    expect(nearestIndex(new Float64Array(0), 1)).toBe(-1);
  });
  it("([7], 1000) → 0", () => {
    expect(nearestIndex([7], 1000)).toBe(0);
  });
  it("(days, NaN) → −1 and other non-finite seconds → −1", () => {
    expect(nearestIndex(days, Number.NaN)).toBe(-1);
    expect(nearestIndex(days, Number.POSITIVE_INFINITY)).toBe(-1);
    expect(nearestIndex(days, Number.NEGATIVE_INFINITY)).toBe(-1);
  });
  it("agrees with a linear scan on every bar time and midpoint", () => {
    const t = Float64Array.from({ length: 257 }, (_, i) => i * 60 + (i % 7) * 5);
    const linear = (sec: number): number => {
      let best = 0;
      for (let i = 1; i < t.length; i++) {
        if (Math.abs((t[i] as number) - sec) < Math.abs((t[best] as number) - sec)) best = i;
      }
      return best;
    };
    for (let s = -100; s < 257 * 60 + 100; s += 7) expect(nearestIndex(t, s)).toBe(linear(s));
  });
});

describe("nearestWithin (§4.4.3)", () => {
  it("days: 03-08 + 6 h → 5; 03-09 → −1", () => {
    expect(nearestWithin(days, utc(2024, 3, 8, 6))).toBe(5);
    expect(nearestWithin(days, utc(2024, 3, 9))).toBe(-1);
    expect(nearestWithin(daysF64, utc(2024, 3, 8, 6))).toBe(5);
    expect(nearestWithin(daysF64, utc(2024, 3, 9))).toBe(-1);
  });
  it("[100]: 100 → 0; 101 → −1", () => {
    expect(nearestWithin([100], 100)).toBe(0);
    expect(nearestWithin([100], 101)).toBe(-1);
  });
  it("head gap: half the first spacing (±1e-6) before the first bar", () => {
    // first gap = 3 days (Fri → Mon), so half = 1.5 days.
    expect(nearestWithin(days, utc(2024, 3, 1) - 1.5 * 86_400)).toBe(0);
    expect(nearestWithin(days, utc(2024, 3, 1) - 1.5 * 86_400 - 1e-3)).toBe(-1);
  });
  it("empty times and non-finite second → −1", () => {
    expect(nearestWithin([], 1)).toBe(-1);
    expect(nearestWithin(days, Number.NaN)).toBe(-1);
  });
});

describe("clampRange (§4.4.3)", () => {
  const at = (i0: number, i1: number) => ({ from: days[i0] as number, to: days[i1] as number });

  it("{03-04, 03-07} → i0 1, i1 4", () => {
    expect(clampRange(days, { from: utc(2024, 3, 4), to: utc(2024, 3, 7) })).toEqual(at(1, 4));
  });
  it("{2023-01-01, 2025-01-01} → 0, 5", () => {
    expect(clampRange(days, { from: utc(2023, 1, 1), to: utc(2025, 1, 1) })).toEqual(at(0, 5));
  });
  it("{03-06 − 3,600 s, 2025-01-01} → 3, 5", () => {
    expect(clampRange(daysF64, { from: utc(2024, 3, 6) - 3600, to: utc(2025, 1, 1) })).toEqual(at(3, 5));
  });
  it("a reversed range gives the same result as the ordered one", () => {
    const cases = [
      { from: utc(2024, 3, 4), to: utc(2024, 3, 7) },
      { from: utc(2023, 1, 1), to: utc(2025, 1, 1) },
      { from: utc(2024, 3, 6) - 3600, to: utc(2025, 1, 1) },
    ];
    for (const r of cases) {
      expect(clampRange(days, { from: r.to, to: r.from })).toEqual(clampRange(days, r));
    }
    expect(clampRange(days, { from: utc(2024, 3, 7), to: utc(2024, 3, 4) })).toEqual(at(1, 4));
  });
  it("null for a range entirely after the data", () => {
    expect(clampRange(days, { from: utc(2030, 1, 1), to: utc(2031, 1, 1) })).toBeNull();
  });
  it("null for a range entirely before the data", () => {
    expect(clampRange(days, { from: utc(2000, 1, 1), to: utc(2001, 1, 1) })).toBeNull();
  });
  it("null for {03-05, 03-05 + 100 s}", () => {
    expect(clampRange(days, { from: utc(2024, 3, 5), to: utc(2024, 3, 5) + 100 })).toBeNull();
  });
  it("null for a one-bar series and an empty series", () => {
    expect(clampRange([days[0] as number], { from: utc(2023, 1, 1), to: utc(2025, 1, 1) })).toBeNull();
    expect(clampRange([], { from: 0, to: 1 })).toBeNull();
  });
  it("null when either end is non-finite", () => {
    expect(clampRange(days, { from: Number.NaN, to: utc(2025, 1, 1) })).toBeNull();
    expect(clampRange(days, { from: utc(2023, 1, 1), to: Number.POSITIVE_INFINITY })).toBeNull();
  });
});

describe("barTolerance / sameRange (§4.4.3)", () => {
  it("1,700 daily bars → 86,400", () => {
    const t = Float64Array.from({ length: 1700 }, (_, i) => utc(2020, 1, 1) + i * 86_400);
    expect(barTolerance(t)).toBe(86_400);
  });
  it("[1] → 60; [0, 1, 2] → 60; [] → 60", () => {
    expect(barTolerance([1])).toBe(60);
    expect(barTolerance([0, 1, 2])).toBe(60);
    expect(barTolerance([])).toBe(60);
  });
  it("sameRange: both ends within tol; two nulls are the same range", () => {
    expect(sameRange(null, null, 60)).toBe(true);
    expect(sameRange({ from: 0, to: 100 }, null, 60)).toBe(false);
    expect(sameRange(null, { from: 0, to: 100 }, 60)).toBe(false);
    expect(sameRange({ from: 0, to: 100 }, { from: 60, to: 40 }, 60)).toBe(true);
    expect(sameRange({ from: 0, to: 100 }, { from: 61, to: 100 }, 60)).toBe(false);
    expect(sameRange({ from: 0, to: 100 }, { from: 0, to: 161 }, 60)).toBe(false);
  });
});

describe("mountAction (§4.4.3)", () => {
  const key = mountKey("1Y", "D");
  const groupRange = { from: utc(2024, 3, 1), to: utc(2024, 3, 8) };

  it("key = '<range>|<interval>'", () => {
    expect(key).toBe("1Y|D");
  });
  it("publish when prevKey is defined and differs from key", () => {
    expect(mountAction(mountKey("6M", "D"), key, groupRange)).toBe("publish");
    expect(mountAction(mountKey("1Y", "W"), key, undefined)).toBe("publish");
    expect(mountAction(mountKey("1Y", "W"), key, null)).toBe("publish");
  });
  it("apply when the key is unchanged (or first mount) and the group has a range", () => {
    expect(mountAction(undefined, key, groupRange)).toBe("apply");
    expect(mountAction(key, key, groupRange)).toBe("apply");
  });
  it("none when the key is unchanged (or first mount) and the group has no range", () => {
    expect(mountAction(undefined, key, undefined)).toBe("none");
    expect(mountAction(key, key, null)).toBe("none");
  });
});
