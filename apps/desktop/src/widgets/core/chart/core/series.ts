// Bars -> chart series data (SPEC-0008 §4.4.1 table, §4.4.4 Volume, §4.4 last-price tag).
// Pure: no DOM, no chart library. Items are plain objects shaped like the chart library's data
// items, with `time` as UTC epoch seconds (a number; the widget casts it to the library's
// timestamp type). A missing value becomes a whitespace item `{ time }`, never 0. Bars whose own
// time is missing (non-finite) cannot be placed on the axis and yield no item.
import type { Bars } from "./types";

export type ChartType = "candles" | "bars" | "hollow" | "line" | "area" | "baseline" | "heikin-ashi";

/** The chart-type menu of §4.4, in display order. */
export const CHART_TYPES: readonly { readonly id: ChartType; readonly label: string }[] = [
  { id: "candles", label: "Candles" },
  { id: "bars", label: "Bars" },
  { id: "hollow", label: "Hollow candles" },
  { id: "line", label: "Line" },
  { id: "area", label: "Area" },
  { id: "baseline", label: "Baseline" },
  { id: "heikin-ashi", label: "Heikin-Ashi" },
];

/** Types that need O/H/L; disabled on a close-only series. */
export const CANDLE_TYPES: readonly ChartType[] = ["candles", "bars", "hollow", "heikin-ashi"];

/** Tooltip on the disabled candle types of a close-only series (§4.4.1). */
export const CLOSE_ONLY_TOOLTIP = "This series has closes only";

export interface WhitespaceItem {
  readonly time: number;
}
export interface OhlcItem {
  readonly time: number;
  readonly open: number;
  readonly high: number;
  readonly low: number;
  readonly close: number;
}
export interface ValueItem {
  readonly time: number;
  readonly value: number;
}
/** Colour role of a volume bar / last-price tag; the widget maps it to a palette colour. */
export type ColorRole = "up" | "down" | "neutral";
export interface VolumeItem {
  readonly time: number;
  readonly value: number;
  readonly role: ColorRole;
}

export type OhlcPoint = OhlcItem | WhitespaceItem;
export type ValuePoint = ValueItem | WhitespaceItem;
export type VolumePoint = VolumeItem | WhitespaceItem;

const isNum = (v: number | undefined): v is number => v !== undefined && v === v;

export function isCandleType(type: ChartType): boolean {
  return CANDLE_TYPES.includes(type);
}

/**
 * True when the series has closes but no O/H/L at all (e.g. a macro series): every open, high
 * and low is missing and at least one close is present. False for an empty series.
 */
export function closeOnly(bars: Bars): boolean {
  const n = bars.length;
  let anyClose = false;
  for (let i = 0; i < n; i++) {
    if (isNum(bars.open[i]) || isNum(bars.high[i]) || isNum(bars.low[i])) return false;
    if (isNum(bars.close[i])) anyClose = true;
  }
  return anyClose;
}

/** The type actually drawn: a candle type on a close-only series opens as `line` (§4.4.1). */
export function effectiveChartType(requested: ChartType, bars: Bars): ChartType {
  return isCandleType(requested) && closeOnly(bars) ? "line" : requested;
}

/** Candles, Bars, Hollow candles: whitespace unless O, H, L and C are all present. */
export function toOhlcData(bars: Bars): OhlcPoint[] {
  const { time, open, high, low, close } = bars;
  const out: OhlcPoint[] = [];
  for (let i = 0; i < bars.length; i++) {
    const t = time[i];
    if (t === undefined || !Number.isFinite(t)) continue;
    const o = open[i];
    const h = high[i];
    const l = low[i];
    const c = close[i];
    if (isNum(o) && isNum(h) && isNum(l) && isNum(c)) out.push({ time: t, open: o, high: h, low: l, close: c });
    else out.push({ time: t });
  }
  return out;
}

/**
 * Heikin-Ashi columns (NaN where the bar is whitespace). HA close = (O+H+L+C)/4; HA open =
 * (prev HA open + prev HA close)/2, restarting at (O+C)/2 on the first bar and after any
 * whitespace bar; HA high/low = max/min(H/L, HA open, HA close).
 */
