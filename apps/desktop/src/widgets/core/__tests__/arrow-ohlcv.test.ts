// SPEC-0008 §4.4 Arrow ingestion, §4.4.1 missing values, §5 Arrow decode budget, §7 "Missing
// values" and "G: loads a 100,000-bar Arrow fixture".
import { Float64, Int64, Table, TimeUnit, Timestamp, tableFromIPC, tableToIPC, vectorFromArray } from "apache-arrow";
import { describe, expect, it } from "vitest";
import { closeOnly, decodeOhlcvArrow, encodeOhlcvArrow } from "../chart/arrow_ohlcv_adapter";
import { barsToCsv, CSV_HEADER, isoUtc } from "../chart/core/csv";
import { formatBarDate, formatVolume, legendFor, MISSING } from "../chart/core/legend";
import { resampleBars } from "../chart/core/resample";
import {
  CANDLE_TYPES,
  CLOSE_ONLY_TOOLTIP,
  effectiveChartType,
  heikinAshi,
  lastPriceRole,
  toHeikinAshiData,
  toOhlcData,
  toSeriesData,
  toValueData,
  toVolumeData,
  type ChartType,
} from "../chart/core/series";
import { allocBars, type Bars } from "../chart/core/types";

const day = (iso: string): number => Date.parse(`${iso}T00:00:00Z`) / 1000;
const ROWS = 60;
const NULL_ALL = [3, 41];
const NULL_VOL = 5;
const T0 = day("2026-09-01");

/** Source values of the fixture (null = missing). Row 7 has a real 0 volume. */
function source(): { time: number[]; cols: Record<"open" | "high" | "low" | "close" | "volume", (number | null)[]> } {
  const time: number[] = [];
  const cols = { open: [] as (number | null)[], high: [] as (number | null)[], low: [] as (number | null)[], close: [] as (number | null)[], volume: [] as (number | null)[] };
  for (let i = 0; i < ROWS; i++) {
    time.push(T0 + i * 86_400);
    const base = 100 + Math.sin(i / 3) * 5;
    const missing = NULL_ALL.includes(i);
    cols.open.push(missing ? null : +(base + 0.25).toFixed(2));
    cols.high.push(missing ? null : +(base + 1.5).toFixed(2));
    cols.low.push(missing ? null : +(base - 1.5).toFixed(2));
    cols.close.push(missing ? null : +(base + (i % 2 === 0 ? 0.75 : -0.5)).toFixed(2));
    cols.volume.push(missing || i === NULL_VOL ? null : i === 7 ? 0 : 1_000 + i * 10);
  }
  return { time, cols };
}

function barsFromSource(): Bars {
  const s = source();
  const b = allocBars(ROWS);
  for (let i = 0; i < ROWS; i++) {
    b.time[i] = s.time[i] as number;
    for (const k of ["open", "high", "low", "close", "volume"] as const) b[k][i] = s.cols[k][i] ?? Number.NaN;
  }
  return b;
}

/** The fixture built directly with apache-arrow (independent of encodeOhlcvArrow). */
function arrowFixture(): ArrayBuffer {
  const s = source();
  const table = new Table({
    timestamp_ns: vectorFromArray(s.time.map((t) => BigInt(t) * 1_000_000_000n), new Int64()),
    open: vectorFromArray(s.cols.open, new Float64()),
    high: vectorFromArray(s.cols.high, new Float64()),
    low: vectorFromArray(s.cols.low, new Float64()),
    close: vectorFromArray(s.cols.close, new Float64()),
    volume: vectorFromArray(s.cols.volume, new Float64()),
  });
  const u8 = tableToIPC(table, "stream");
  return u8.buffer.slice(u8.byteOffset, u8.byteOffset + u8.byteLength) as ArrayBuffer;
}

const COLS = ["open", "high", "low", "close", "volume"] as const;

/** Times of the whitespace items (`{ time }` and nothing else). */
const whitespaceTimes = (items: readonly object[]): number[] =>
  items.filter((it) => Object.keys(it).length === 1).map((it) => (it as { time: number }).time);

function nanIndices(a: Float64Array): number[] {
  const out: number[] = [];
  a.forEach((v, i) => {
    if (Number.isNaN(v)) out.push(i);
  });
  return out;
}

