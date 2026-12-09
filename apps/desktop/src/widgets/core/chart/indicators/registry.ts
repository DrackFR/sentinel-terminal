// Indicator registry v1 (SPEC-0008 §4.4.4): exactly SMA, EMA, BB, VWAP, Volume, RSI, MACD.
// Pure: no DOM, no chart library. Colours are token names (e.g. "series-1"), never colour values.
import type { Bars, ChartInterval } from "../core/types";
import { scopeOf } from "../core/types";
import { bollinger } from "./bb";
import { ema } from "./ema";
import { macd } from "./macd";
import { rsi } from "./rsi";
import { sma } from "./sma";
import { volumeBars } from "./volume";
import { sessionKeys, vwap } from "./vwap";

export type IndicatorId = "SMA" | "EMA" | "BB" | "VWAP" | "Volume" | "RSI" | "MACD";

/** Parameter values by key (e.g. `{ n: 20 }`). */
export type IndicatorParams = Readonly<Record<string, number>>;

export interface IndicatorParamDef {
  readonly key: string;
  readonly label: string;
  readonly def: number;
  readonly min: number;
  readonly max: number;
  readonly int: boolean;
  readonly step?: number;
}

export interface IndicatorOutputDef {
  readonly key: string;
  readonly label: string;
  readonly style: "line" | "histogram";
  /** Token name without the leading dashes (e.g. "series-1"). */
  readonly color: string;
  readonly dashed?: boolean;
}

export interface IndicatorDef {
  readonly id: IndicatorId;
  readonly label: string;
  readonly pane: "price" | "own";
  readonly needs: { readonly hlc: boolean; readonly volume: boolean };
  readonly params: readonly IndicatorParamDef[];
  readonly outputs: readonly IndicatorOutputDef[];
  /** Horizontal guide levels of an own pane (RSI 70 / 30). */
  readonly levels?: readonly number[];
  /** First non-NaN index (of every output) on gap-free input. */
  warmup(p: IndicatorParams): number;
  /** Disabled on D/W/M bars (VWAP). */
  readonly intradayOnly?: boolean;
  /** Per-bar fill tokens of a histogram whose colour depends on the bar (Volume: role 1 / −1 / 0). */
  readonly barColors?: { readonly up: string; readonly down: string; readonly neutral: string };
}

export const VWAP_INTRADAY_TOOLTIP = "VWAP needs intraday bars";

function p(params: IndicatorParams, key: string, def: number): number {
  const v = params[key];
  return v === undefined ? def : v;
}

