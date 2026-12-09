// PR #92 review round 2, G-LINK-2: floorIndex and floor-snapped clampRange (pure link logic).
import { describe, expect, it } from "vitest";
import { clampRange, dayMid, floorIndex, linkSec, nearestIndex } from "../chart/link/logic";

const DAY = 86_400;
const utc = (y: number, m: number, d: number): number => Date.UTC(y, m, d) / 1000;

describe("floorIndex", () => {
  const T = [10, 20, 30, 40];

  it("returns the last index with times[i] <= sec", () => {
    expect(floorIndex(T, 10)).toBe(0);
    expect(floorIndex(T, 19.999)).toBe(0);
    expect(floorIndex(T, 20)).toBe(1);
    expect(floorIndex(T, 29)).toBe(1);
    expect(floorIndex(T, 39.5)).toBe(2);
    expect(floorIndex(T, 40)).toBe(3);
    expect(floorIndex(T, 1e9)).toBe(3);
  });

  it("before the data → 0; empty or non-finite → −1; one bar → 0", () => {
    expect(floorIndex(T, 9)).toBe(0);
    expect(floorIndex([], 5)).toBe(-1);
    expect(floorIndex(T, Number.NaN)).toBe(-1);
    expect(floorIndex(T, Number.POSITIVE_INFINITY)).toBe(-1);
    expect(floorIndex([7], 3)).toBe(0);
    expect(floorIndex([7], 9)).toBe(0);
  });

  it("matches a linear scan over random sorted times", () => {
    let seed = 7;
    const rnd = (): number => {
      seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648;
      return seed / 2_147_483_648;
    };
    for (let round = 0; round < 50; round++) {
      const times: number[] = [];
      let t = rnd() * 100;
      for (let i = 0; i < 1 + Math.floor(rnd() * 40); i++) {
        t += 1 + rnd() * 10;
        times.push(t);
      }
      for (let k = 0; k < 40; k++) {
        const s = (times[0] as number) - 5 + rnd() * ((times[times.length - 1] as number) - (times[0] as number) + 10);
        let want = 0;
        for (let i = 0; i < times.length; i++) if ((times[i] as number) <= s) want = i;
        expect(floorIndex(times, s)).toBe(want);
      }
    }
  });

  it("W bars (Monday midday): Thu 2024-03-07 and Fri 2024-03-08 → the week of Mon 03-04 (nearest picks the next week on Friday)", () => {
    const weeks = [utc(2024, 1, 26), utc(2024, 2, 4), utc(2024, 2, 11), utc(2024, 2, 18)].map((t) => linkSec(t, "D"));
    expect(floorIndex(weeks, dayMid(utc(2024, 2, 7)))).toBe(1);
    expect(floorIndex(weeks, dayMid(utc(2024, 2, 8)))).toBe(1);
    expect(floorIndex(weeks, dayMid(utc(2024, 2, 10)))).toBe(1);
    expect(nearestIndex(weeks, dayMid(utc(2024, 2, 8)))).toBe(2);
  });

  it("M bars (1st midday): 2024-03-21 → March", () => {
    const months = [utc(2024, 1, 1), utc(2024, 2, 1), utc(2024, 3, 1)].map((t) => linkSec(t, "D"));
    expect(floorIndex(months, dayMid(utc(2024, 2, 21)))).toBe(1);
    expect(nearestIndex(months, dayMid(utc(2024, 2, 21)))).toBe(2);
  });
});

describe("clampRange snap", () => {
  const weeks = [utc(2024, 2, 4), utc(2024, 2, 11), utc(2024, 2, 18), utc(2024, 2, 25)].map((t) => t + DAY / 2);

  it("floor snaps both ends to the week holding them; nearest stays the default", () => {
    const r = { from: utc(2024, 2, 8) + DAY / 2, to: utc(2024, 2, 22) + DAY / 2 };
    expect(clampRange(weeks, r, "floor")).toEqual({ from: weeks[0], to: weeks[2] });
    expect(clampRange(weeks, r)).toEqual({ from: weeks[1], to: weeks[3] });
  });

  it("floor: a range inside one week is null (less than one bar step)", () => {
    expect(clampRange(weeks, { from: utc(2024, 2, 12), to: utc(2024, 2, 15) }, "floor")).toBeNull();
  });
});