function expectFixtureBars(bars: Bars): void {
  const s = source();
  expect(bars.length).toBe(ROWS);
  for (let i = 0; i < ROWS; i++) expect(bars.time[i]).toBe(s.time[i]);
  for (const k of COLS) {
    const want = k === "volume" ? [3, 5, 41] : NULL_ALL;
    expect(nanIndices(bars[k]), k).toEqual(want);
    for (let i = 0; i < ROWS; i++) {
      const v = s.cols[k][i];
      if (v !== null && v !== undefined) expect(bars[k][i], `${k}[${i}]`).toBe(v);
    }
  }
  expect(bars.volume[7]).toBe(0); // a real 0 stays 0
}

describe("decodeOhlcvArrow (§4.4 Arrow ingestion, §4.4.1)", () => {
  it("the raw Arrow slots under the nulls hold 0, so the validity bitmap is what makes them NaN", () => {
    const t = tableFromIPC(new Uint8Array(arrowFixture()));
    const vol = t.getChild("volume");
    const close = t.getChild("close");
    expect(vol?.data[0]?.values[NULL_VOL]).toBe(0);
    expect(close?.data[0]?.values[3]).toBe(0);
    expect(vol?.get(NULL_VOL)).toBeNull();
  });

  it("nulls at rows 3 and 41 (all columns) and a null volume at row 5 decode to NaN exactly there, never 0", () => {
    expectFixtureBars(decodeOhlcvArrow(arrowFixture()));
  });

  it("encodeOhlcvArrow writes real Arrow nulls and round-trips", () => {
    const buf = encodeOhlcvArrow(barsFromSource());
    expect(buf).toBeInstanceOf(ArrayBuffer);
    const t = tableFromIPC(new Uint8Array(buf));
    expect(t.getChild("volume")?.nullCount).toBe(3);
    expect(t.getChild("open")?.nullCount).toBe(2);
    expect(t.getChild("timestamp_ns")?.nullCount).toBe(0);
    expect(t.getChild("timestamp_ns")?.get(0)).toBe(BigInt(T0) * 1_000_000_000n);
    expectFixtureBars(decodeOhlcvArrow(buf));
    expectFixtureBars(decodeOhlcvArrow(new Uint8Array(buf)));
  });

  it("non-finite values become NaN; negative and pre-1970 values survive", () => {
    const table = new Table({
      timestamp_ns: vectorFromArray([-86_400_000_000_000n, 0n, 1_799_999_999_123_456_789n], new Int64()),
      open: vectorFromArray([Number.POSITIVE_INFINITY, -2.5, 3], new Float64()),
      high: vectorFromArray([Number.NaN, 0, 3], new Float64()),
      low: vectorFromArray([Number.NEGATIVE_INFINITY, -3, 3], new Float64()),
      close: vectorFromArray([1, null, 3], new Float64()),
      volume: vectorFromArray([0, 1, null], new Float64()),
    });
    const b = decodeOhlcvArrow(tableToIPC(table, "stream"));
    expect(b.time[0]).toBe(-86_400);
    expect(b.time[1]).toBe(0);
    expect(Math.abs((b.time[2] as number) - 1_799_999_999.123_456_789)).toBeLessThan(1e-6);
    expect(nanIndices(b.open)).toEqual([0]);
    expect(nanIndices(b.high)).toEqual([0]);
    expect(nanIndices(b.low)).toEqual([0]);
    expect(nanIndices(b.close)).toEqual([1]);
    expect(nanIndices(b.volume)).toEqual([2]);
    expect(b.high[1]).toBe(0);
    expect(b.volume[0]).toBe(0);
    expect(b.open[1]).toBe(-2.5);
  });

  it("a zero-length buffer and a 0-row stream decode to 0 bars", () => {
    expect(decodeOhlcvArrow(new ArrayBuffer(0)).length).toBe(0);
    expect(decodeOhlcvArrow(encodeOhlcvArrow(allocBars(0))).length).toBe(0);
  });

  it("concatenates several record batches", () => {
    const a = barsFromSource();
    const t1 = tableFromIPC(new Uint8Array(encodeOhlcvArrow(a)));
    const both = new Table([...t1.batches, ...t1.batches]);
    const b = decodeOhlcvArrow(tableToIPC(both, "stream"));
    expect(b.length).toBe(2 * ROWS);
    expect(nanIndices(b.volume)).toEqual([3, 5, 41, ROWS + 3, ROWS + 5, ROWS + 41]);
    expect(b.close[ROWS + 2]).toBe(a.close[2]);
  });

  it("reads a Timestamp(ms) time column and a null time as NaN; a missing time column throws", () => {
    const table = new Table({
      timestamp_ns: vectorFromArray([1_000, null, 3_000], new Timestamp(TimeUnit.MILLISECOND)),
      close: vectorFromArray([1, 2, 3], new Float64()),
    });
    const b = decodeOhlcvArrow(tableToIPC(table, "stream"));
    expect(b.time[0]).toBe(1);
    expect(Number.isNaN(b.time[1])).toBe(true);
    expect(b.time[2]).toBe(3);
    const noTime = new Table({ close: vectorFromArray([1, 2], new Float64()) });
    expect(() => decodeOhlcvArrow(tableToIPC(noTime, "stream"))).toThrow(TypeError);
  });

  it("§5 budget: decodes 100,000 bars in < 8.33 ms (median of 21 after warm-up)", { retry: 1 }, () => {
    const n = 100_000;
    const b = allocBars(n);
    const t0 = day("2000-01-03");
    for (let i = 0; i < n; i++) {
      b.time[i] = t0 + i * 60;
      const c = 100 + Math.sin(i / 50) * 10;
      const gap = i % 1_000 === 3;
      b.open[i] = gap ? Number.NaN : c - 0.1;
      b.high[i] = gap ? Number.NaN : c + 0.5;
      b.low[i] = gap ? Number.NaN : c - 0.5;
      b.close[i] = gap ? Number.NaN : c;
      b.volume[i] = gap || i % 777 === 5 ? Number.NaN : 1_000 + (i % 500);
    }
    const buf = encodeOhlcvArrow(b);
    for (let k = 0; k < 5; k++) decodeOhlcvArrow(buf);
    const runs: number[] = [];
    let last: Bars = allocBars(0);
    for (let k = 0; k < 21; k++) {
      const s = performance.now();
      last = decodeOhlcvArrow(buf);
      runs.push(performance.now() - s);
    }
    runs.sort((x, y) => x - y);
    const median = runs[10] as number;
    const p95 = runs[19] as number;

    const conv: number[] = [];
    for (let k = 0; k < 7; k++) {
      const s = performance.now();
      const bars = decodeOhlcvArrow(buf);
      toSeriesData(bars, "candles");
      toVolumeData(bars);
      conv.push(performance.now() - s);
    }
    conv.sort((x, y) => x - y);
    console.info(
      `[perf] decodeOhlcvArrow 100k (${(buf.byteLength / 1e6).toFixed(2)} MB) median ${median.toFixed(3)} ms, p95 ${p95.toFixed(3)} ms; ` +
        `decode + candle/volume data items median ${(conv[3] as number).toFixed(3)} ms`,
    );
    expect(last.length).toBe(n);
    expect(nanIndices(last.close).length).toBe(100);
    expect(median).toBeLessThan(8.33);
  });
});