export const INDICATOR_REGISTRY: readonly IndicatorDef[] = [
  {
    id: "SMA",
    label: "SMA",
    pane: "price",
    needs: { hlc: false, volume: false },
    params: [{ key: "n", label: "Length", def: 20, min: 1, max: 1000, int: true }],
    outputs: [{ key: "sma", label: "SMA", style: "line", color: "series-1" }],
    warmup: (q) => p(q, "n", 20) - 1,
  },
  {
    id: "EMA",
    label: "EMA",
    pane: "price",
    needs: { hlc: false, volume: false },
    params: [{ key: "n", label: "Length", def: 9, min: 1, max: 1000, int: true }],
    outputs: [{ key: "ema", label: "EMA", style: "line", color: "series-2" }],
    warmup: (q) => p(q, "n", 9) - 1,
  },
  {
    id: "BB",
    label: "Bollinger Bands",
    pane: "price",
    needs: { hlc: false, volume: false },
    params: [
      { key: "n", label: "Length", def: 20, min: 2, max: 500, int: true },
      { key: "k", label: "Multiplier", def: 2, min: 0.1, max: 10, int: false, step: 0.1 },
    ],
    outputs: [
      { key: "mid", label: "Basis", style: "line", color: "series-3", dashed: true },
      { key: "upper", label: "Upper", style: "line", color: "series-3" },
      { key: "lower", label: "Lower", style: "line", color: "series-3" },
    ],
    warmup: (q) => p(q, "n", 20) - 1,
  },
  {
    id: "VWAP",
    label: "VWAP",
    pane: "price",
    needs: { hlc: true, volume: true },
    params: [],
    outputs: [{ key: "vwap", label: "VWAP", style: "line", color: "series-4" }],
    warmup: () => 0,
    intradayOnly: true,
  },
  {
    id: "Volume",
    label: "Volume",
    pane: "own",
    needs: { hlc: false, volume: true },
    params: [],
    outputs: [{ key: "volume", label: "Volume", style: "histogram", color: "line" }],
    warmup: () => 0,
    barColors: { up: "up-fill", down: "down-fill", neutral: "line" },
  },
  {
    id: "RSI",
    label: "RSI",
    pane: "own",
    needs: { hlc: false, volume: false },
    params: [{ key: "n", label: "Length", def: 14, min: 2, max: 500, int: true }],
    outputs: [{ key: "rsi", label: "RSI", style: "line", color: "series-5" }],
    levels: [70, 30],
    warmup: (q) => p(q, "n", 14),
  },
  {
    id: "MACD",
    label: "MACD",
    pane: "own",
    needs: { hlc: false, volume: false },
    params: [
      { key: "fast", label: "Fast", def: 12, min: 1, max: 500, int: true },
      { key: "slow", label: "Slow", def: 26, min: 2, max: 500, int: true },
      { key: "signal", label: "Signal", def: 9, min: 1, max: 500, int: true },
    ],
    outputs: [
      { key: "hist", label: "Histogram", style: "histogram", color: "series-8" },
      { key: "macd", label: "MACD", style: "line", color: "series-6" },
      { key: "signal", label: "Signal", style: "line", color: "series-7" },
    ],
    warmup: (q) => p(q, "slow", 26) + p(q, "signal", 9) - 2,
  },
];

export const INDICATOR_IDS: readonly IndicatorId[] = INDICATOR_REGISTRY.map((d) => d.id);

const BY_ID = new Map<string, IndicatorDef>(INDICATOR_REGISTRY.map((d) => [d.id, d]));

export function isIndicatorId(id: unknown): id is IndicatorId {
  return typeof id === "string" && BY_ID.has(id);
}

export function getIndicator(id: string): IndicatorDef | undefined {
  return BY_ID.get(id);
}

export function defaultParams(id: IndicatorId): Record<string, number> {
  const out: Record<string, number> = {};
  for (const q of (BY_ID.get(id) as IndicatorDef).params) out[q.key] = q.def;
  return out;
}

/** First non-NaN index of one output on gap-free input (MACD line: slow − 1; others: warmup(p)). */
export function outputWarmup(id: IndicatorId, params: IndicatorParams, outputKey: string): number {
  const def = BY_ID.get(id) as IndicatorDef;
  if (id === "MACD" && outputKey === "macd") return p(params, "slow", 26) - 1;
  return def.warmup(params);
}

export type IndicatorAvailability = { readonly enabled: true } | { readonly enabled: false; readonly tooltip: string };

/** VWAP is disabled on D/W/M with the tooltip "VWAP needs intraday bars"; every other entry is enabled. */
export function indicatorAvailability(id: IndicatorId, interval: ChartInterval): IndicatorAvailability {
  const def = BY_ID.get(id);
  if (def?.intradayOnly === true && scopeOf(interval) === "D") return { enabled: false, tooltip: VWAP_INTRADAY_TOOLTIP };
  return { enabled: true };
}

/** Inline statement for a MACD with fast ≥ slow. */
export function macdOrderStatement(fast: number, slow: number): string {
  return `MACD Fast (${String(fast)}) must be less than Slow (${String(slow)}).`;
}

export type ParamValidation =
  | { readonly ok: true; readonly params: IndicatorParams }
  | { readonly ok: false; readonly statement: string };

/**
 * Strict check of user-entered parameters (settings menu): every present parameter must be a finite
 * number within its bounds, integer where the registry says so; a missing parameter takes its
 * default; unknown keys are ignored; MACD needs fast < slow. Rejections carry an inline statement.
 */
