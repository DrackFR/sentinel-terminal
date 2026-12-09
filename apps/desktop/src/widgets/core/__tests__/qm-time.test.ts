import { describe, expect, it } from "vitest";
import { DEMO_INSTANT_MS } from "../data/types";
import {
  cellText,
  changeTone,
  computeChange,
  flashDirection,
  MIC_TZ,
  pct1m,
  pct5d,
  pctChange,
  pctDay,
  pctYtd,
  range52w,
  rangePosition,
  shouldFlash,
  timeCell,
  type SessionRef,
} from "../qm/lists";

const NOW = Date.parse("2026-12-07T15:45:01Z");

describe("Time column", () => {
  it("uses the demo instant", () => {
    expect(DEMO_INSTANT_MS).toBe(NOW);
  });

  it("MIC_TZ table is exactly the spec table", () => {
    expect(MIC_TZ).toEqual({
      XNYS: "America/New_York",
      XNAS: "America/New_York",
      ARCX: "America/New_York",
      BATS: "America/New_York",
      IEXG: "America/New_York",
      BVMF: "America/Sao_Paulo",
      XLON: "Europe/London",
      XETR: "Europe/Berlin",
      XFRA: "Europe/Berlin",
      XPAR: "Europe/Paris",
      XAMS: "Europe/Amsterdam",
      XTKS: "Asia/Tokyo",
      XHKG: "Asia/Hong_Kong",
    });
  });

  it.each([
    ["XNYS", "2026-12-07T15:44:59Z", "10:44:59"],
    ["XNYS", "2026-12-04T21:00:00Z", "12/04"],
    ["XNYS", "2026-12-07T03:00:00Z", "12/06"],
    ["BVMF", "2026-12-07T13:05:00Z", "10:05:00"],
  ])("%s %s → %s", (mic, iso, shown) => {
    expect(timeCell(iso, mic, NOW)).toEqual({ text: shown });
  });

  it("any MIC with a null time → —", () => {
    for (const mic of ["XNYS", "BVMF", "XTKS", "CRYPTO", ""]) expect(timeCell(null, mic, NOW)).toEqual({ text: "—" });
    expect(timeCell(undefined, "XNYS", NOW)).toEqual({ text: "—" });
  });

  it("unparseable times → —", () => {
    for (const bad of ["", "garbage", "2026-12-07", "2026-12-07T15:44:59", "2026-13-40T99:00:00Z"]) {
      expect(timeCell(bad, "XNYS", NOW).text).toBe("—");
    }
  });

  it("crypto, FX and unknown MICs render in UTC with the UTC tooltip", () => {
    expect(timeCell("2026-12-07T15:44:59Z", "BINANCE", NOW)).toEqual({ text: "15:44:59", tooltip: "UTC" });
    expect(timeCell("2026-12-06T23:59:59Z", null, NOW)).toEqual({ text: "12/06", tooltip: "UTC" });
    expect(timeCell("2026-12-07T00:00:00+00:00", "FX", NOW)).toEqual({ text: "00:00:00", tooltip: "UTC" });
  });

  it("other exchanges and offsets", () => {
    expect(timeCell("2026-12-07T15:44:59Z", "XLON", NOW)).toEqual({ text: "15:44:59" });
    expect(timeCell("2026-12-07T15:44:59Z", "XETR", NOW)).toEqual({ text: "16:44:59" });
    // Tokyo: now is 2026-12-08 00:45 local; a 14:59Z quote is 23:59 on 12/07.
    expect(timeCell("2026-12-07T14:59:00Z", "XTKS", NOW)).toEqual({ text: "12/07" });
    expect(timeCell("2026-12-07T15:10:00Z", "XTKS", NOW)).toEqual({ text: "00:10:00" });
    expect(timeCell("2026-12-07T10:44:59-05:00", "XNYS", NOW)).toEqual({ text: "10:44:59" });
  });
});

describe("missing references and flash", () => {
  const ref: SessionRef = { prevClose: 100, close5d: null, close1m: 80, ytdBase: Number.NaN, hi52w: 150, lo52w: null };

  it("a missing reference gives null and renders —, never 0", () => {
    expect(computeChange(110, null)).toBeNull();
    expect(computeChange(null, 100)).toBeNull();
    expect(computeChange(Number.NaN, 100)).toBeNull();
    expect(computeChange(110, 100)).toBe(10);
    expect(computeChange(100, 100)).toBe(0);
    expect(pctDay(110, ref)).toBeCloseTo(10, 12);
    expect(pct5d(110, ref)).toBeNull();
    expect(pct1m(110, ref)).toBeCloseTo(37.5, 12);
    expect(pctYtd(110, ref)).toBeNull();
    expect(range52w(110, ref)).toBeNull();
    expect(pctChange(110, 0)).toBeNull();
    expect(pctDay(null, ref)).toBeNull();
    const fmt = (n: number): string => n.toFixed(2);
    for (const v of [pct5d(110, ref), pctYtd(110, ref), range52w(110, ref), computeChange(1, undefined)]) {
      expect(cellText(v, fmt)).toBe("—");
    }
    expect(cellText(0, fmt)).toBe("0.00");
  });

  it("52W range position", () => {
    expect(rangePosition(125, 100, 150)).toBe(0.5);
    expect(rangePosition(200, 100, 150)).toBe(1);
    expect(rangePosition(125, 150, 150)).toBeNull();
    expect(range52w(120, { prevClose: 1, lo52w: 100, hi52w: 200 })).toBeCloseTo(0.2, 12);
  });

  it("no flash fires when either value is missing", () => {
    expect(shouldFlash(null, 5)).toBe(false);
    expect(shouldFlash(5, null)).toBe(false);
    expect(shouldFlash(undefined, 5)).toBe(false);
    expect(shouldFlash(Number.NaN, 5)).toBe(false);
    expect(shouldFlash(5, Number.NaN)).toBe(false);
    expect(shouldFlash(null, null)).toBe(false);
    expect(shouldFlash(5, 5)).toBe(false);
    expect(shouldFlash(5, 6)).toBe(true);
    expect(flashDirection(5, 6)).toBe("up");
    expect(flashDirection(6, 5)).toBe("down");
    expect(flashDirection(null, 5)).toBeNull();
    expect(changeTone(0)).toBeNull();
    expect(changeTone(-1)).toBe("down");
    expect(changeTone(null)).toBeNull();
  });
});
