// SPEC-0008 §4.4.4 / §5 / §7 "Indicators (A2)": registry, hand vectors, gaps, edge cases, perf.
import { describe, expect, it } from "vitest";
import type { Bars } from "../chart/core/types";
import { INTERVALS, scopeOf } from "../chart/core/types";
import { bollinger, stdevPop } from "../chart/indicators/bb";
import { ema } from "../chart/indicators/ema";
import { macd } from "../chart/indicators/macd";
import type { IndicatorId } from "../chart/indicators/registry";
import {
  INDICATOR_IDS,
  INDICATOR_REGISTRY,
  VWAP_INTRADAY_TOOLTIP,
  computeIndicator,
  defaultParams,
  getIndicator,
  indicatorAvailability,
  outputWarmup,
  validateParams,
} from "../chart/indicators/registry";
import { rsi } from "../chart/indicators/rsi";
import { sma } from "../chart/indicators/sma";
import { volumeBars } from "../chart/indicators/volume";
import { sessionKeys, vwap } from "../chart/indicators/vwap";

const E = Number.NaN; // ∅
const f64 = (a: readonly number[]): Float64Array => Float64Array.from(a);
const print = (s: string): void => {
  (globalThis as unknown as { process: { stdout: { write(x: string): boolean } } }).process.stdout.write(s);
};

function expectVector(got: Float64Array, exp: readonly number[], tol = 1e-12): void {
  expect(got.length).toBe(exp.length);
  exp.forEach((e, i) => {
    const g = got[i] as number;
    if (Number.isNaN(e)) expect(Number.isNaN(g), `index ${i}: expected NaN, got ${g}`).toBe(true);
    else {
      expect(Number.isNaN(g), `index ${i}: expected ${e}, got NaN`).toBe(false);
      expect(Math.abs(g - e), `index ${i}: expected ${e}, got ${g}`).toBeLessThanOrEqual(tol);
    }
  });
}

function firstFinite(a: Float64Array): number {
  for (let i = 0; i < a.length; i++) if (Number.isFinite(a[i] as number)) return i;
  return -1;
}

/** Gap-free intraday bars: oscillating closes, volume > 0, one-minute steps. */
function gapFreeBars(len: number): Bars {
  const time = new Float64Array(len);
  const open = new Float64Array(len);
  const high = new Float64Array(len);
  const low = new Float64Array(len);
  const close = new Float64Array(len);
  const volume = new Float64Array(len);
  let c = 100;
  for (let i = 0; i < len; i++) {
    time[i] = 1_780_000_000 + i * 60;
    const o = c;
    c = o + Math.sin(i * 0.37) * 1.3 + Math.cos(i * 0.11) * 0.7;
    open[i] = o;
    close[i] = c;
    high[i] = Math.max(o, c) + 0.25;
    low[i] = Math.min(o, c) - 0.25;
    volume[i] = 1000 + ((i * 7919) % 5000);
  }
  return { length: len, time, open, high, low, close, volume };
}

const MACD_LINE = [E, E, E, 1 / 6, -19 / 90, 49 / 1350, 6941 / 20250, 175969 / 303750, 3366221 / 4556250, 20983489 / 68343750];
const MACD_SIGNAL = [
  E,
  E,
  E,
  E,
  -1 / 45,
  34 / 2025,
  7111 / 30375,
  70508 / 151875,
  4423841 / 6834375,
  43102694 / 102515625,
];
const MACD_HIST = [
  E,
  E,
  E,
  E,
  -17 / 90,
  79 / 4050,
  6601 / 60750,
  11651 / 101250,
  1250981 / 13668750,
  -23254921 / 205031250,
];