describe("series adapters (§4.4.1 table)", () => {
  const bars = decodeOhlcvArrow(arrowFixture());
  const timeAt = (i: number): number => bars.time[i] as number;

  it("candles / bars / hollow: whitespace items `{ time }` at rows 3 and 41", () => {
    for (const type of ["candles", "bars", "hollow"] as const) {
      const items = toSeriesData(bars, type);
      expect(items.length).toBe(ROWS);
      expect(whitespaceTimes(items)).toEqual([timeAt(3), timeAt(41)]);
      expect(items[3]).toEqual({ time: timeAt(3) });
      expect(items[0]).toEqual({ time: timeAt(0), open: bars.open[0], high: bars.high[0], low: bars.low[0], close: bars.close[0] });
    }
  });

  it("line / area / baseline: value = close, whitespace only where the close is missing", () => {
    for (const type of ["line", "area", "baseline"] as const) {
      const items = toSeriesData(bars, type);
      expect(whitespaceTimes(items)).toEqual([timeAt(3), timeAt(41)]);
      expect(items[5]).toEqual({ time: timeAt(5), value: bars.close[5] });
    }
  });

  it("a close with missing O/H/L is whitespace for candle types and drawn for value types", () => {
    const b = allocBars(2);
    b.time.set([10, 20]);
    b.close.set([5, 6]);
    b.open[1] = 5.5;
    b.high[1] = 6.5;
    expect(toOhlcData(b)).toEqual([{ time: 10 }, { time: 20 }]);
    expect(toValueData(b)).toEqual([
      { time: 10, value: 5 },
      { time: 20, value: 6 },
    ]);
  });

  it("volume: whitespace at rows 3, 5 and 41, never a zero-height bar; a real 0 stays a 0 bar", () => {
    const items = toVolumeData(bars);
    expect(whitespaceTimes(items)).toEqual([timeAt(3), timeAt(5), timeAt(41)]);
    expect(items[7]).toMatchObject({ time: timeAt(7), value: 0 });
  });

  it("volume colour role: close vs open, else vs the previous close, else neutral", () => {
    const b = allocBars(6);
    b.time.set([1, 2, 3, 4, 5, 6]);
    b.volume.fill(100);
    b.open.set([10, 10, Number.NaN, Number.NaN, Number.NaN, 7]);
    b.close.set([10, 9, 9.5, 9.5, Number.NaN, Number.NaN]);
    b.open[4] = 9;
    const roles = toVolumeData(b).map((it) => ("role" in it ? it.role : "ws"));
    // 0: c == o -> up; 1: c < o -> down; 2: open missing, 9.5 >= prev 9 -> up;
    // 3: open missing, 9.5 >= prev 9.5 -> up; 4: close missing -> neutral; 5: close missing -> neutral
    expect(roles).toEqual(["up", "down", "up", "up", "neutral", "neutral"]);
    const c = allocBars(2);
    c.time.set([1, 2]);
    c.volume.fill(1);
    c.close.set([Number.NaN, 4]);
    // bar 1: open and previous close both missing -> neutral (no older close is reached for)
    expect(toVolumeData(c).map((it) => ("role" in it ? it.role : "ws"))).toEqual(["neutral", "neutral"]);
  });

  it("Heikin-Ashi restarts after a whitespace bar: next HA open = (O + C)/2 of that bar", () => {
    const ha = heikinAshi(bars);
    expect(nanIndices(ha.open)).toEqual(NULL_ALL);
    for (const i of [0, 4, 42]) {
      expect(ha.open[i]).toBeCloseTo(((bars.open[i] as number) + (bars.close[i] as number)) / 2, 12);
    }
    const i = 10;
    expect(ha.open[i]).toBeCloseTo(((ha.open[i - 1] as number) + (ha.close[i - 1] as number)) / 2, 12);
    expect(ha.close[i]).toBeCloseTo(((bars.open[i] as number) + (bars.high[i] as number) + (bars.low[i] as number) + (bars.close[i] as number)) / 4, 12);
    expect(ha.high[i]).toBe(Math.max(bars.high[i] as number, ha.open[i] as number, ha.close[i] as number));
    expect(ha.low[i]).toBe(Math.min(bars.low[i] as number, ha.open[i] as number, ha.close[i] as number));
    expect(whitespaceTimes(toHeikinAshiData(bars))).toEqual([timeAt(3), timeAt(41)]);
  });

  it("times are UTC epoch seconds (numbers); a bar with no time yields no item", () => {
    const b = allocBars(2);
    b.time.set([Number.NaN, 50]);
    b.close.set([1, 2]);
    expect(toValueData(b)).toEqual([{ time: 50, value: 2 }]);
    for (const it of toSeriesData(bars, "candles")) expect(typeof it.time).toBe("number");
  });

  it("last-price tag role follows the last priced bar", () => {
    const b = allocBars(3);
    b.time.set([1, 2, 3]);
    b.open.set([1, 2, Number.NaN]);
    b.close.set([1, 1.5, Number.NaN]);
    expect(lastPriceRole(b)).toBe("down");
    b.close[1] = 2;
    expect(lastPriceRole(b)).toBe("up");
    expect(lastPriceRole(allocBars(0))).toBe("neutral");
  });
});