export function validateParams(id: string, params: Readonly<Record<string, unknown>>): ParamValidation {
  const def = BY_ID.get(id);
  if (def === undefined) return { ok: false, statement: `Unknown indicator "${id}".` };
  const out: Record<string, number> = {};
  for (const q of def.params) {
    const raw = params[q.key];
    if (raw === undefined) {
      out[q.key] = q.def;
      continue;
    }
    const name = `${def.label} ${q.label}`;
    if (typeof raw !== "number" || !Number.isFinite(raw)) return { ok: false, statement: `${name} must be a number.` };
    if (q.int && !Number.isInteger(raw)) return { ok: false, statement: `${name} must be a whole number.` };
    if (raw < q.min || raw > q.max)
      return { ok: false, statement: `${name} must be between ${String(q.min)} and ${String(q.max)}.` };
    out[q.key] = raw;
  }
  if (def.id === "MACD") {
    const fast = out["fast"] as number;
    const slow = out["slow"] as number;
    if (fast >= slow) return { ok: false, statement: macdOrderStatement(fast, slow) };
  }
  return { ok: true, params: out };
}

/**
 * Lenient normalisation (template loading, §4.4): a missing or non-numeric parameter takes its
 * default, an integer parameter is rounded, a value outside the bounds is clamped (with a statement);
 * unknown keys are dropped. Cross-parameter rules (MACD fast < slow) are not checked here.
 */
export function normalizeParams(
  def: IndicatorDef,
  raw: unknown,
): { readonly params: Record<string, number>; readonly statements: string[] } {
  const src = typeof raw === "object" && raw !== null && !Array.isArray(raw) ? (raw as Record<string, unknown>) : {};
  const params: Record<string, number> = {};
  const statements: string[] = [];
  for (const q of def.params) {
    const v = src[q.key];
    const name = `${def.label} ${q.label}`;
    if (v === undefined || v === null) {
      params[q.key] = q.def;
      continue;
    }
    if (typeof v !== "number" || !Number.isFinite(v)) {
      params[q.key] = q.def;
      statements.push(`${name} was not a number; the default ${String(q.def)} is used.`);
      continue;
    }
    let x = q.int ? Math.round(v) : v;
    if (x < q.min || x > q.max) {
      x = x < q.min ? q.min : q.max;
      statements.push(`${name} ${String(v)} is out of range; clamped to ${String(x)}.`);
    }
    params[q.key] = x;
  }
  return { params, statements };
}

export interface IndicatorContext {
  /** Exchange-local trading date per bar (see `sessionKeys`); VWAP uses the UTC date when absent. */
  readonly sessionKey?: Int32Array | Float64Array;
}

/**
 * Computes one indicator over all loaded bars. Returns the outputs by key (the registry's output
 * keys; Volume also returns `role`: 1 up, −1 down, 0 neutral, as a Float64Array). Missing
 * parameters take their defaults; invalid ones throw a RangeError carrying the statement.
 */
export function computeIndicator(
  id: IndicatorId,
  params: IndicatorParams,
  bars: Bars,
  ctx: IndicatorContext = {},
): Readonly<Record<string, Float64Array>> {
  const v = validateParams(id, params);
  if (!v.ok) throw new RangeError(v.statement);
  const q = v.params;
  const n = q["n"] as number;
  switch (id) {
    case "SMA":
      return { sma: sma(bars.close, n) };
    case "EMA":
      return { ema: ema(bars.close, n) };
    case "BB": {
      const b = bollinger(bars.close, n, q["k"] as number);
      return { mid: b.mid, upper: b.upper, lower: b.lower };
    }
    case "VWAP": {
      const keys = ctx.sessionKey ?? sessionKeys(bars.time, "UTC");
      return { vwap: vwap(bars.high, bars.low, bars.close, bars.volume, keys) };
    }
    case "Volume": {
      const r = volumeBars(bars.open, bars.close, bars.volume);
      return { volume: r.volume, role: Float64Array.from(r.role) };
    }
    case "RSI":
      return { rsi: rsi(bars.close, n) };
    case "MACD": {
      const m = macd(bars.close, q["fast"] as number, q["slow"] as number, q["signal"] as number);
      return { hist: m.hist, macd: m.macd, signal: m.signal };
    }
  }
}