describe("indicator registry (§4.4.4)", () => {
  it("has exactly the seven v1 entries, in order", () => {
    expect(INDICATOR_IDS).toEqual(["SMA", "EMA", "BB", "VWAP", "Volume", "RSI", "MACD"]);
    expect(INDICATOR_REGISTRY).toHaveLength(7);
  });

  it("carries the §4.4.4 panes, params (default, bounds, int) and outputs", () => {
    const shape = Object.fromEntries(
      INDICATOR_REGISTRY.map((d) => [
        d.id,
        {
          pane: d.pane,
          params: d.params.map((q) => [q.key, q.def, q.min, q.max, q.int]),
          outputs: d.outputs.map((o) => [o.key, o.style, o.dashed === true]),
          levels: d.levels ?? null,
        },
      ]),
    );
    expect(shape).toEqual({
      SMA: { pane: "price", params: [["n", 20, 1, 1000, true]], outputs: [["sma", "line", false]], levels: null },
      EMA: { pane: "price", params: [["n", 9, 1, 1000, true]], outputs: [["ema", "line", false]], levels: null },
      BB: {
        pane: "price",
        params: [
          ["n", 20, 2, 500, true],
          ["k", 2, 0.1, 10, false],
        ],
        outputs: [
          ["mid", "line", true],
          ["upper", "line", false],
          ["lower", "line", false],
        ],
        levels: null,
      },
      VWAP: { pane: "price", params: [], outputs: [["vwap", "line", false]], levels: null },
      Volume: { pane: "own", params: [], outputs: [["volume", "histogram", false]], levels: null },
      RSI: { pane: "own", params: [["n", 14, 2, 500, true]], outputs: [["rsi", "line", false]], levels: [70, 30] },
      MACD: {
        pane: "own",
        params: [
          ["fast", 12, 1, 500, true],
          ["slow", 26, 2, 500, true],
          ["signal", 9, 1, 500, true],
        ],
        outputs: [
          ["hist", "histogram", false],
          ["macd", "line", false],
          ["signal", "line", false],
        ],
        levels: null,
      },
    });
    expect(getIndicator("BB")?.params[1]?.step).toBe(0.1);
    expect(getIndicator("VWAP")?.needs).toEqual({ hlc: true, volume: true });
    expect(getIndicator("Volume")?.needs).toEqual({ hlc: false, volume: true });
    for (const d of INDICATOR_REGISTRY) for (const o of d.outputs) expect(o.color).toMatch(/^(series-[1-8]|line)$/);
  });

  it("warm-ups hold per entry on a gap-free series (defaults and other params)", () => {
    const bars = gapFreeBars(700);
    const cases: [IndicatorId, Record<string, number>, Record<string, number>][] = [
      ["SMA", {}, { sma: 19 }],
      ["SMA", { n: 1 }, { sma: 0 }],
      ["SMA", { n: 200 }, { sma: 199 }],
      ["EMA", {}, { ema: 8 }],
      ["EMA", { n: 50 }, { ema: 49 }],
      ["BB", {}, { mid: 19, upper: 19, lower: 19 }],
      ["BB", { n: 2, k: 0.1 }, { mid: 1, upper: 1, lower: 1 }],
      ["VWAP", {}, { vwap: 0 }],
      ["Volume", {}, { volume: 0 }],
      ["RSI", {}, { rsi: 14 }],
      ["RSI", { n: 2 }, { rsi: 2 }],
      ["MACD", {}, { hist: 33, macd: 25, signal: 33 }],
      ["MACD", { fast: 3, slow: 7, signal: 4 }, { hist: 9, macd: 6, signal: 9 }],
    ];
    for (const [id, params, want] of cases) {
      const full = { ...defaultParams(id), ...params };
      const out = computeIndicator(id, full, bars);
      const def = getIndicator(id);
      expect(def?.outputs.map((o) => o.key)).toEqual(Object.keys(want));
      for (const [key, idx] of Object.entries(want)) {
        const series = out[key] as Float64Array;
        expect(series.length).toBe(bars.length);
        expect(firstFinite(series), `${id} ${key}`).toBe(idx);
        expect(outputWarmup(id, full, key), `${id} ${key} outputWarmup`).toBe(idx);
        for (let i = idx; i < series.length; i++) expect(Number.isFinite(series[i] as number)).toBe(true);
      }
      expect(def?.warmup(full)).toBe(Math.max(...Object.values(want)));
    }
  });

  it("rejects MACD with fast >= slow with an inline statement", () => {
    for (const [fast, slow] of [
      [26, 26],
      [30, 26],
    ] as const) {
      const v = validateParams("MACD", { fast, slow, signal: 9 });
      expect(v.ok).toBe(false);
      if (!v.ok) expect(v.statement).toBe(`MACD Fast (${fast}) must be less than Slow (${slow}).`);
      expect(() => computeIndicator("MACD", { fast, slow, signal: 9 }, gapFreeBars(50))).toThrow(RangeError);
    }
    expect(validateParams("MACD", { fast: 25, slow: 26, signal: 9 })).toEqual({
      ok: true,
      params: { fast: 25, slow: 26, signal: 9 },
    });
  });

  it("validateParams: bounds, integers, defaults", () => {
    expect(validateParams("SMA", {})).toEqual({ ok: true, params: { n: 20 } });
    expect(validateParams("SMA", { n: 0 })).toEqual({ ok: false, statement: "SMA Length must be between 1 and 1000." });
    expect(validateParams("SMA", { n: 2.5 })).toEqual({ ok: false, statement: "SMA Length must be a whole number." });
    expect(validateParams("BB", { k: 2.5 })).toEqual({ ok: true, params: { n: 20, k: 2.5 } });
    expect(validateParams("BB", { k: 11 }).ok).toBe(false);
    expect(validateParams("RSI", { n: Number.NaN }).ok).toBe(false);
    expect(validateParams("NOPE", {}).ok).toBe(false);
  });

  it("VWAP is disabled on D/W/M with its tooltip; every other entry is always enabled", () => {
    for (const iv of INTERVALS) {
      const a = indicatorAvailability("VWAP", iv);
      if (scopeOf(iv) === "D") expect(a).toEqual({ enabled: false, tooltip: "VWAP needs intraday bars" });
      else expect(a).toEqual({ enabled: true });
      for (const id of INDICATOR_IDS) if (id !== "VWAP") expect(indicatorAvailability(id, iv)).toEqual({ enabled: true });
    }
    expect(["D", "W", "M"].map((iv) => indicatorAvailability("VWAP", iv as "D").enabled)).toEqual([false, false, false]);
    expect(VWAP_INTRADAY_TOOLTIP).toBe("VWAP needs intraday bars");
  });
});

