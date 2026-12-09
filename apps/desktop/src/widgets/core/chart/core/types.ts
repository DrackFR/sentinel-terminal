// Pure chart-core types (SPEC-0008 §4.4.1). No DOM, no chart library.
import type { OhlcvInterval, PriceAdjustmentMode } from "../../../../registry/contracts";

export type { OhlcvInterval, PriceAdjustmentMode };

/** Intervals offered by the chart's top bar, in display order. */
export type ChartInterval = "1m" | "5m" | "15m" | "30m" | "1h" | "4h" | "D" | "W" | "M";
export const INTERVALS: readonly ChartInterval[] = ["1m", "5m", "15m", "30m", "1h", "4h", "D", "W", "M"];
export const INTRADAY_INTERVALS: readonly ChartInterval[] = ["1m", "5m", "15m", "30m", "1h", "4h"];

/** Drawing scope class: `D` for D/W/M bars, `I` for intraday bars (§4.4, Q5). */
export type ScopeClass = "D" | "I";

/**
 * Bar columns. Index i = bar i; `time` is UTC epoch seconds (D bars: 00:00 UTC of the session
 * date, W: the Monday, M: the 1st, intraday: the bar open). A missing value is NaN, never 0.
 * `lastTime` is set on resampled W/M bars only: the time of the last daily bar merged.
 */
export interface Bars {
  readonly length: number;
  readonly time: Float64Array;
  readonly open: Float64Array;
  readonly high: Float64Array;
  readonly low: Float64Array;
  readonly close: Float64Array;
  readonly volume: Float64Array;
  readonly lastTime?: Float64Array;
}

export function scopeOf(interval: ChartInterval): ScopeClass {
  return interval === "D" || interval === "W" || interval === "M" ? "D" : "I";
}

/** Nominal bar step in seconds (used by the bar-index space when only one bar exists). */
export function nominalStepSec(interval: ChartInterval): number {
  switch (interval) {
    case "1m":
      return 60;
    case "5m":
      return 300;
    case "15m":
      return 900;
    case "30m":
      return 1800;
    case "1h":
      return 3600;
    case "4h":
      return 14400;
    case "D":
      return 86_400;
    case "W":
      return 604_800;
    case "M":
      return 2_629_800;
  }
}

/** The C2 query interval for a chart interval. */
export function toOhlcvInterval(interval: ChartInterval): OhlcvInterval {
  switch (interval) {
    case "D":
      return "1d";
    case "W":
      return "1w";
    case "M":
      return "1mo";
    default:
      return interval;
  }
}

/** n bars with every value missing (NaN). */
export function allocBars(n: number, withLastTime = false): Bars {
  const col = (): Float64Array => new Float64Array(n).fill(Number.NaN);
  const base = { length: n, time: col(), open: col(), high: col(), low: col(), close: col(), volume: col() };
  return withLastTime ? { ...base, lastTime: col() } : base;
}
