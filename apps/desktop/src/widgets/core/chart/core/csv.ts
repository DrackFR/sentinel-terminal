// OHLCV CSV export of the visible bars (SPEC-0008 §4.1 Panel Host `csv`, §4 "Missing is null").
// Pure. A missing value is an EMPTY field, never 0.
import type { Bars } from "./types";

export const CSV_HEADER = "time,open,high,low,close,volume";

/** ISO 8601 UTC of epoch seconds, without `.000` when the time is a whole second; `''` when missing. */
export function isoUtc(t: number | undefined): string {
  if (t === undefined || !Number.isFinite(t)) return "";
  const d = new Date(t * 1000);
  if (Number.isNaN(d.getTime())) return "";
  const iso = d.toISOString();
  return iso.endsWith(".000Z") ? `${iso.slice(0, -5)}Z` : iso;
}

function field(v: number | undefined): string {
  return v !== undefined && Number.isFinite(v) ? String(v) : "";
}

/**
 * CSV of bars `[from, to)` (slice semantics on bar indices; fractional bounds are widened to whole
 * bars and clamped to the data): the header `time,open,high,low,close,volume`, then one row per
 * bar with an ISO UTC time and full-precision numbers. Lines end with `\n`, the last one included.
 */
export function barsToCsv(bars: Bars, from = 0, to: number = bars.length): string {
  const n = bars.length;
  const lo = Math.max(0, Number.isFinite(from) ? Math.floor(from) : 0);
  const hi = Math.min(n, Number.isFinite(to) ? Math.ceil(to) : n);
  const lines: string[] = [CSV_HEADER];
  for (let i = lo; i < hi; i++) {
    lines.push(
      `${isoUtc(bars.time[i])},${field(bars.open[i])},${field(bars.high[i])},${field(bars.low[i])},${field(bars.close[i])},${field(bars.volume[i])}`,
    );
  }
  return `${lines.join("\n")}\n`;
}