describe("close-only series (§4.4.1)", () => {
  it("a close-only fixture (no O/H/L columns) decodes with all-NaN O/H/L and opens as Line", () => {
    const src = barsFromSource();
    const bars = decodeOhlcvArrow(encodeOhlcvArrow(src, { columns: ["close", "volume"] }));
    expect(nanIndices(bars.open).length).toBe(ROWS);
    expect(nanIndices(bars.close)).toEqual(NULL_ALL);
    expect(closeOnly(bars)).toBe(true);
    for (const t of CANDLE_TYPES) expect(effectiveChartType(t, bars)).toBe("line");
    for (const t of ["line", "area", "baseline"] as ChartType[]) expect(effectiveChartType(t, bars)).toBe(t);
    expect(CANDLE_TYPES).toEqual(["candles", "bars", "hollow", "heikin-ashi"]);
    expect(CLOSE_ONLY_TOOLTIP).toBe("This series has closes only");
    expect(whitespaceTimes(toValueData(bars))).toEqual([bars.time[3], bars.time[41]]);
  });

  it("O/H/L columns present but all null are close-only too; an OHLC fixture and an empty series are not", () => {
    const src = barsFromSource();
    src.open.fill(Number.NaN);
    src.high.fill(Number.NaN);
    src.low.fill(Number.NaN);
    expect(closeOnly(decodeOhlcvArrow(encodeOhlcvArrow(src)))).toBe(true);
    const full = decodeOhlcvArrow(arrowFixture());
    expect(closeOnly(full)).toBe(false);
    expect(effectiveChartType("candles", full)).toBe("candles");
    expect(closeOnly(allocBars(0))).toBe(false);
  });
});

