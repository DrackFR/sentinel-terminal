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

/** `YYYY-MM-DD` of epoch seconds (UTC); `''` when missing. D/W/M bars are session dates, not instants (D3). */
export function isoDate(t: number | undefined): string {
  const iso = isoUtc(t);
  return iso === "" ? "" : iso.slice(0, 10);
}

/** A cell a spreadsheet would read as a formula: `=`, `+`, `-`, `@`, tab or carriage return first. */
const FORMULA_LEAD = /^[=+@\t\r-]/;

/**
 * One CSV text cell: a leading formula character is neutralised with an apostrophe (spreadsheet
 * formula injection), then the cell is quoted when it holds a quote, comma or line break.
 */
export function csvText(s: string): string {
  const v = FORMULA_LEAD.test(s) ? `'${s}` : s;
  return /[",\n\r]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v;
}

function field(v: number | undefined): string {
  return v !== undefined && Number.isFinite(v) ? String(v) : "";
}

/**
 * CSV of bars `[from, to)` (slice semantics on bar indices; fractional bounds are widened to whole
 * bars and clamped to the data): the header `time,open,high,low,close,volume`, then one row per
 * bar with an ISO UTC time and full-precision numbers. Lines end with `\n`, the last one included.
 * With `dateOnly` (D/W/M bars) the time column is the session date `YYYY-MM-DD`, never a midnight
 * instant (D3: a date-only value carries no time of day).
 */
export function barsToCsv(bars: Bars, from = 0, to: number = bars.length, opts: { readonly dateOnly?: boolean } = {}): string {
  const stamp = opts.dateOnly === true ? isoDate : isoUtc;
  const n = bars.length;
  const lo = Math.max(0, Number.isFinite(from) ? Math.floor(from) : 0);
  const hi = Math.min(n, Number.isFinite(to) ? Math.ceil(to) : n);
  const lines: string[] = [CSV_HEADER];
  for (let i = lo; i < hi; i++) {
    lines.push(
      `${stamp(bars.time[i])},${field(bars.open[i])},${field(bars.high[i])},${field(bars.low[i])},${field(bars.close[i])},${field(bars.volume[i])}`,
    );
  }
  return `${lines.join("\n")}\n`;
}