export function heikinAshi(bars: Bars): Bars {
  const n = bars.length;
  const nan = (): Float64Array => new Float64Array(n).fill(Number.NaN);
  const out = {
    length: n,
    time: bars.time.slice(0, n),
    open: nan(),
    high: nan(),
    low: nan(),
    close: nan(),
    volume: bars.volume.slice(0, n),
    ...(bars.lastTime !== undefined ? { lastTime: bars.lastTime.slice(0, n) } : {}),
  };
  let prevO = Number.NaN;
  let prevC = Number.NaN;
  for (let i = 0; i < n; i++) {
    const t = bars.time[i];
    const o = bars.open[i];
    const h = bars.high[i];
    const l = bars.low[i];
    const c = bars.close[i];
    if (t === undefined || !Number.isFinite(t) || !isNum(o) || !isNum(h) || !isNum(l) || !isNum(c)) {
      prevO = Number.NaN;
      prevC = Number.NaN;
      continue;
    }
    const haC = (o + h + l + c) / 4;
    const haO = prevO === prevO ? (prevO + prevC) / 2 : (o + c) / 2;
    out.open[i] = haO;
    out.close[i] = haC;
    out.high[i] = Math.max(h, haO, haC);
    out.low[i] = Math.min(l, haO, haC);
    prevO = haO;
    prevC = haC;
  }
  return out;
}

/** Heikin-Ashi data items (whitespace bars restart the HA chain). */
export function toHeikinAshiData(bars: Bars): OhlcPoint[] {
  return toOhlcData(heikinAshi(bars));
}

/** Line, Area, Baseline: value = close; whitespace when the close is missing (O/H/L not needed). */
export function toValueData(bars: Bars): ValuePoint[] {
  const { time, close } = bars;
  const out: ValuePoint[] = [];
  for (let i = 0; i < bars.length; i++) {
    const t = time[i];
    if (t === undefined || !Number.isFinite(t)) continue;
    const c = close[i];
    out.push(isNum(c) ? { time: t, value: c } : { time: t });
  }
  return out;
}

/**
 * Direction of bar i (§4.4.4 Volume): close >= open -> up, close < open -> down; with the open
 * missing, the close is compared with the previous bar's close (bar i - 1 only, never an older
 * one); with the close missing, or the open and the previous close both missing -> neutral.
 */
export function barRole(bars: Bars, i: number): ColorRole {
  const c = bars.close[i];
  if (!isNum(c)) return "neutral";
  const o = bars.open[i];
  if (isNum(o)) return c >= o ? "up" : "down";
  const p = i > 0 ? bars.close[i - 1] : undefined;
  if (!isNum(p)) return "neutral";
  return c >= p ? "up" : "down";
}

/** Volume histogram items: missing volume -> whitespace (never a zero-height bar). */
export function toVolumeData(bars: Bars): VolumePoint[] {
  const { time, volume } = bars;
  const out: VolumePoint[] = [];
  for (let i = 0; i < bars.length; i++) {
    const t = time[i];
    if (t === undefined || !Number.isFinite(t)) continue;
    const v = volume[i];
    out.push(isNum(v) ? { time: t, value: v, role: barRole(bars, i) } : { time: t });
  }
  return out;
}

/** Data for the main series of a chart type (Heikin-Ashi is transformed first). */
export function toSeriesData(bars: Bars, type: ChartType): OhlcPoint[] | ValuePoint[] {
  switch (type) {
    case "candles":
    case "bars":
    case "hollow":
      return toOhlcData(bars);
    case "heikin-ashi":
      return toHeikinAshiData(bars);
    case "line":
    case "area":
    case "baseline":
      return toValueData(bars);
  }
}

/** Index of the last bar with a present close and time (the bar the last-price tag shows), or -1. */
export function lastPricedIndex(bars: Bars): number {
  for (let i = bars.length - 1; i >= 0; i--) {
    const t = bars.time[i];
    if (isNum(bars.close[i]) && t !== undefined && Number.isFinite(t)) return i;
  }
  return -1;
}

/** Last-price tag fill role (§4.4): the direction of the last priced bar; neutral when none. */
export function lastPriceRole(bars: Bars): ColorRole {
  const i = lastPricedIndex(bars);
  return i < 0 ? "neutral" : barRole(bars, i);
}