describe("CSV export (§4 Missing is null)", () => {
  const bars = decodeOhlcvArrow(arrowFixture());
  it("has the header and EMPTY fields for missing values", () => {
    const lines = barsToCsv(bars, 0, bars.length).split("\n");
    expect(lines[0]).toBe("time,open,high,low,close,volume");
    expect(lines[0]).toBe(CSV_HEADER);
    expect(lines.length).toBe(ROWS + 2); // header + rows + trailing ""
    expect(lines[ROWS + 1]).toBe("");
    expect(lines[1 + 3]).toBe(`${isoUtc(bars.time[3])},,,,,`);
    expect(lines[1 + 41]).toBe(`${isoUtc(bars.time[41])},,,,,`);
    expect(lines[1 + 5]).toBe(`${isoUtc(bars.time[5])},${bars.open[5]},${bars.high[5]},${bars.low[5]},${bars.close[5]},`);
    expect(lines[1 + 7]?.endsWith(",0")).toBe(true);
    expect(lines[1 + 3]).toBe("2026-09-04T00:00:00Z,,,,,");
  });
  it("exports the [from, to) slice, clamped", () => {
    const csv = barsToCsv(bars, 40, 43);
    expect(csv.split("\n").slice(1, -1).map((l) => l.split(",")[0])).toEqual([isoUtc(bars.time[40]), isoUtc(bars.time[41]), isoUtc(bars.time[42])]);
    expect(barsToCsv(bars, -5, 1).split("\n").length).toBe(3);
    expect(barsToCsv(bars, 59.5, 999).split("\n").length).toBe(3);
    expect(isoUtc(1.5)).toBe("1970-01-01T00:00:01.500Z");
    expect(isoUtc(Number.NaN)).toBe("");
  });
});