describe("hand vectors (§4.4.4, 1e-12)", () => {
  const C = f64([10, 11, 12, 11, 10, 11, 12, 13, 14, 13]);

  it("SMA(3)", () => expectVector(sma(C, 3), [E, E, 11, 34 / 3, 11, 32 / 3, 11, 12, 13, 40 / 3]));

  it("EMA(3)", () => expectVector(ema(C, 3), [E, E, 11, 11, 21 / 2, 43 / 4, 91 / 8, 195 / 16, 419 / 32, 835 / 64]));

  it("BB(3, 2)", () => {
    const sd = stdevPop(C, 3);
    expectVector(
      sd.map((s) => s * s),
      [E, E, 2 / 3, 2 / 9, 2 / 3, 2 / 9, 2 / 3, 2 / 3, 2 / 3, 2 / 9],
    );
    const bb = bollinger(C, 3, 2);
    expectVector(bb.mid, [E, E, 11, 34 / 3, 11, 32 / 3, 11, 12, 13, 40 / 3]);
    // The spec prints these to 12 decimals.
    expect(Math.abs((bb.upper[2] as number) - 12.632993161855)).toBeLessThanOrEqual(1e-12);
    expect(Math.abs((bb.lower[2] as number) - 9.367006838145)).toBeLessThanOrEqual(1e-12);
    expect(Math.abs((bb.upper[3] as number) - 12.276142374915)).toBeLessThanOrEqual(1e-12);
    expect(Math.abs((bb.lower[3] as number) - 10.390524291751)).toBeLessThanOrEqual(1e-12);
    for (const a of [bb.upper, bb.lower]) expect([a[0], a[1]].every((v) => Number.isNaN(v))).toBe(true);
  });

  it("RSI(3)", () =>
    expectVector(rsi(C, 3), [E, E, E, 200 / 3, 400 / 9, 1700 / 27, 6100 / 81, 20300 / 243, 64900 / 729, 129800 / 2187]));

  it("MACD(2, 4, 2)", () => {
    const m = macd(C, 2, 4, 2);
    expectVector(m.macd, MACD_LINE);
    expectVector(m.signal, MACD_SIGNAL);
    expectVector(m.hist, MACD_HIST);
  });

  it("registry computeIndicator reproduces the same vectors", () => {
    const time = f64([...Array(10).keys()].map((i) => i * 60));
    const bars: Bars = { length: 10, time, open: C, high: C, low: C, close: C, volume: C };
    expectVector(computeIndicator("SMA", { n: 3 }, bars)["sma"] as Float64Array, [E, E, 11, 34 / 3, 11, 32 / 3, 11, 12, 13, 40 / 3]);
    const m = computeIndicator("MACD", { fast: 2, slow: 4, signal: 2 }, bars);
    expectVector(m["macd"] as Float64Array, MACD_LINE);
    expectVector(m["signal"] as Float64Array, MACD_SIGNAL);
    expectVector(m["hist"] as Float64Array, MACD_HIST);
  });
});