describe("crosshair legend (§4.4)", () => {
  const bars = decodeOhlcvArrow(arrowFixture());
  it("shows — for every missing value, never 0", () => {
    expect(MISSING).toBe("—");
    const l3 = legendFor(bars, 3, "D");
    expect(l3).toMatchObject({ o: MISSING, h: MISSING, l: MISSING, c: MISSING, v: MISSING, change: MISSING, changePct: MISSING });
    expect(l3?.date).toBe("Sep 04, 2026");
    const l4 = legendFor(bars, 4, "D"); // previous close missing -> no change, no fallback
    expect(l4?.change).toBe(MISSING);
    expect(l4?.c).not.toBe(MISSING);
    expect(legendFor(bars, 5, "D")?.v).toBe(MISSING);
    expect(legendFor(bars, 7, "D")?.v).toBe("0");
    expect(legendFor(bars, 60, "D")).toBeNull();
    expect(legendFor(bars, -1, "D")).toBeNull();
  });
  it("formats O H L C V and the change of the hovered bar", () => {
    const b = allocBars(2);
    b.time.set([day("2026-11-02"), day("2026-11-03")]);
    b.open.set([2300, 2340]);
    b.high.set([2350, 2360]);
    b.low.set([2290, 2330]);
    b.close.set([2320, 2345]);
    b.volume.set([213_400_000, 12_049]);
    const l = legendFor(b, 1, "D");
    expect(l).toMatchObject({ o: "2,340.00", h: "2,360.00", l: "2,330.00", c: "2,345.00", v: "12.0K", change: "+25.00", changePct: "+1.08%", role: "up" });
    expect(legendFor(b, 0, "D")?.v).toBe("213.4M");
    expect(formatVolume(999_960)).toBe("1.0M");
    expect(formatVolume(Number.NaN)).toBe(MISSING);
  });
  it("W/M labels read `Week of <Mon DD>` / `<Mon YYYY>` (UTC) and carry lastTime", () => {
    const daily = allocBars(3);
    daily.time.set([day("2026-11-09"), day("2026-11-10"), day("2026-11-11")]);
    daily.close.set([1, 2, 3]);
    const w = resampleBars(daily, "W");
    expect(legendFor(w, 0, "W")).toMatchObject({ date: "Week of Nov 09", lastDate: "Nov 11" });
    const m = resampleBars(daily, "M");
    expect(legendFor(m, 0, "M")).toMatchObject({ date: "Nov 2026", lastDate: "Nov 11" });
    expect(formatBarDate(day("2026-11-02"), "W")).toBe("Week of Nov 02");
    expect(formatBarDate(day("2026-12-01"), "M")).toBe("Dec 2026");
    expect(legendFor(daily, 0, "D")?.lastDate).toBeNull();
  });
  it("intraday labels use the exchange's IANA zone; the timestamp itself is never shifted", () => {
    const t = Date.parse("2026-12-07T15:45:00Z") / 1000;
    expect(formatBarDate(t, "1m", "America/New_York")).toBe("Dec 07, 2026 10:45");
    expect(formatBarDate(t, "5m", "America/Sao_Paulo")).toBe("Dec 07, 2026 12:45");
    expect(formatBarDate(t, "1h")).toBe("Dec 07, 2026 15:45");
    expect(formatBarDate(t, "1m", "Not/AZone")).toBe("Dec 07, 2026 15:45");
    const b = allocBars(1);
    b.time[0] = t;
    expect(legendFor(b, 0, "15m", { timeZone: "America/New_York" })?.date).toBe("Dec 07, 2026 10:45");
    expect(b.time[0]).toBe(t);
  });
});

describe("CSV export hardening (review round 2)", () => {
  it("D/W/M bars export the session date YYYY-MM-DD, never a midnight instant (D3)", async () => {
    const { barsToCsv } = await import("../chart/core/csv");
    const { allocBars } = await import("../chart/core/types");
    const b = allocBars(2);
    b.time[0] = Date.UTC(2026, 11, 4) / 1000;
    b.time[1] = Date.UTC(2026, 11, 7) / 1000;
    b.close[0] = 1;
    b.close[1] = 2;
    const daily = barsToCsv(b, 0, 2, { dateOnly: true }).split("\n");
    expect(daily[1]).toBe("2026-12-04,,,,1,");
    expect(daily[2]).toBe("2026-12-07,,,,2,");
    expect(barsToCsv(b, 0, 1).split("\n")[1]).toBe("2026-12-04T00:00:00Z,,,,1,");
  });

  it("csvText neutralises formula leads and still quotes", async () => {
    const { csvText } = await import("../chart/core/csv");
    expect(csvText("=HYPERLINK(1)")).toBe("'=HYPERLINK(1)");
    expect(csvText("+1")).toBe("'+1");
    expect(csvText("-2")).toBe("'-2");
    expect(csvText("@SUM(A1)")).toBe("'@SUM(A1)");
    expect(csvText("\tx")).toBe("'\tx");
    expect(csvText("\rx")).toBe("\"'\rx\"");
    expect(csvText('a,"b"')).toBe('"a,""b"""');
    expect(csvText("=a,b")).toBe("\"'=a,b\"");
    expect(csvText("Plain 1.5")).toBe("Plain 1.5");
    expect(csvText("−2.81%")).toBe("−2.81%");
  });
});