describe("gaps (§4.4.4)", () => {
  const Cn = f64([10, 11, 12, E, 10, 11, 12, 13]);
  it("SMA(3)", () => expectVector(sma(Cn, 3), [E, E, 11, E, E, E, 11, 12]));
  it("EMA(3)", () => expectVector(ema(Cn, 3), [E, E, 11, E, 21 / 2, 43 / 4, 91 / 8, 195 / 16]));
  it("RSI(2): the drop across the gap is not a change", () => expectVector(rsi(Cn, 2), [E, E, 100, E, E, 100, 100, 100]));
  it("EMA skips leading NaNs so it can smooth another indicator", () =>
    expectVector(ema(f64([E, E, 10, 11, 12, 11]), 3), [E, E, E, E, 11, 11]));
  it("BB is NaN wherever its window holds a gap", () => {
    const bb = bollinger(Cn, 3, 2);
    for (const a of [bb.mid, bb.upper, bb.lower]) expect(Array.from(a, (v) => Number.isNaN(v))).toEqual([true, true, false, true, true, true, false, false]);
  });
});

describe("RSI edge cases", () => {
  it("flat -> 50", () => expectVector(rsi(f64([5, 5, 5, 5, 5]), 3), [E, E, E, 50, 50]));
  it("rising -> 100", () => expectVector(rsi(f64([1, 2, 3, 4, 5]), 3), [E, E, E, 100, 100]));
});

describe("VWAP (§4.4.4)", () => {
  const H = f64([11, 12, 13, 12, 11]);
  const L = f64([9, 10, 11, 10, 9]);
  const C = f64([10, 11, 12, 11, 10]);
  const S = Int32Array.from([1, 1, 1, 2, 2]);
  it("hand vector", () => expectVector(vwap(H, L, C, f64([100, 200, E, 100, 0]), S), [10, 32 / 3, 32 / 3, 11, 11]));
  it("every volume missing or 0 -> all NaN", () => {
    expectVector(vwap(H, L, C, f64([E, 0, E, 0, E]), S), [E, E, E, E, E]);
    expectVector(vwap(H, L, C, f64([0, 0, 0, 0, 0]), S), [E, E, E, E, E]);
    expectVector(vwap(H, L, C, f64([E, E, E, E, E]), S), [E, E, E, E, E]);
  });
  it("a missing H/L/C adds nothing and shows the running value", () =>
    expectVector(vwap(f64([11, E, 13, 12, 11]), L, C, f64([100, 200, 100, 100, 100]), S), [10, 10, 11, 11, 10.5]));
  it("Float64Array session keys work the same", () =>
    expectVector(
      vwap(H, L, C, f64([100, 200, E, 100, 0]), f64([20000, 20000, 20000, 20001, 20001])),
      [10, 32 / 3, 32 / 3, 11, 11],
    ));
});

describe("sessionKeys", () => {
  it("UTC gives the UTC date", () => {
    const day = Date.UTC(2026, 11, 7) / 86_400_000;
    const t = Date.UTC(2026, 11, 7, 23, 59, 59) / 1000;
    expectVector(sessionKeys(f64([t, t + 1, E]), "UTC"), [day, day + 1, E]);
  });

  it("matches a per-bar Intl reference across DST transitions", () => {
    const zones = ["America/New_York", "Europe/London", "Asia/Tokyo", "Australia/Lord_Howe", "Asia/Kolkata"];
    const fmts = new Map(
      zones.map((tz) => [tz, new Intl.DateTimeFormat("en-CA", { timeZone: tz, year: "numeric", month: "2-digit", day: "2-digit" })]),
    );
    const ref = (t: number, tz: string): number =>
      Date.parse(`${(fmts.get(tz) as Intl.DateTimeFormat).format(new Date(t * 1000))}T00:00:00Z`) / 86_400_000;
    // Every 7 minutes over the spring and autumn transitions of 2026 in both hemispheres.
    const times: number[] = [];
    for (const [y, m, d] of [
      [2026, 2, 6],
      [2026, 2, 27],
      [2026, 3, 3],
      [2026, 9, 2],
      [2026, 9, 23],
      [2026, 10, 1],
    ] as const) {
      const start = Date.UTC(y, m, d) / 1000;
      for (let s = 0; s < 3 * 86_400; s += 420) times.push(start + s);
    }
    for (const tz of zones) {
      const keys = sessionKeys(f64(times), tz);
      const bad = times.filter((t, i) => keys[i] !== ref(t, tz));
      expect(bad, tz).toEqual([]);
    }
  });

  it("New York evening bars around the DST switch keep the local date", () => {
    // 2026-03-09T03:30Z = 23:30 EDT on Mar 8; 2026-03-08T04:30Z = 23:30 EST on Mar 7.
    const k = sessionKeys(f64([Date.UTC(2026, 2, 9, 3, 30) / 1000, Date.UTC(2026, 2, 8, 4, 30) / 1000]), "America/New_York");
    expect([k[0], k[1]]).toEqual([Date.UTC(2026, 2, 8) / 86_400_000, Date.UTC(2026, 2, 7) / 86_400_000]);
  });

  it("an unknown zone throws RangeError", () => {
    expect(() => sessionKeys(f64([0]), "Not/AZone")).toThrow(RangeError);
  });
});

describe("Volume (§4.4.4)", () => {
  it("raw volume with up/down/neutral roles", () => {
    const open = f64([10, 10, E, E, E, 10, 10]);
    const close = f64([10, 9, 9.5, 9, E, E, 11]);
    const vol = f64([1, 2, E, 4, 5, 6, Number.POSITIVE_INFINITY]);
    const r = volumeBars(open, close, vol);
    expectVector(r.volume, [1, 2, E, 4, 5, 6, E]);
    // i0 close = open -> up; i1 down; i2 open missing, 9.5 >= previous close 9 -> up; i3 9 < 9.5 -> down;
    // i4 and i5 close missing -> neutral; i6 up.
    expect(Array.from(r.role)).toEqual([1, -1, 1, -1, 0, 0, 1]);
    // open missing and previous close missing (or no previous bar) -> neutral
    expect(Array.from(volumeBars(f64([E, E]), f64([E, 3]), f64([1, 1])).role)).toEqual([0, 0]);
    const viaRegistry = computeIndicator("Volume", {}, { ...gapFreeBars(7), open, close, volume: vol });
    expect(Array.from(viaRegistry["role"] as Float64Array)).toEqual([1, -1, 1, -1, 0, 0, 1]);
  });
});

describe("perf (§5): each indicator over 100,000 bars < 10 ms", () => {
  const N = 100_000;
  const bars = gapFreeBars(N);
  const keys = sessionKeys(bars.time, "America/New_York");

  function median(fn: () => void): number {
    for (let i = 0; i < 3; i++) fn();
    const runs: number[] = [];
    for (let i = 0; i < 9; i++) {
      const t0 = performance.now();
      fn();
      runs.push(performance.now() - t0);
    }
    runs.sort((a, b) => a - b);
    return runs[Math.floor(runs.length / 2)] as number;
  }

  for (const id of ["SMA", "EMA", "BB", "VWAP", "Volume", "RSI", "MACD"] as const) {
    it(id, { retry: 1 }, () => {
      const params = defaultParams(id);
      const ms = median(() => {
        computeIndicator(id, params, bars, { sessionKey: keys });
      });
      print(`perf ${id} 100k bars: median ${ms.toFixed(3)} ms\n`);
      expect(ms).toBeLessThan(10);
    });
  }

  it("sessionKeys (exchange zone) over 100,000 one-minute bars", { retry: 1 }, () => {
    const ms = median(() => {
      sessionKeys(bars.time, "America/New_York");
    });
    print(`perf sessionKeys 100k bars: median ${ms.toFixed(3)} ms\n`);
    expect(ms).toBeLessThan(10);
  });
});
